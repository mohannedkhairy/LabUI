//! Port of retrieval/knowledge.py: build_index, status, scope, research_map,
//! inspect_node, readable edges, coverage gaps, comparisons.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::Result;
use labui_core::Config;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::{color, make_key, py_json, sha256_hex, topic_by_id, topics_tuples, VERSION};
use labui_retrieval::graph::TopicMatcher;

pub const DDL: &str = "
CREATE TABLE IF NOT EXISTS kg_papers (
 paper_id TEXT PRIMARY KEY, title TEXT NOT NULL, authors TEXT NOT NULL, year INTEGER,
 citation_key TEXT NOT NULL, doi TEXT NOT NULL, abstract TEXT NOT NULL,
 fingerprint TEXT NOT NULL, chunk_count INTEGER NOT NULL, indexed_at REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS kg_mentions (
 topic_id TEXT NOT NULL, paper_id TEXT NOT NULL REFERENCES kg_papers ON DELETE CASCADE,
 chunk_id TEXT NOT NULL, section_name TEXT NOT NULL, page_start INTEGER, page_end INTEGER,
 quote TEXT NOT NULL, strength REAL NOT NULL,
 PRIMARY KEY(topic_id,paper_id,chunk_id)
);
CREATE INDEX IF NOT EXISTS kg_mentions_paper ON kg_mentions(paper_id,topic_id);
CREATE TABLE IF NOT EXISTS kg_claims (
 claim_id TEXT PRIMARY KEY, paper_id TEXT NOT NULL REFERENCES kg_papers ON DELETE CASCADE,
 chunk_id TEXT NOT NULL, source TEXT NOT NULL, target TEXT NOT NULL,
 source_key TEXT NOT NULL, target_key TEXT NOT NULL, relation TEXT NOT NULL,
 quote TEXT NOT NULL, conditions TEXT NOT NULL, section_name TEXT NOT NULL,
 page_start INTEGER, page_end INTEGER, model TEXT NOT NULL, text_hash TEXT NOT NULL,
 created_at REAL NOT NULL
);
CREATE INDEX IF NOT EXISTS kg_claims_paper ON kg_claims(paper_id,chunk_id);
CREATE INDEX IF NOT EXISTS kg_claims_pair ON kg_claims(source_key,target_key,relation);
CREATE TABLE IF NOT EXISTS kg_attempts (
 chunk_id TEXT PRIMARY KEY, paper_id TEXT NOT NULL REFERENCES kg_papers ON DELETE CASCADE,
 text_hash TEXT NOT NULL, model TEXT NOT NULL, status TEXT NOT NULL, checked_at REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS kg_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
";

pub fn normalize(value: &str) -> String {
    let nfkc: String = unicode_normalization::UnicodeNormalization::nfkc(value).collect();
    let lower = nfkc.to_lowercase();
    let dashed: String = lower
        .chars()
        .map(|c| if matches!(c, '‐' | '‑' | '‒' | '–' | '—' | '−') { '-' } else { c })
        .collect();
    dashed.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn section_score(section: &str) -> i64 {
    let s = normalize(section);
    let re = |p: &str| fancy_regex::Regex::new(p).unwrap().is_match(&s).unwrap_or(false);
    if re(r"reference|bibliograph|acknowledg") {
        0
    } else if re(r"result|discussion|conclusion|finding") {
        4
    } else if re(r"method|experiment|material") {
        3
    } else {
        1
    }
}

pub fn snippet(text: &str, position: usize, size: usize) -> String {
    let clean: String = normalize(text);
    let chars: Vec<char> = clean.chars().collect();
    let mut start = position.min(chars.len()).saturating_sub(170);
    let end = start.saturating_add(size).min(chars.len());
    if start > 0 {
        // find next space within 40 chars
        let lim = (start + 40).min(end);
        if let Some(off) = chars[start..lim].iter().position(|c| *c == ' ') {
            start += off + 1;
        }
    }
    chars[start.min(chars.len())..end].iter().collect()
}

pub fn connect(cfg: &Config, write: bool) -> Result<Connection> {
    let path = cfg.knowledge_db_path();
    if write {
        let conn = labui_core::db::open_rw(&path)?;
        conn.execute_batch(DDL)?;
        Ok(conn)
    } else {
        labui_core::db::open_readonly(&path)
    }
}

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

/// Source signature parity: sha256 over [VERSION, TOPICS] + relevant rows.
pub fn source_signature(cfg: &Config) -> Result<String> {
    if !cfg.rag_db_path().exists() { return Ok(String::new()); }
    let conn = labui_core::db::open_readonly(&cfg.rag_db_path())?;
    conn.execute_batch("BEGIN")?;
    snapshot_signature(&conn)
}

fn snapshot_signature(conn: &Connection) -> Result<String> {
    let mut digest_input = py_json(&json!([VERSION, topics_tuples()]));
    let mut push_rows = |sql: &str| -> Result<()> {
        let mut stmt = conn.prepare(sql)?;
        let cols = stmt.column_count();
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let mut vals: Vec<Value> = Vec::with_capacity(cols);
            for i in 0..cols {
                vals.push(match row.get_ref(i)? {
                    rusqlite::types::ValueRef::Null => Value::Null,
                    rusqlite::types::ValueRef::Integer(v) => json!(v),
                    rusqlite::types::ValueRef::Real(v) => json!(v),
                    rusqlite::types::ValueRef::Text(v) => json!(String::from_utf8_lossy(v)),
                    rusqlite::types::ValueRef::Blob(v) => json!(v),
                });
            }
            // Python hashes row tuples with ensure_ascii=False and compact
            // separators, unlike the spaced/ASCII-escaped vocabulary header.
            digest_input.push_str(&serde_json::to_string(&vals)?);
            digest_input.push('\n');
        }
        Ok(())
    };
    push_rows("SELECT paper_id,title,authors,year,doi,abstract FROM papers ORDER BY paper_id")?;
    push_rows("SELECT chunk_id,paper_id,section_name,page_start,page_end,position,text FROM chunks ORDER BY chunk_id")?;
    let has_catalog: bool = conn
        .query_row("SELECT 1 FROM sqlite_master WHERE name='citation_catalog'", [], |_| Ok(true))
        .optional()?.unwrap_or(false);
    if has_catalog {
        push_rows("SELECT paper_id,citation_key FROM citation_catalog ORDER BY paper_id,citation_key")?;
    }
    Ok(sha256_hex(&digest_input))
}

#[cfg(test)]
mod signature_tests {
    use super::*;
    #[test]
    fn source_signature_matches_python_compact_unicode_rows() {
        let mut cfg=Config::load(None);
        cfg.data_dir=std::env::temp_dir().join(format!("labui-signature-{}",std::process::id()));
        std::fs::create_dir_all(cfg.rag_db_path().parent().unwrap()).unwrap();
        {
            let c=Connection::open(cfg.rag_db_path()).unwrap();
            c.execute_batch("CREATE TABLE papers(paper_id,title,authors,year,doi,abstract);
                CREATE TABLE chunks(chunk_id,paper_id,section_name,page_start,page_end,position,text);
                CREATE TABLE citation_catalog(paper_id,citation_key);
                INSERT INTO papers VALUES('p1','Nanobubbles α','Müller',2024,NULL,'A. B.');
                INSERT INTO chunks VALUES('c1','p1','Results',1,2,0,'Stability ↑');
                INSERT INTO citation_catalog VALUES('p1','muller2024');").unwrap();
        }
        // hashlib + json.dumps oracle from retrieval/knowledge.py.
        assert_eq!(source_signature(&cfg).unwrap(),
            "b676a473d689ac385ed3d10a06c3bceea2d33157ab852519dfafa4fe1642a5d7");
        std::fs::remove_dir_all(&cfg.data_dir).unwrap();
    }
}

pub struct BuildStats {
    pub changed: usize,
    pub unchanged: usize,
}

/// Incremental topic-evidence refresh (kg.build_index), atomic per paper.
pub fn build_index(cfg: &Config, paper_ids: Option<&[String]>, progress: &dyn Fn(usize, usize)) -> Result<Value> {
    let _lock = crate::map::writer_lock(cfg)?;
    let source = labui_core::db::open_readonly(&cfg.rag_db_path())?;
    let mut dest = connect(cfg, true)?;
    source.execute_batch("BEGIN")?;
    let signature = snapshot_signature(&source)?;
    let matcher = TopicMatcher::new()?;

    let mut papers: Vec<HashMap<String, Value>> = Vec::new();
    {
        let mut stmt = source.prepare("SELECT * FROM papers ORDER BY paper_id")?;
        let cols: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let mut m = HashMap::new();
            for (i, c) in cols.iter().enumerate() {
                m.insert(c.clone(), sql_val(row, i)?);
            }
            papers.push(m);
        }
    }
    let mut keys: HashMap<String, String> = HashMap::new();
    let has_catalog: bool = source
        .query_row("SELECT 1 FROM sqlite_master WHERE name='citation_catalog'", [], |_| Ok(true))
        .optional()?.unwrap_or(false);
    if has_catalog {
        let mut stmt = source.prepare("SELECT paper_id,citation_key FROM citation_catalog WHERE paper_id IS NOT NULL")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            keys.insert(row.get(0)?, row.get(1)?);
        }
    }
    let all_ids: HashSet<String> = papers.iter().map(|p| p["paper_id"].as_str().unwrap().to_string()).collect();
    let selected: HashSet<String> = match paper_ids {
        Some(ids) => ids.iter().cloned().collect(),
        None => all_ids.clone(),
    };
    papers.retain(|p| selected.contains(p["paper_id"].as_str().unwrap()));

    let existing: HashMap<String, String> = {
        let mut stmt = dest.prepare("SELECT paper_id,fingerprint FROM kg_papers")?;
        let mut rows = stmt.query([])?;
        let mut m = HashMap::new();
        while let Some(row) = rows.next()? {
            m.insert(row.get(0)?, row.get(1)?);
        }
        m
    };
    let mut chunks_by_paper: HashMap<String, Vec<HashMap<String, Value>>> = HashMap::new();
    {
        let mut stmt = source.prepare("SELECT * FROM chunks ORDER BY paper_id,position,chunk_id")?;
        let cols: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let mut m = HashMap::new();
            for (i, c) in cols.iter().enumerate() {
                m.insert(c.clone(), sql_val(row, i)?);
            }
            let pid = m["paper_id"].as_str().unwrap().to_string();
            if selected.contains(&pid) {
                chunks_by_paper.entry(pid).or_default().push(m);
            }
        }
    }

    source.execute_batch("COMMIT")?;
    let mut changed = 0usize;
    let mut skipped = 0usize;
    let total = papers.len();
    for (index, paper) in papers.iter().enumerate() {
        let pid = paper["paper_id"].as_str().unwrap().to_string();
        let chunks = chunks_by_paper.remove(&pid).unwrap_or_default();
        let gv = |k: &str| paper.get(k).cloned().unwrap_or(Value::Null);
        let metadata = json!({
            "title": gv("title"), "authors": gv("authors"), "year": gv("year"),
            "doi": gv("doi"), "abstract": gv("abstract"),
        });
        let key = keys
            .get(&pid)
            .cloned()
            .unwrap_or_else(|| make_key(gv("title").as_str().unwrap_or(""), gv("authors").as_str().unwrap_or(""), gv("year").as_i64()));
        let chunks_json: Vec<Value> = chunks
            .iter()
            .map(|c| {
                let mut m = serde_json::Map::new();
                for (k, v) in c {
                    m.insert(k.clone(), v.clone());
                }
                Value::Object(m)
            })
            .collect();
        let digest = sha256_hex(&py_json(&json!([VERSION, topics_tuples(), metadata, key, chunks_json])));
        if existing.get(&pid) == Some(&digest) {
            skipped += 1;
        } else {
            let emphatic: HashSet<String> = matcher
                .topic_matches(&format!("{} {}", gv("title").as_str().unwrap_or(""), gv("abstract").as_str().unwrap_or("")))
                .into_iter()
                .map(|(t, _)| t)
                .collect();
            // mentions: tid -> Vec<(strength, position, chunk, matchpos)>
            let mut mentions: HashMap<String, Vec<(i64, i64, HashMap<String, Value>, usize)>> = HashMap::new();
            for chunk in &chunks {
                let score = section_score(chunk.get("section_name").and_then(|v| v.as_str()).unwrap_or(""));
                if score == 0 {
                    continue;
                }
                let raw = chunk.get("text").and_then(|v| v.as_str()).unwrap_or("");
                for (tid, position) in matcher.topic_matches(raw) {
                    let strength = score + if emphatic.contains(&tid) { 5 } else { 0 };
                    mentions.entry(tid).or_default().push((strength, chunk.get("position").and_then(|v| v.as_i64()).unwrap_or(0), chunk.clone(), position));
                }
            }
            let metadata_text = format!("{}\n{}", gv("title").as_str().unwrap_or(""), gv("abstract").as_str().unwrap_or(""));
            for (tid, position) in matcher.topic_matches(&metadata_text) {
                let mut fake = HashMap::new();
                fake.insert("chunk_id".into(), json!(""));
                fake.insert("section_name".into(), json!("Title / abstract"));
                fake.insert("text".into(), json!(metadata_text));
                mentions.entry(tid).or_default().push((6, -1, fake, position));
            }
            // Deleting the parent cascades into findings and checkpoints, even
            // for a title correction. Keep evidence for unchanged source text.
            let tx = dest.transaction()?;
            tx.execute(
                "INSERT INTO kg_papers VALUES(?,?,?,?,?,?,?,?,?,?)
                 ON CONFLICT(paper_id) DO UPDATE SET title=excluded.title, authors=excluded.authors,
                 year=excluded.year, citation_key=excluded.citation_key, doi=excluded.doi,
                 abstract=excluded.abstract, fingerprint=excluded.fingerprint,
                 chunk_count=excluded.chunk_count, indexed_at=excluded.indexed_at",
                rusqlite::params![
                    pid,
                    gv("title").as_str().filter(|s| !s.is_empty()).unwrap_or(&pid),
                    gv("authors").as_str().unwrap_or(""),
                    gv("year").as_i64(),
                    key,
                    gv("doi").as_str().unwrap_or(""),
                    gv("abstract").as_str().unwrap_or(""),
                    digest,
                    chunks.len() as i64,
                    now(),
                ],
            )?;
            if existing.contains_key(&pid) {
                tx.execute("DELETE FROM kg_mentions WHERE paper_id=?", [&pid])?;
                refresh_evidence(&tx, &pid, &chunks)?;
            }
            for (tid, mut candidates) in mentions {
                candidates.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
                for (strength, _, chunk, position) in candidates.into_iter().take(5) {
                    tx.execute(
                        "INSERT INTO kg_mentions VALUES(?,?,?,?,?,?,?,?) ON CONFLICT(topic_id,paper_id,chunk_id) DO NOTHING",
                        rusqlite::params![
                            tid,
                            pid,
                            chunk.get("chunk_id").and_then(|v| v.as_str()).unwrap_or(""),
                            chunk.get("section_name").and_then(|v| v.as_str()).unwrap_or(""),
                            chunk.get("page_start").and_then(|v| v.as_i64()),
                            chunk.get("page_end").and_then(|v| v.as_i64()),
                            snippet(chunk.get("text").and_then(|v| v.as_str()).unwrap_or(""), position, 650),
                            strength as f64,
                        ],
                    )?;
                }
            }
            tx.commit()?;
            changed += 1;
        }
        progress(index + 1, total);
    }
    // remove deleted papers
    let stale: Vec<String> = {
        let mut stmt = dest.prepare("SELECT paper_id FROM kg_papers")?;
        let mut rows = stmt.query([])?;
        let mut v = Vec::new();
        while let Some(row) = rows.next()? {
            let pid: String = row.get(0)?;
            if !all_ids.contains(&pid) {
                v.push(pid);
            }
        }
        v
    };
    let tx = dest.transaction()?;
    for pid in stale {
        tx.execute("DELETE FROM kg_papers WHERE paper_id=?", [&pid])?;
    }
    tx.execute("INSERT OR REPLACE INTO kg_meta VALUES('updated_at',?)", [now().to_string()])?;
    if paper_ids.is_none() {
        tx.execute("INSERT OR REPLACE INTO kg_meta VALUES('source_signature',?)", [&signature])?;
    }
    let stats = stats(&tx)?;
    tx.commit()?;
    Ok(json!({"changed": changed, "unchanged": skipped, "mapped_papers": stats["mapped_papers"], "topics": stats["topics"]}))
}

