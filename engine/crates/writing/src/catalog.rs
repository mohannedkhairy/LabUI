//! Read-only completion includes papers from fresh and partially synced indexes.
//! Explicit sync adds author-year keys without renaming an existing key or alias.
use super::*;
use unicode_normalization::UnicodeNormalization;

pub(super) fn has_table(db: &Connection, name: &str) -> WResult<bool> {
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?)",
        [name], |r| r.get(0))?)
}

fn base_key(authors: &str, year: Option<i64>) -> String {
    static SEP: OnceLock<Regex> = OnceLock::new();
    static ET_AL: OnceLock<Regex> = OnceLock::new();
    let sep = SEP.get_or_init(|| Regex::new(r"(?i);|\band\b|\|").unwrap());
    let et_al = ET_AL.get_or_init(|| Regex::new(r"(?i)\s+et\s+al\.?$").unwrap());
    let first = sep.split(authors).next().and_then(Result::ok).unwrap_or("").trim();
    let first = et_al.replace(first, "");
    let surname = first.split_once(',').map(|p| p.0)
        .or_else(|| first.split_whitespace().last()).unwrap_or("");
    let family: String = surname.nfkd().filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase()).collect();
    let y = year.filter(|y| (1000..3000).contains(y)).map(|y| y.to_string()).unwrap_or("nd".into());
    format!("{}{}", if family.is_empty() { "anon" } else { &family }, y)
}

fn suffix(mut n: usize) -> String {
    let mut s = String::new();
    while n > 0 {
        n -= 1;
        s.insert(0, (b'a' + (n % 26) as u8) as char);
        n /= 26;
    }
    s
}

