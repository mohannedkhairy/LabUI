//! Library organiser, matching library_routes.py. Reads never initialize JFR.
use std::{collections::{HashMap, HashSet}, sync::Arc};
use axum::{extract::{Path, Query, State}, http::StatusCode, response::{IntoResponse, Response}, routing::{delete, get, post, put}, Json, Router};
use labui_core::Config;
use serde::Deserialize;
use serde_json::{json, Value};
use crate::AppState;
use unicode_casefold::UnicodeCaseFold;
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

const DDL: &str = "
CREATE TABLE IF NOT EXISTS library_folder(id TEXT PRIMARY KEY,name TEXT NOT NULL COLLATE NOCASE UNIQUE);
CREATE TABLE IF NOT EXISTS library_membership(paper_id TEXT PRIMARY KEY,folder_id TEXT NOT NULL REFERENCES library_folder(id) ON DELETE CASCADE);
";

pub fn routes() -> Router<Arc<AppState>> {
    Router::new().route("/library", get(library_list))
        .route("/library/review-preview", get(review_preview))
        .route("/library/folders", post(create_folder))
        .route("/library/folders/{id}", delete(delete_folder))
        .route("/library/membership", put(assign_folder))
}

fn error(status: StatusCode, msg: impl ToString) -> Response {
    (status, Json(json!({"detail":msg.to_string()}))).into_response()
}
fn result(r: anyhow::Result<Value>) -> Response {
    match r { Ok(v) => Json(v).into_response(), Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR,e) }
}
fn writable(cfg: &Config) -> Option<Response> {
    (!cfg.allow_writes).then(|| error(StatusCode::CONFLICT,"writes disabled: open a writable library first"))
}
fn open_writer(cfg: &Config) -> anyhow::Result<rusqlite::Connection> {
    let conn = labui_lab::open(&labui_lab::Paths::from_config(cfg))?;
    conn.execute_batch(DDL)?;
    Ok(conn)
}
fn table(conn: &rusqlite::Connection, name: &str) -> bool {
    conn.query_row("SELECT 1 FROM sqlite_master WHERE name=?", [name], |_| Ok(())).is_ok()
}
pub(crate) fn papers(cfg: &Config) -> anyhow::Result<Vec<Value>> {
    if !cfg.rag_db_path().exists() { return Ok(vec![]); }
    let conn = labui_core::db::open_readonly(&cfg.rag_db_path())?;
    let columns: HashSet<String> = conn.prepare("PRAGMA table_info(papers)")?
        .query_map([], |r| r.get(1))?.collect::<Result<_,_>>()?;
    if !columns.contains("paper_id") { return Ok(vec![]); }
    let fields: Vec<&str> = ["paper_id","title","authors","year","doi","journal","abstract","source_pdf"]
        .into_iter().filter(|f| columns.contains(*f)).collect();
    let mut stmt = conn.prepare(&format!("SELECT {} FROM papers ORDER BY title COLLATE NOCASE,paper_id",fields.join(",")))?;
    let rows=stmt.query_map([], labui_lab::row_to_json)?.collect::<Result<_,_>>()?;
    Ok(rows)
}
#[derive(Deserialize)]
struct ListQuery {
    #[serde(default)] q: String,
    #[serde(default)] folder: String,
    #[serde(default = "one")] page: usize,
    #[serde(default = "thirty")] page_size: usize,
}
fn one() -> usize { 1 }
fn thirty() -> usize { 30 }

async fn library_list(State(state): State<Arc<AppState>>, Query(q): Query<ListQuery>) -> Response {
    if q.page == 0 || !(1..=100).contains(&q.page_size) {
        return error(StatusCode::UNPROCESSABLE_ENTITY,"page must be positive; page_size must be between 1 and 100");
    }
    result(list(&state.config,q))
}
#[derive(Default)]
struct Organization {
    membership: HashMap<String, String>,
    notes: HashMap<String, i64>,
    folders: Vec<Value>,
}