fn refresh_evidence(tx: &rusqlite::Transaction<'_>, pid: &str, chunks: &[HashMap<String, Value>]) -> Result<()> {
    let sources: HashMap<_, _> = chunks.iter().filter_map(|c| Some((c.get("chunk_id")?.as_str()?, c))).collect();
    for table in ["kg_claims", "kg_attempts"] {
        let mut stmt = tx.prepare(&format!("SELECT DISTINCT chunk_id,text_hash FROM {table} WHERE paper_id=?"))?;
        let saved = stmt.query_map([pid], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (id, hash) in saved {
            let unchanged = sources.get(id.as_str()).filter(|c| {
                c.get("text").and_then(Value::as_str).is_some_and(|text| sha256_hex(text) == hash)
            });
            if let Some(chunk) = unchanged {
                if table == "kg_claims" {
                    tx.execute("UPDATE kg_claims SET section_name=?,page_start=?,page_end=?
                                WHERE paper_id=? AND chunk_id=? AND text_hash=?",
                        rusqlite::params![chunk["section_name"].as_str().unwrap_or(""),
                            chunk["page_start"].as_i64(), chunk["page_end"].as_i64(), pid, id, hash])?;
                }
            } else {
                tx.execute(&format!("DELETE FROM {table} WHERE paper_id=? AND chunk_id=? AND text_hash=?"),
                    [pid, &id, &hash])?;
            }
        }
    }
    Ok(())
}

pub fn sql_val(row: &rusqlite::Row, i: usize) -> Result<Value> {
    Ok(match row.get_ref(i)? {
        rusqlite::types::ValueRef::Null => Value::Null,
        rusqlite::types::ValueRef::Integer(v) => json!(v),
        rusqlite::types::ValueRef::Real(v) => json!(v),
        rusqlite::types::ValueRef::Text(v) => json!(String::from_utf8_lossy(v)),
        rusqlite::types::ValueRef::Blob(v) => json!(v),
    })
}

pub fn writer_lock(cfg: &Config) -> Result<std::fs::File> {
    use fs2::FileExt;
    let path = cfg.knowledge_db_path().with_extension("lock");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = std::fs::OpenOptions::new().create(true).read(true).write(true).truncate(false).open(&path)?;
    file.try_lock_exclusive().map_err(|_| anyhow::anyhow!("The research map is already being updated. Try again when it finishes."))?;
    Ok(file)
}

pub fn stats(conn: &Connection) -> Result<Value> {
    let q = |sql: &str| -> Result<i64> { Ok(conn.query_row(sql, [], |r| r.get(0))?) };
    let updated_at: f64 = conn
        .query_row("SELECT value FROM kg_meta WHERE key='updated_at'", [], |r| r.get::<_, String>(0))
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0.0);
    Ok(json!({
        "papers": q("SELECT count(*) FROM kg_papers")?,
        "mapped_papers": q("SELECT count(DISTINCT paper_id) FROM kg_mentions")?,
        "topics": q("SELECT count(DISTINCT topic_id) FROM kg_mentions")?,
        "passages": q("SELECT count(DISTINCT chunk_id) FROM kg_mentions WHERE chunk_id!=''")?,
        "findings": q("SELECT count(*) FROM kg_claims")?,
        "papers_with_findings": q("SELECT count(DISTINCT paper_id) FROM kg_claims")?,
        "checked_chunks": q("SELECT count(*) FROM kg_attempts WHERE status='ok'")?,
        "updated_at": updated_at,
    }))
}