pub fn sync_catalog(paths: &Paths) -> WResult<usize> {
    if paths.read_only { return Err(WError::bad("Read-only library")); }
    if !paths.rag_db.try_exists()? { return Ok(0); }
    let mut db = Connection::open_with_flags(&paths.rag_db, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if !has_table(&tx, "papers")? { return Ok(0); }
    tx.execute_batch(CITATION_DDL)?;
    let mut reserved = HashSet::new();
    {
        let mut tokens = tx.prepare("SELECT citation_key FROM citation_catalog
            UNION ALL SELECT paper_id FROM papers
            UNION ALL SELECT paper_id FROM citation_catalog WHERE paper_id IS NOT NULL
            UNION ALL SELECT j.value FROM citation_catalog c, json_each(c.aliases_json) j WHERE j.type='text'")?;
        for token in tokens.query_map([], |r| r.get::<_, String>(0))? {
            reserved.insert(token?);
        }
    }
    let mut counts = HashMap::<String, usize>::new();
    let mut added = 0;
    {
        let mut missing = tx.prepare("SELECT paper_id, authors, year FROM papers p
            WHERE NOT EXISTS (SELECT 1 FROM citation_catalog c WHERE c.paper_id=p.paper_id)
            ORDER BY p.paper_id")?;
        let mut insert = tx.prepare("INSERT INTO citation_catalog
            (citation_key,paper_id,title,authors,year,doi,journal,volume,issue,pages,publisher,url,abstract,aliases_json,created_at,updated_at)
            SELECT ?1,paper_id,coalesce(title,''),coalesce(authors,''),year,coalesce(doi,''),coalesce(journal,''),
            coalesce(volume,''),coalesce(issue,''),coalesce(pages,''),coalesce(publisher,''),coalesce(url,''),
            coalesce(abstract,''),json_array(paper_id),?2,?2 FROM papers WHERE paper_id=?3")?;
        let mut rows = missing.query([])?;
        while let Some(row) = rows.next()? {
            let pid: String = row.get(0)?;
            let key = base_key(&row.get::<_, Option<String>>(1)?.unwrap_or_default(), row.get(2)?);
            let n = counts.entry(key.clone()).or_default();
            let candidate = loop {
                let token = format!("{}{}", key, suffix(*n));
                *n += 1;
                if reserved.insert(token.clone()) { break token; }
            };
            added += insert.execute(rusqlite::params![candidate, now(), pid])?;
        }
    }
    tx.commit()?;
    Ok(added)
}

pub fn autocomplete(paths: &Paths, query: &str, limit: usize) -> WResult<Vec<Value>> {
    if !paths.rag_db.try_exists()? { return Ok(vec![]); }
    let db = ro_conn(&paths.rag_db)?;
    let tx = db.unchecked_transaction()?;
    let catalog = has_table(&tx, "citation_catalog")?;
    let papers = has_table(&tx, "papers")?;
    let mut arms = Vec::new();
    if catalog {
        let visible = if papers {
            "WHERE c.paper_id IS NULL OR EXISTS (SELECT 1 FROM papers p WHERE p.paper_id=c.paper_id)"
        } else { "WHERE c.paper_id IS NULL" };
        arms.push(format!("SELECT paper_id,citation_key,title,authors,year,doi,aliases_json
            FROM citation_catalog c {visible}"));
    }
    if papers {
        let missing = if catalog {
            "WHERE NOT EXISTS (SELECT 1 FROM citation_catalog c WHERE c.paper_id=p.paper_id)"
        } else { "" };
        arms.push(format!("SELECT paper_id,NULL AS citation_key,title,authors,year,doi,'[]' AS aliases_json FROM papers p {missing}"));
    }
    if arms.is_empty() { return Ok(vec![]); }
    let q = escape_like(query.trim().trim_start_matches('@'));
    let mut stmt = tx.prepare(&format!(r"SELECT * FROM ({})
        WHERE citation_key LIKE ?1 ESCAPE '\' OR title LIKE ?1 ESCAPE '\' OR authors LIKE ?1 ESCAPE '\'
           OR doi LIKE ?1 ESCAPE '\' OR paper_id LIKE ?1 ESCAPE '\' OR aliases_json LIKE ?1 ESCAPE '\'
        ORDER BY CASE WHEN coalesce(citation_key,paper_id) LIKE ?2 ESCAPE '\' THEN 0 ELSE 1 END,
            year IS NULL, year DESC, title, citation_key, paper_id LIMIT ?3", arms.join(" UNION ALL ")))?;
    let rows = stmt.query_map(rusqlite::params![format!("%{q}%"), format!("{q}%"), limit.clamp(1,50) as i64], row_to_json)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows.into_iter().map(catalog_decorate).collect())
}

// Resolve the whole manuscript against one read snapshot. Cache exact tokens
// including misses, and fetch full metadata only for papers actually cited.
pub(super) fn bibliography<'a>(paths: &Paths, bodies: impl Iterator<Item = &'a str>)
    -> WResult<(Vec<Value>, HashMap<String, usize>)> {
    let mut rows = Vec::new();
    let mut numbers = HashMap::new();
    if !paths.rag_db.try_exists()? { return Ok((rows, numbers)); }
    let db = ro_conn(&paths.rag_db)?;
    let tx = db.unchecked_transaction()?;
    let papers = has_table(&tx, "papers")?;
    let catalog = has_table(&tx, "citation_catalog")?;
    let mut identities = HashMap::new();
    let mut checked = HashSet::new();
    for body in bodies {
        for (_, token) in citation_tokens(body) {
            if !checked.insert(token) { continue; }
            let paper = |pid: &str| -> WResult<Option<Value>> {
                if !papers { return Ok(None); }
                Ok(tx.prepare_cached("SELECT paper_id,title,authors,year,doi,journal,volume,issue,pages,publisher,url,abstract
                    FROM papers WHERE paper_id=?")?.query_row([pid], row_to_json).optional()?)
            };
            let mut row = paper(token)?;
            let mut record = None;
            if catalog {
                for lookup in ["paper_id=?1", "citation_key=?1", "EXISTS(SELECT 1 FROM json_each(aliases_json) WHERE value=?1)"] {
                    record = tx.prepare_cached(&format!("SELECT * FROM citation_catalog WHERE {lookup} ORDER BY citation_key LIMIT 1"))?
                        .query_row([token], row_to_json).optional()?.map(catalog_decorate);
                    if record.is_some() || row.is_some() { break; }
                }
            }
            if let Some(cat) = record {
                if row.is_none() {
                    if let Some(pid) = cat["paper_id"].as_str() { row = paper(pid)?; }
                }
                if let Some(p) = &mut row {
                    p["citation_key"] = cat["citation_key"].clone();
                    p["aliases"] = cat["aliases"].clone();
                } else {
                    row = Some(cat);
                }
            }
            let Some(mut row) = row else { continue; };
            let id = row["paper_id"].as_str().or_else(|| row["citation_key"].as_str())
                .ok_or_else(|| WError::bad("Missing citation identity"))?.to_owned();
            let n = *identities.entry(id).or_insert_with(|| {
                let number = rows.len() + 1;
                row["n"] = json!(number);
                rows.push(row);
                number
            });
            numbers.insert(token.to_owned(), n);
        }
    }
    Ok((rows, numbers))
}