fn organization(cfg: &Config) -> anyhow::Result<Organization> {
    let mut membership: HashMap<String,String> = HashMap::new();
    let mut notes: HashMap<String,i64> = HashMap::new();
    let mut folders: Vec<Value> = vec![];
    if cfg.jfr_db_path().exists() {
        let conn = labui_core::db::open_readonly(&cfg.jfr_db_path())?;
        conn.execute_batch("BEGIN")?;
        if table(&conn,"library_membership") {
            membership = conn.prepare("SELECT paper_id,folder_id FROM library_membership")?
                .query_map([],|r|Ok((r.get(0)?,r.get(1)?)))?.collect::<Result<_,_>>()?;
        }
        if table(&conn,"review_note") {
            notes = conn.prepare("SELECT paper_id,COUNT(*) FROM review_note GROUP BY paper_id")?
                .query_map([],|r|Ok((r.get(0)?,r.get(1)?)))?.collect::<Result<_,_>>()?;
        }
        if table(&conn,"library_folder") {
            folders = conn.prepare("SELECT * FROM library_folder ORDER BY name COLLATE NOCASE")?
                .query_map([],labui_lab::row_to_json)?.collect::<Result<_,_>>()?;
        }
    }
    Ok(Organization { membership, notes, folders })
}

fn list(cfg: &Config, q: ListQuery) -> anyhow::Result<Value> {
    let papers = papers(cfg)?;
    let Organization { membership, notes, mut folders } = organization(cfg)?;
    let valid: HashSet<&str> = papers.iter().filter_map(|p|p["paper_id"].as_str()).collect();
    for f in &mut folders {
        let id = f["id"].as_str().unwrap_or("");
        f["count"] = json!(membership.iter().filter(|(p,f)|valid.contains(p.as_str()) && f.as_str()==id).count());
    }
    let total_all = papers.len();
    let unfiled = papers.iter().filter(|p|!membership.contains_key(p["paper_id"].as_str().unwrap_or(""))).count();
    // Unicode case folding, not only lowercasing (e.g. Straße matches STRASSE).
    let fold = |s: &str| s.case_fold().collect::<String>();
    let query = fold(q.q.trim());
    let mut filtered: Vec<Value> = papers.into_iter().filter(|p| {
        let pid = p["paper_id"].as_str().unwrap_or("");
        let folder_ok = q.folder.is_empty() || (q.folder=="unfiled" && !membership.contains_key(pid))
            || membership.get(pid).is_some_and(|f| *f==q.folder);
        let searchable = ["title","authors","year","doi","journal"].map(|k|match &p[k] {
            Value::String(s)=>s.clone(), Value::Number(n)=>n.to_string(), _=>String::new()
        }).join(" ");
        folder_ok && (query.is_empty() || fold(&searchable).contains(&query))
    }).collect();
    let total = filtered.len();
    let start = q.page.saturating_sub(1).saturating_mul(q.page_size);
    let items: Vec<Value> = filtered.drain(..).skip(start).take(q.page_size).map(|mut p| {
        let pid = p["paper_id"].as_str().unwrap_or("").to_string();
        p["folder_id"] = json!(membership.get(&pid));
        p["note_count"] = json!(notes.get(&pid).copied().unwrap_or(0));
        p["has_pdf"] = json!(p["source_pdf"].as_str().is_some_and(|s|!s.is_empty()));
        p.as_object_mut().unwrap().remove("source_pdf");
        p
    }).collect();
    Ok(json!({"papers":items,"total":total,"total_all":total_all,"unfiled":unfiled,"folders":folders,"page":q.page,"page_size":q.page_size}))
}


const STOP_TITLE_WORDS: &[&str] = &[
    "a", "an", "the", "of", "and", "or", "in", "on", "for", "to", "with", "by", "from", "as", "at",
    "into", "via", "using", "study", "studies", "based", "effect", "effects", "role", "new", "novel",
    "toward", "towards", "their", "its", "this", "that",
];

fn title_fold(value: &str) -> String {
    value.nfkd().case_fold().collect()
}

fn title_tokens(value: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let flush = |current: &mut String, tokens: &mut Vec<String>| {
        if !current.is_empty() {
            let token = std::mem::take(current);
            if token.chars().count() > 1 && !STOP_TITLE_WORDS.contains(&token.as_str()) {
                tokens.push(token);
            }
        }
    };
    for ch in title_fold(value).chars() {
        if ch.is_alphanumeric() {
            current.push(ch);
        } else if is_combining_mark(ch) {
            continue;
        } else {
            flush(&mut current, &mut tokens);
        }
    }
    flush(&mut current, &mut tokens);
    tokens
}