pub fn status(cfg: &Config) -> Result<Value> {
    let mut s = json!({
        "papers": 0, "mapped_papers": 0, "topics": 0, "passages": 0,
        "findings": 0, "papers_with_findings": 0, "checked_chunks": 0, "updated_at": 0,
    });
    let mut signature: Option<String> = None;
    if cfg.knowledge_db_path().exists() {
        let conn = connect(cfg, false)?;
        s = stats(&conn)?;
        signature = conn
            .query_row("SELECT value FROM kg_meta WHERE key='source_signature'", [], |r| r.get::<_, String>(0))
            .optional()?;
    }
    let library_papers: i64 = if cfg.rag_db_path().exists() {
        labui_core::db::open_readonly(&cfg.rag_db_path())?
            .query_row("SELECT count(*) FROM papers", [], |r| r.get(0))?
    } else {
        0
    };
    s["library_papers"] = json!(library_papers);
    s["needs_refresh"] = json!(library_papers != s["papers"].as_i64().unwrap_or(0) || signature.as_deref() != Some(source_signature(cfg)?.as_str()));
    Ok(s)
}

pub type Papers = HashMap<String, Value>;
pub type Memberships = HashMap<String, HashMap<String, f64>>;

pub fn scope(conn: &Connection, q: &str, year_from: Option<i64>, year_to: Option<i64>) -> Result<(Papers, Memberships)> {
    let topics = topic_by_id();
    let matcher = TopicMatcher::new()?;
    let mut papers: Papers = HashMap::new();
    {
        let mut stmt = conn.prepare("SELECT * FROM kg_papers ORDER BY paper_id")?;
        let cols: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let mut m = serde_json::Map::new();
            for (i, c) in cols.iter().enumerate() {
                m.insert(c.clone(), sql_val(row, i)?);
            }
            let v = Value::Object(m);
            let year = v["year"].as_i64();
            if year_from.map(|y| year.map(|yy| yy >= y).unwrap_or(false)).unwrap_or(true)
                && year_to.map(|y| year.map(|yy| yy <= y).unwrap_or(false)).unwrap_or(true)
            {
                papers.insert(v["paper_id"].as_str().unwrap().to_string(), v);
            }
        }
    }
    let mut memberships: Memberships = HashMap::new();
    {
        let mut stmt = conn.prepare("SELECT topic_id,paper_id,MAX(strength) strength FROM kg_mentions GROUP BY topic_id,paper_id")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let tid: String = row.get(0)?;
            let pid: String = row.get(1)?;
            let strength: f64 = row.get(2)?;
            if papers.contains_key(&pid) && topics.contains_key(&tid) {
                memberships.entry(tid).or_default().insert(pid, strength);
            }
        }
    }
    if !q.trim().is_empty() {
        let normalized = normalize(q).trim_start_matches('@').to_string();
        let mut matches: HashSet<String> = matcher.topic_matches(q).into_iter().map(|(t, _)| t).collect();
        for (tid, t) in &topics {
            if normalize(t["name"].as_str().unwrap_or("")).contains(&normalized)
                || t["aliases"].as_array().unwrap().iter().any(|a| normalize(a.as_str().unwrap_or("")).contains(&normalized))
            {
                matches.insert(tid.clone());
            }
        }
        let mut ids: HashSet<String> = matches.iter().filter_map(|tid| memberships.get(tid)).flat_map(|m| m.keys().cloned()).collect();
        for (pid, p) in &papers {
            let hay = normalize(
                &["title", "authors", "citation_key", "abstract"]
                    .iter()
                    .map(|k| p[*k].as_str().unwrap_or(""))
                    .collect::<Vec<_>>()
                    .join(" "),
            );
            if hay.contains(&normalized) {
                ids.insert(pid.clone());
            }
        }
        papers.retain(|pid, _| ids.contains(pid));
        for values in memberships.values_mut() {
            values.retain(|pid, _| papers.contains_key(pid));
        }
    }
    memberships.retain(|_, v| !v.is_empty());
    Ok((papers, memberships))
}

fn paper_label(p: &Value) -> String {
    match p["citation_key"].as_str().filter(|s| !s.is_empty()) {
        Some(k) => format!("@{k}"),
        None => p["title"].as_str().unwrap_or("").chars().take(35).collect(),
    }
}

fn topic_node(tid: &str, values: &HashMap<String, f64>) -> Value {
    let topics = topic_by_id();
    let t = &topics[tid];
    json!({
        "id": format!("topic:{tid}"), "name": t["name"], "type": "Topic",
        "category": t["category"], "color": color(t["category"].as_str().unwrap_or("")),
        "weight": values.len(), "paper_count": values.len(),
    })
}

fn paper_node(p: &Value) -> Value {
    json!({
        "id": format!("paper:{}", p["paper_id"].as_str().unwrap_or("")),
        "name": paper_label(p), "title": p["title"], "type": "Paper", "category": "Paper",
        "year": p["year"], "color": color("Paper"), "weight": 1, "paper_id": p["paper_id"],
    })
}

pub fn focused_scope(conn: &Connection, q: &str, focus: &str, year_from: Option<i64>, year_to: Option<i64>) -> Result<(Papers, Memberships)> {
    let (mut papers, mut memberships) = scope(conn, q, year_from, year_to)?;
    if let Some(tid) = focus.strip_prefix("topic:") {
        let ids: HashSet<String> = memberships.get(tid).map(|m| m.keys().cloned().collect()).unwrap_or_default();
        papers.retain(|pid, _| ids.contains(pid));
    } else if let Some(pid) = focus.strip_prefix("paper:") {
        let related: HashSet<String> = memberships.iter().filter(|(_, v)| v.contains_key(pid)).map(|(t, _)| t.clone()).collect();
        let ids: HashSet<String> = related.iter().filter_map(|t| memberships.get(t)).flat_map(|m| m.keys().cloned()).collect();
        papers.retain(|other, _| ids.contains(other));
    } else {
        anyhow::ensure!(focus.is_empty(), "Unknown map focus");
    }
    for values in memberships.values_mut() {
        values.retain(|pid, _| papers.contains_key(pid));
    }
    memberships.retain(|_, v| !v.is_empty());
    Ok((papers, memberships))
}