fn title_overlap(a: &HashSet<String>, b: &HashSet<String>) -> (f64, usize) {
    if a.is_empty() || b.is_empty() {
        return (0.0, 0);
    }
    let shared = a.intersection(b).count();
    (shared as f64 / a.len().min(b.len()) as f64, shared)
}

fn round3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

fn text_field(value: &Value, key: &str) -> String {
    match &value[key] {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(flag) => flag.to_string(),
        _ => String::new(),
    }
}

#[derive(Clone)]
struct ReviewRecord {
    normalized_doi: String,
    title_key: String,
    words: HashSet<String>,
    paper_id: String,
    title: String,
    authors: String,
    year: Option<i64>,
    year_missing: bool,
    doi: String,
    journal: String,
    raw_doi: String,
    raw_abstract: String,
    abstract_present: bool,
    note_count: i64,
    has_pdf: bool,
}

impl ReviewRecord {
    fn candidate(&self) -> Value {
        json!({
            "paper_id": self.paper_id,
            "title": self.title,
            "authors": self.authors,
            "year": self.year,
            "doi": self.doi,
            "journal": self.journal,
            "abstract_present": self.abstract_present,
            "note_count": self.note_count,
            "has_pdf": self.has_pdf,
        })
    }
}

fn valid_year(value: Option<i64>) -> Option<i64> {
    value.filter(|year| (1000..=2100).contains(year))
}

fn compatible_years(a: &ReviewRecord, b: &ReviewRecord) -> bool {
    !(a.year.is_some() && b.year.is_some() && (a.year.unwrap() - b.year.unwrap()).abs() > 1)
}

fn duplicate_candidate(a: &ReviewRecord, b: &ReviewRecord) -> Option<Value> {
    let doi_a = &a.normalized_doi;
    let doi_b = &b.normalized_doi;
    if !doi_a.is_empty() && !doi_b.is_empty() && doi_a != doi_b {
        return None;
    }
    let fold_a = &a.title_key;
    let fold_b = &b.title_key;
    let title_verified = !fold_a.is_empty() && fold_a == fold_b;
    let (overlap, shared) = title_overlap(&a.words, &b.words);
    let year_conflict = a.year.is_some() && b.year.is_some() && (a.year.unwrap() - b.year.unwrap()).abs() > 1;
    let doi_verified = !doi_a.is_empty() && doi_a == doi_b;
    if !doi_verified && (year_conflict || !(title_verified || (overlap >= 0.9 && shared >= 4))) {
        return None;
    }
    let (first, second) = if a.paper_id <= b.paper_id { (a, b) } else { (b, a) };
    let score = if doi_verified || title_verified { 1.0 } else { round3(overlap) };
    Some(json!({
        "candidates": [first.candidate(), second.candidate()],
        "match": if doi_verified { "doi" } else { "title" },
        "score": score,
        "shared_tokens": shared,
        "title_verified": title_verified,
        "doi_verified": doi_verified,
        "year_conflict": year_conflict,
        "recommendation": "Review only: records stay separate unless you approve a merge.",
    }))
}