pub fn research_map(cfg: &Config, q: &str, focus: &str, category: &str, year_from: Option<i64>, year_to: Option<i64>, min_papers: usize, limit: usize) -> Result<Value> {
    if !cfg.knowledge_db_path().exists() {
        return Ok(json!({"nodes": [], "edges": [], "topics": [], "bridges": [], "comparisons": [], "gaps": [], "stats": status(cfg)?, "scope_papers": 0, "shown_papers": 0}));
    }
    let conn = connect(cfg, false)?;
    conn.execute_batch("BEGIN")?;
    let topics = topic_by_id();
    let matcher = TopicMatcher::new()?;
    let (papers, memberships) = focused_scope(&conn, q, focus, year_from, year_to)?;
    let total = papers.len().max(1) as f64;
    let mut eligible: Vec<String> = memberships
        .iter()
        .filter(|(tid, v)| v.len() >= min_papers && (category.is_empty() || topics[*tid]["category"].as_str() == Some(category)))
        .map(|(tid, _)| tid.clone())
        .collect();
    let topic_score = |tid: &String| -> f64 {
        let n = memberships[tid].len() as f64;
        n.sqrt() * (1.0 + total / n).ln()
    };
    let query_topics: HashSet<String> = matcher.topic_matches(q).into_iter().map(|(t, _)| t).collect();
    eligible.sort_by(|a, b| {
        let qa = !query_topics.contains(a);
        let qb = !query_topics.contains(b);
        qa.cmp(&qb)
            .then(topic_score(b).partial_cmp(&topic_score(a)).unwrap())
            .then(topics[a]["name"].as_str().cmp(&topics[b]["name"].as_str()))
    });
    if let Some(tid) = focus.strip_prefix("topic:") {
        if eligible.iter().any(|t| t == tid) {
            eligible.retain(|t| t != tid);
            eligible.insert(0, tid.to_string());
        }
    }
    let chosen: Vec<String> = eligible.iter().take(14.min(limit)).cloned().collect();
    let mut scores: HashMap<String, f64> = HashMap::new();
    let mut paper_topics: HashMap<String, HashSet<String>> = HashMap::new();
    for tid in &chosen {
        let specificity = (1.0 + total / memberships[tid].len() as f64).ln();
        for (pid, strength) in &memberships[tid] {
            *scores.entry(pid.clone()).or_insert(0.0) += specificity * strength;
            paper_topics.entry(pid.clone()).or_default().insert(tid.clone());
        }
    }
    let mut ordered: Vec<String> = scores.keys().cloned().collect();
    ordered.sort_by(|a, b| {
        scores[b].partial_cmp(&scores[a]).unwrap()
            .then(papers[b]["year"].as_i64().unwrap_or(0).cmp(&papers[a]["year"].as_i64().unwrap_or(0)))
            .then(a.cmp(b))
    });
    let mut selected: Vec<String> = Vec::new();
    if let Some(pid) = focus.strip_prefix("paper:") {
        if scores.contains_key(pid) {
            selected.push(pid.to_string());
        }
    }
    for tid in &chosen {
        if selected.iter().any(|pid| memberships[tid].contains_key(pid)) {
            continue;
        }
        if let Some(candidate) = ordered.iter().find(|pid| memberships[tid].contains_key(*pid) && !selected.contains(*pid)) {
            if selected.len() < limit {
                selected.push(candidate.clone());
            }
        }
    }
    let need = limit.saturating_sub(selected.len());
    let extra: Vec<String> = ordered.iter().filter(|p| !selected.contains(p)).take(need).cloned().collect();
    selected.extend(extra);
    let mut nodes: Vec<Value> = chosen.iter().map(|tid| topic_node(tid, &memberships[tid])).collect();
    nodes.extend(selected.iter().map(|pid| paper_node(&papers[pid])));
    let mut edges: Vec<Value> = Vec::new();
    for tid in &chosen {
        for (pid, strength) in &memberships[tid] {
            if selected.contains(pid) {
                edges.push(json!({
                    "id": format!("{tid}:{pid}"), "source": format!("topic:{tid}"), "target": format!("paper:{pid}"),
                    "relation": "mentions", "weight": strength, "kind": "mention",
                    "description": "Explicit topic mention; inspect to read the source.",
                }));
            }
        }
    }
    let edges = readable_edges(edges);
    let topic_list: Vec<Value> = eligible
        .iter()
        .map(|tid| {
            let mut t = topics[tid].clone();
            t["paper_count"] = json!(memberships[tid].len());
            t["id"] = json!(format!("topic:{tid}"));
            t
        })
        .collect();
    let mut bridges: Vec<Value> = Vec::new();
    for pid in &ordered {
        let tids = &paper_topics[pid];
        let categories: HashSet<&str> = tids.iter().map(|t| topics[t]["category"].as_str().unwrap_or("")).collect();
        if categories.len() >= 3 {
            let mut node = paper_node(&papers[pid]);
            let mut names: Vec<&str> = tids.iter().map(|t| topics[t]["name"].as_str().unwrap_or("")).collect();
            names.sort();
            node["topics"] = json!(names);
            node["category_count"] = json!(categories.len());
            bridges.push(node);
            if bridges.len() == 6 {
                break;
            }
        }
    }
    let gaps = coverage_pairs(&memberships, &topics);
    let claim_topics: HashSet<String> = match focus.strip_prefix("topic:") {
        Some(tid) => [tid.to_string()].into_iter().collect(),
        None => matcher.topic_matches(q).into_iter().map(|(t, _)| t).collect(),
    };
    let comparisons = comparisons(&conn, &papers.keys().cloned().collect(), &claim_topics, &matcher)?;
    Ok(json!({
        "nodes": nodes, "edges": edges, "topics": topic_list, "bridges": bridges,
        "gaps": gaps, "comparisons": comparisons,
        "scope_papers": papers.len(), "shown_papers": selected.len(), "stats": stats(&conn)?,
    }))
}