fn enrichment_suggestions(target: &ReviewRecord, source: &ReviewRecord) -> Vec<Value> {
    let mut suggestions = Vec::new();
    let doi_a = &target.normalized_doi;
    let doi_b = &source.normalized_doi;
    let conflicting_dois = !doi_a.is_empty() && !doi_b.is_empty() && doi_a != doi_b;
    let fold_a = &target.title_key;
    let fold_b = &source.title_key;
    let title_verified = !fold_a.is_empty() && fold_a == fold_b;
    let doi_verified = !doi_a.is_empty() && !doi_b.is_empty() && doi_a == doi_b;
    if !title_verified && !doi_verified { return suggestions; }
    let target_doi_blank = target.raw_doi.trim().is_empty();
    let target_year_blank = target.year_missing;
    let target_abstract_blank = target.raw_abstract.trim().is_empty();
    let source_year = source.year;
    let source_abstract = source.raw_abstract.trim();
    if target_doi_blank
        && !source.doi.is_empty()
        && !doi_b.is_empty()
        && title_verified
        && compatible_years(target, source)
    {
        suggestions.push(json!({
            "field": "doi",
            "current": "",
            "suggested": doi_b,
            "source_paper_id": source.paper_id,
            "source_title": source.title,
            "reason": "Exact normalized title match with a record that has a verified DOI.",
            "title_verified": true,
            "doi_verified": true,
            "truncated": false,
        }));
    }
    if target_year_blank && source_year.is_some() && !conflicting_dois {
        if doi_verified || (title_verified && doi_a.is_empty()) {
            suggestions.push(json!({
                "field": "year",
                "current": null,
                "suggested": source.year,
                "source_paper_id": source.paper_id,
                "source_title": source.title,
                "reason": if doi_verified { "Same verified DOI with a publication year." } else { "Exact normalized title match with a record that has a publication year." },
                "title_verified": title_verified,
                "doi_verified": doi_verified,
                "truncated": false,
            }));
        }
    }
    if target_abstract_blank && !source_abstract.is_empty() && !conflicting_dois && compatible_years(target, source) {
        if doi_verified || (title_verified && !(!doi_a.is_empty() && !doi_b.is_empty())) {
            let truncated = source_abstract.chars().count() > 64000;
            let clipped: String = source_abstract.chars().take(64000).collect();
            suggestions.push(json!({
                "field": "abstract",
                "current": "",
                "suggested": clipped,
                "source_paper_id": source.paper_id,
                "source_title": source.title,
                "reason": if doi_verified { "Same verified DOI with an abstract." } else { "Exact normalized title match with a record that has an abstract." },
                "title_verified": title_verified,
                "doi_verified": doi_verified,
                "truncated": truncated,
            }));
        }
    }
    suggestions
}

fn suspect_char(ch: char) -> bool {
    matches!(ch, '\u{2800}'..='\u{28ff}' | '\u{fffd}')
}

fn title_repair(target: &ReviewRecord, records: &[ReviewRecord]) -> Value {
    let doi = &target.normalized_doi;
    let sources: Vec<_> = records.iter().filter(|other| {
        !doi.is_empty() && &other.normalized_doi == doi && compatible_years(target, other)
            && !other.title.trim().is_empty() && !other.title.chars().any(suspect_char)
    }).collect();
    let mut suggested = None;
    let mut source_id = None;
    let mut reason = "Check the original PDF. The missing text cannot be inferred safely.";
    if let Some(source) = sources.iter().min_by_key(|s| &s.paper_id) {
        if sources.iter().all(|s| s.title == source.title) {
            source_id = Some(&source.paper_id);
            suggested = Some(source.title.clone());
            reason = "Clean local title with the same DOI and compatible year.";
        }
    } else if !target.title.contains('\u{fffd}') {
        let clean = target.title.split_whitespace().filter(|part| !part.chars().all(suspect_char))
            .collect::<Vec<_>>().join(" ");
        if !clean.is_empty() && !clean.chars().any(suspect_char) {
            suggested = Some(clean);
            reason = "Isolated Braille symbols omitted. Check the original PDF before editing.";
        }
    }
    json!({"paper_id": target.paper_id, "current": target.title, "suggested": suggested,
           "source_paper_id": source_id, "reason": reason})
}

pub fn review_preview_payload(cfg: &Config) -> anyhow::Result<Value> {
    let rows = papers(cfg)?;
    let Organization { membership, notes, folders } = organization(cfg)?;
    let topics: Vec<_> = folders.iter().filter_map(|folder| {
        let mut terms = title_tokens(folder["name"].as_str()?);
        terms.sort();
        terms.dedup();
        terms.iter().any(|t| t.chars().count() >= 3 && t.chars().all(char::is_alphabetic))
            .then_some((folder, terms))
    }).collect();
    let mut records: Vec<ReviewRecord> = Vec::with_capacity(rows.len());
    for raw in &rows {
        let paper_id = text_field(raw, "paper_id");
        let title = text_field(raw, "title");
        let authors = text_field(raw, "authors");
        let raw_year = raw["year"].as_i64();
        let year = valid_year(raw_year);
        let year_missing = raw["year"].is_null();
        let doi = text_field(raw, "doi");
        let journal = text_field(raw, "journal");
        let raw_abstract = text_field(raw, "abstract");
        let abstract_present = !raw_abstract.trim().is_empty();
        let raw_doi = text_field(raw, "doi");
        let has_pdf = !text_field(raw, "source_pdf").is_empty()
            || raw["has_pdf"].as_bool().unwrap_or(false);
        records.push(ReviewRecord {
            normalized_doi: labui_scout::sources::normalize_doi(&doi),
            title_key: labui_scout::fingerprint(&title),
            words: title_tokens(&title).into_iter().collect(),
            paper_id,
            title,
            authors,
            year,
            year_missing,
            doi,
            journal,
            raw_doi,
            raw_abstract,
            abstract_present,
            note_count: notes.get(raw["paper_id"].as_str().unwrap_or("")).copied().unwrap_or(0),
            has_pdf,
        });
    }
    let mut duplicates = Vec::new();
    for i in 0..records.len() {
        for j in (i + 1)..records.len() {
            if let Some(candidate) = duplicate_candidate(&records[i], &records[j]) {
                duplicates.push(candidate);
            }
        }
    }
    duplicates.sort_by(|a, b| {
        let score = |value: &Value| value["score"].as_f64().unwrap_or(0.0);
        let id = |value: &Value, index: usize| value["candidates"][index]["paper_id"].as_str().unwrap_or("").to_string();
        score(b).partial_cmp(&score(a)).unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| id(a, 0).cmp(&id(b, 0)))
            .then_with(|| id(a, 1).cmp(&id(b, 1)))
    });
    let mut enrichment = Vec::new();
    let mut ordered: Vec<&ReviewRecord> = records.iter().collect();
    ordered.sort_by(|a, b| a.paper_id.cmp(&b.paper_id));
    let mut title_repairs = Vec::new();
    let mut folder_suggestions = Vec::new();
    for target in ordered {
        if target.title.chars().any(suspect_char) {
            title_repairs.push(title_repair(target, &records));
        }
        if !topics.is_empty() && !membership.contains_key(&target.paper_id) {
            let words = &target.words;
            let mut matches = topics.iter().filter(|(_, terms)| terms.iter().all(|t| words.contains(t)));
            if let (Some((folder, terms)), None) = (matches.next(), matches.next()) {
                folder_suggestions.push(json!({
                    "paper_id": target.paper_id, "title": target.title, "matched_terms": terms,
                    "folder_id": folder["id"], "folder_name": folder["name"],
                }));
            }
        }
        let missing = target.raw_doi.trim().is_empty()
            || target.year_missing
            || target.raw_abstract.trim().is_empty();
        if !missing {
            continue;
        }
        let mut chosen: [Option<((bool, bool, String), Value)>; 3] = [None, None, None];
        for source in &records {
            if source.paper_id == target.paper_id {
                continue;
            }
            for suggestion in enrichment_suggestions(target, source) {
                let field = suggestion["field"].as_str().unwrap_or("");
                let index = match field {
                    "doi" => 0,
                    "year" => 1,
                    "abstract" => 2,
                    _ => continue,
                };
                let rank = (
                    !suggestion["title_verified"].as_bool().unwrap_or(false),
                    !suggestion["doi_verified"].as_bool().unwrap_or(false),
                    source.paper_id.clone(),
                );
                let replace = match &chosen[index] {
                    None => true,
                    Some((existing, _)) => rank < *existing,
                };
                if replace {
                    chosen[index] = Some((rank, suggestion));
                }
            }
        }
        let suggestions: Vec<Value> = chosen.into_iter().flatten().map(|(_, value)| value).collect();
        if !suggestions.is_empty() {
            enrichment.push(json!({
                "paper_id": target.paper_id,
                "title": target.title,
                "suggestions": suggestions,
            }));
        }
    }
    Ok(json!({
        "duplicates": duplicates,
        "enrichment": enrichment,
        "folder_suggestions": folder_suggestions,
        "title_repairs": title_repairs,
        "external_lookups": false,
        "records_modified": false,
        "note": "Preview only. No external lookups were made; no records were merged or changed.",
    }))
}