fn readable_edges(edges: Vec<Value>) -> Vec<Value> {
    let mut ordered = edges;
    ordered.sort_by(|a, b| {
        b["weight"].as_f64().unwrap_or(0.0).partial_cmp(&a["weight"].as_f64().unwrap_or(0.0)).unwrap()
            .then(a["id"].as_str().cmp(&b["id"].as_str()))
    });
    let mut parent: HashMap<String, String> = HashMap::new();
    fn root(parent: &mut HashMap<String, String>, node: &str) -> String {
        parent.entry(node.to_string()).or_insert_with(|| node.to_string());
        let mut cur = node.to_string();
        while parent[&cur] != cur {
            let gp = parent[&parent[&cur]].clone();
            parent.insert(cur.clone(), gp);
            cur = parent[&cur].clone();
        }
        cur
    }
    let mut selected: HashMap<String, Value> = HashMap::new();
    let mut count: HashMap<String, usize> = HashMap::new();
    for edge in &ordered {
        let target = edge["target"].as_str().unwrap().to_string();
        if count.get(&target).copied().unwrap_or(0) < 3 {
            selected.insert(edge["id"].as_str().unwrap().to_string(), edge.clone());
            *count.entry(target.clone()).or_insert(0) += 1;
            let a = root(&mut parent, edge["source"].as_str().unwrap());
            let b = root(&mut parent, &target);
            parent.insert(a, b);
        }
    }
    for edge in &ordered {
        let a = root(&mut parent, edge["source"].as_str().unwrap());
        let b = root(&mut parent, edge["target"].as_str().unwrap());
        if a != b {
            selected.insert(edge["id"].as_str().unwrap().to_string(), edge.clone());
            parent.insert(a, b);
        }
    }
    selected.into_values().collect()
}

fn coverage_pairs(memberships: &Memberships, topics: &HashMap<String, Value>) -> Vec<Value> {
    let mut eligible: Vec<&String> = memberships.iter().filter(|(_, v)| v.len() >= 3).map(|(t, _)| t).collect();
    eligible.sort_by(|a, b| memberships[*a].len().cmp(&memberships[*b].len()).then(a.cmp(b)));
    let mut pairs = Vec::new();
    for i in 0..eligible.len() {
        for j in i + 1..eligible.len() {
            let (left, right) = (eligible[i], eligible[j]);
            let (a, b) = (&topics[left], &topics[right]);
            let ca = a["category"].as_str().unwrap_or("");
            let cb = b["category"].as_str().unwrap_or("");
            let special = ["Characterization", "Generation", "Applications"];
            if ca == cb || !(special.contains(&ca) || special.contains(&cb)) {
                continue;
            }
            let overlap = memberships[left].keys().any(|pid| memberships[right].contains_key(pid));
            if !overlap {
                pairs.push(json!({
                    "left": format!("topic:{left}"), "right": format!("topic:{right}"),
                    "name": format!("{} + {}", a["name"].as_str().unwrap_or(""), b["name"].as_str().unwrap_or("")),
                    "left_count": memberships[left].len(), "right_count": memberships[right].len(),
                    "shared_papers": 0,
                }));
            }
        }
    }
    pairs.truncate(5);
    pairs
}

fn comparisons(conn: &Connection, allowed: &HashSet<String>, topic_ids: &HashSet<String>, matcher: &TopicMatcher) -> Result<Vec<Value>> {
    let mut pairs: HashMap<(String, String), Vec<Value>> = HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT c.*,p.title,p.citation_key,p.year FROM kg_claims c JOIN kg_papers p USING(paper_id) WHERE relation IN ('increases','decreases','no_detected_effect') ORDER BY c.created_at DESC",
    )?;
    let cols: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let mut m = serde_json::Map::new();
        for (i, c) in cols.iter().enumerate() {
            m.insert(c.clone(), sql_val(row, i)?);
        }
        let v = Value::Object(m);
        let pid = v["paper_id"].as_str().unwrap_or("");
        if allowed.contains(pid)
            && (topic_ids.is_empty() || matcher.topic_matches(v["quote"].as_str().unwrap_or("")).iter().any(|(t, _)| topic_ids.contains(t)))
        {
            pairs
                .entry((v["source_key"].as_str().unwrap_or("").to_string(), v["target_key"].as_str().unwrap_or("").to_string()))
                .or_default()
                .push(v);
        }
    }
    let mut result = Vec::new();
    for claims in pairs.values() {
        let relations: HashSet<&str> = claims.iter().map(|c| c["relation"].as_str().unwrap_or("")).collect();
        let pids: HashSet<&str> = claims.iter().map(|c| c["paper_id"].as_str().unwrap_or("")).collect();
        if relations.len() > 1 && pids.len() > 1 {
            let mut representatives: Vec<Value> = Vec::new();
            let mut seen_rel: HashSet<String> = HashSet::new();
            let mut seen_papers: HashSet<String> = HashSet::new();
            for claim in claims {
                let rel = claim["relation"].as_str().unwrap_or("").to_string();
                if !seen_rel.contains(&rel) {
                    representatives.push(claim.clone());
                    seen_rel.insert(rel);
                    seen_papers.insert(claim["paper_id"].as_str().unwrap_or("").to_string());
                }
            }
            for claim in claims {
                let pid = claim["paper_id"].as_str().unwrap_or("").to_string();
                if !seen_papers.contains(&pid) {
                    representatives.push(claim.clone());
                    seen_papers.insert(pid);
                }
                if representatives.len() >= 8 {
                    break;
                }
            }
            result.push(json!({
                "source": claims[0]["source"], "target": claims[0]["target"],
                "claims": representatives, "label": "Different reported effects — compare conditions",
            }));
        }
    }
    result.truncate(8);
    Ok(result)
}