async fn review_preview(State(state): State<Arc<AppState>>) -> Response {
    result(review_preview_payload(&state.config))
}

#[derive(Deserialize)]
struct FolderIn { name: String }
async fn create_folder(State(state): State<Arc<AppState>>, Json(body): Json<FolderIn>) -> Response {
    if let Some(r)=writable(&state.config) { return r; }
    if body.name.is_empty() || body.name.chars().count()>100 {
        return error(StatusCode::UNPROCESSABLE_ENTITY,"Folder name must be between 1 and 100 characters");
    }
    let name=body.name.trim();
    if name.is_empty() { return error(StatusCode::UNPROCESSABLE_ENTITY,"Enter a folder name"); }
    let conn=match open_writer(&state.config) { Ok(c)=>c, Err(e)=>return error(StatusCode::INTERNAL_SERVER_ERROR,e) };
    let hex=labui_lab::uuid_hex();
    let id=format!("{}-{}-4{}-a{}-{}",&hex[..8],&hex[8..12],&hex[13..16],&hex[17..20],&hex[20..]);
    match conn.execute("INSERT INTO library_folder(id,name) VALUES(?,?)",[&id,name]) {
        Ok(_)=>(StatusCode::CREATED,Json(json!({"id":id,"name":name}))).into_response(),
        Err(rusqlite::Error::SqliteFailure(e,_)) if e.code==rusqlite::ErrorCode::ConstraintViolation =>
            error(StatusCode::CONFLICT,"A folder with this name already exists"),
        Err(e)=>error(StatusCode::INTERNAL_SERVER_ERROR,e),
    }
}
async fn delete_folder(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    if let Some(r)=writable(&state.config) { return r; }
    result((|| {
        let mut conn=open_writer(&state.config)?;
        let tx=conn.transaction()?;
        tx.execute("DELETE FROM library_membership WHERE folder_id=?",[&id])?;
        tx.execute("DELETE FROM library_folder WHERE id=?",[&id])?;
        tx.commit()?;
        Ok(json!({"ok":true}))
    })())
}
#[derive(Deserialize)]
struct MembershipIn { paper_ids: Vec<String>, folder_id: Option<String> }
async fn assign_folder(State(state): State<Arc<AppState>>, Json(body): Json<MembershipIn>) -> Response {
    if let Some(r)=writable(&state.config) { return r; }
    if body.paper_ids.len()>1000 { return error(StatusCode::UNPROCESSABLE_ENTITY,"At most 1000 papers may be moved at once"); }
    let rows=match papers(&state.config) { Ok(v)=>v, Err(e)=>return error(StatusCode::INTERNAL_SERVER_ERROR,e) };
    let valid: HashSet<&str>=rows.iter().filter_map(|p|p["paper_id"].as_str()).collect();
    if body.paper_ids.iter().any(|p|!valid.contains(p.as_str())) { return error(StatusCode::NOT_FOUND,"Paper not found"); }
    let mut conn=match open_writer(&state.config) { Ok(c)=>c, Err(e)=>return error(StatusCode::INTERNAL_SERVER_ERROR,e) };
    let folder=body.folder_id.as_deref().filter(|s|!s.is_empty());
    if let Some(id)=folder {
        if conn.query_row("SELECT 1 FROM library_folder WHERE id=?",[id],|_|Ok(())).is_err() {
            return error(StatusCode::NOT_FOUND,"Folder not found");
        }
    }
    result((|| {
        let tx=conn.transaction()?;
        for id in body.paper_ids {
            if let Some(folder)=folder {
                tx.execute("INSERT INTO library_membership(paper_id,folder_id) VALUES(?,?) ON CONFLICT(paper_id) DO UPDATE SET folder_id=excluded.folder_id",[id.as_str(),folder])?;
            } else { tx.execute("DELETE FROM library_membership WHERE paper_id=?",[id])?; }
        }
        tx.commit()?;
        Ok(json!({"ok":true}))
    })())
}