pub fn inspect_node(cfg: &Config, node_id: &str, q: &str, year_from: Option<i64>, year_to: Option<i64>, paper_offset: usize, paper_limit: usize) -> Result<Value> {
    let conn = connect(cfg, false)?;
    conn.execute_batch("BEGIN")?;
    let topics = topic_by_id();
    let matcher = TopicMatcher::new()?;
    let (papers, memberships) = scope(&conn, q, year_from, year_to)?;
    let (node, pids, clause, param): (Value, HashSet<String>, &str, String);
    if let Some(tid) = node_id.strip_prefix("topic:") {
        if !topics.contains_key(tid) {
            anyhow::bail!("This topic or paper is not in the current map.");
        }
        pids = memberships.get(tid).map(|m| m.keys().cloned().collect()).unwrap_or_default();
        node = topic_node(tid, &pids.iter().map(|p| (p.clone(), 1.0)).collect());
        clause = "m.topic_id=?";
        param = tid.to_string();
    } else if let Some(pid) = node_id.strip_prefix("paper:") {
        if !papers.contains_key(pid) {
            anyhow::bail!("This topic or paper is not in the current map.");
        }
        let mut n = paper_node(&papers[pid]);
        n["abstract"] = papers[pid]["abstract"].clone();
        n["authors"] = papers[pid]["authors"].clone();
        n["doi"] = papers[pid]["doi"].clone();
        node = n;
        pids = [pid.to_string()].into_iter().collect();
        clause = "m.paper_id=?";
        param = pid.to_string();
    } else {
        anyhow::bail!("This topic or paper is not in the current map.");
    }
    let mut passages: Vec<Value> = Vec::new();
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    {
        let mut stmt = conn.prepare(&format!(
            "SELECT m.*,p.title,p.citation_key,p.year FROM kg_mentions m JOIN kg_papers p USING(paper_id) WHERE {clause} ORDER BY strength DESC,p.year DESC,m.paper_id,m.chunk_id"
        ))?;
        let cols: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
        let mut rows = stmt.query([&param])?;
        while let Some(row) = rows.next()? {
            let mut m = serde_json::Map::new();
            for (i, c) in cols.iter().enumerate() {
                m.insert(c.clone(), sql_val(row, i)?);
            }
            let v = Value::Object(m);
            let pid = v["paper_id"].as_str().unwrap_or("").to_string();
            let cid = v["chunk_id"].as_str().unwrap_or("").to_string();
            if !pids.contains(&pid) || counts.get(&pid).copied().unwrap_or(0) >= 2 || seen.contains(&(pid.clone(), cid.clone())) {
                continue;
            }
            passages.push(v);
            *counts.entry(pid.clone()).or_insert(0) += 1;
            seen.insert((pid, cid));
            if passages.len() >= 16 {
                break;
            }
        }
    }
    let mut related: Vec<Value> = Vec::new();
    if let Some(pid) = node_id.strip_prefix("paper:") {
        let own: HashSet<String> = memberships.iter().filter(|(_, v)| v.contains_key(pid)).map(|(t, _)| t.clone()).collect();
        let mut scores: HashMap<String, f64> = HashMap::new();
        let mut common: HashMap<String, Vec<String>> = HashMap::new();
        for tid in &own {
            for other in memberships[tid].keys() {
                if other != pid {
                    *scores.entry(other.clone()).or_insert(0.0) += (1.0 + papers.len().max(1) as f64 / memberships[tid].len() as f64).ln();
                    common.entry(other.clone()).or_default().push(topics[tid]["name"].as_str().unwrap_or("").to_string());
                }
            }
        }
        let mut order: Vec<(String, f64)> = scores.into_iter().collect();
        order.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
        for (other, _) in order.into_iter().take(8) {
            let mut n = paper_node(&papers[&other]);
            let mut shared = common[&other].clone();
            shared.sort();
            n["shared_topics"] = json!(shared);
            related.push(n);
        }
    }
    let mut claims: Vec<Value> = Vec::new();
    {
        let mut stmt = conn.prepare("SELECT c.*,p.title,p.citation_key,p.year FROM kg_claims c JOIN kg_papers p USING(paper_id) ORDER BY c.created_at DESC")?;
        let cols: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let mut m = serde_json::Map::new();
            for (i, c) in cols.iter().enumerate() {
                m.insert(c.clone(), sql_val(row, i)?);
            }
            let v = Value::Object(m);
            let pid = v["paper_id"].as_str().unwrap_or("");
            if pids.contains(pid)
                && (!node_id.starts_with("topic:") || matcher.topic_matches(v["quote"].as_str().unwrap_or("")).iter().any(|(t, _)| t == &node_id[6..]))
            {
                claims.push(v);
                if claims.len() >= 30 {
                    break;
                }
            }
        }
    }
    let mut node = node;
    node["paper_count"] = json!(pids.len());
    let mut ordered_papers: Vec<String> = pids.iter().cloned().collect();
    ordered_papers.sort_by(|a, b| {
        papers[b]["year"].as_i64().unwrap_or(0).cmp(&papers[a]["year"].as_i64().unwrap_or(0))
            .then(papers[a]["title"].as_str().cmp(&papers[b]["title"].as_str()))
            .then(a.cmp(b))
    });
    let page: Vec<Value> = ordered_papers
        .iter()
        .skip(paper_offset)
        .take(paper_limit)
        .map(|pid| paper_node(&papers[pid]))
        .collect();
    let next = if paper_offset + paper_limit < pids.len() { json!(paper_offset + paper_limit) } else { Value::Null };
    let topic_nodes: Vec<Value> = memberships
        .iter()
        .filter(|(_, v)| v.keys().any(|pid| pids.contains(pid)))
        .map(|(tid, v)| topic_node(tid, v))
        .collect();
    let mut sorted_pids: Vec<String> = pids.iter().cloned().collect();
    sorted_pids.sort();
    Ok(json!({
        "node": node, "passages": passages, "related": related, "claims": claims,
        "topics": topic_nodes, "paper_ids": sorted_pids, "papers": page, "next_paper_offset": next,
    }))
}

#[allow(dead_code)]
fn _path_check(p: &Path) -> bool {
    p.exists()
}
