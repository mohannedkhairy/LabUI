//! Schema-identical index writes (port of ingest/build_index.py).

use anyhow::Result;
use labui_core::Config;
use md5::{Digest, Md5};
use rusqlite::Connection;
use serde_json::Value;

pub const DDL: &str = "
CREATE TABLE IF NOT EXISTS papers (
    paper_id  TEXT PRIMARY KEY,
    title     TEXT,
    authors   TEXT,
    year      INTEGER,
    source_pdf TEXT,
    doi       TEXT,
    journal   TEXT,
    volume    TEXT,
    issue     TEXT,
    pages     TEXT,
    publisher TEXT,
    url       TEXT,
    abstract  TEXT,
    title_original TEXT
);
CREATE TABLE IF NOT EXISTS chunks (
    chunk_id     TEXT PRIMARY KEY,
    paper_id     TEXT REFERENCES papers(paper_id),
    section_name TEXT,
    page_start   INTEGER,
    page_end     INTEGER,
    position     INTEGER,
    text         TEXT
);
CREATE VIRTUAL TABLE IF NOT EXISTS chunks_fts USING fts5(
    chunk_id UNINDEXED,
    text,
    content='chunks',
    content_rowid='rowid'
);
";

pub fn init_db(conn: &Connection, cfg: &Config) -> Result<()> {
    conn.execute_batch("PRAGMA journal_mode=WAL;")?;
    conn.execute_batch(DDL)?;
    conn.execute_batch(&format!(
        "CREATE VIRTUAL TABLE IF NOT EXISTS chunks_vec USING vec0(chunk_id TEXT PRIMARY KEY, embedding FLOAT[{}]);",
        cfg.embed_dim
    ))?;
    ensure_identity(conn, cfg)?;
    let have: Vec<String> = conn
        .prepare("PRAGMA table_info(papers)")?
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    for col in ["doi", "journal", "volume", "issue", "pages", "publisher", "url", "abstract", "title_original"] {
        if !have.iter().any(|c| c == col) {
            conn.execute_batch(&format!("ALTER TABLE papers ADD COLUMN {col} TEXT;"))?;
        }
    }
    Ok(())
}

/// Call in the swap transaction so a legacy index acquires its embedding
/// identity only when every replacement vector is ready.
pub fn ensure_identity(conn: &Connection, cfg: &Config) -> Result<()> {
    use rusqlite::OptionalExtension;
    // embedding identity profile (retrieval/index_identity.py)
    let profile = serde_json::json!({
        "provider": "lmstudio",
        "model": cfg.embed_model,
        "dimensions": cfg.embed_dim,
        "revision": "",
        "normalization": "l2",
        "document_format": "title-section-v1",
        "query_instruction": cfg.embed_instruction,
    });
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS embedding_identity(id INTEGER PRIMARY KEY CHECK(id=1), profile_json TEXT NOT NULL);",
    )?;
    let existing: Option<String> = conn
        .query_row("SELECT profile_json FROM embedding_identity WHERE id=1", [], |r| r.get(0))
        .optional()?;
    match existing {
        None => {
            conn.execute(
                "INSERT OR REPLACE INTO embedding_identity VALUES(1,?)",
                [serde_json::to_string(&profile)?],
            )?;
        }
        Some(saved) => {
            let saved_v: Value = serde_json::from_str(&saved)?;
            anyhow::ensure!(
                saved_v == profile,
                "Embedding model/prompt identity does not match this index. Use the matching index or rebuild it."
            );
        }
    }
    Ok(())
}

pub fn content_hash(sections: &[crate::chunk::Section]) -> String {
    let text: String = sections.iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(" ");
    let norm: String = text
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    format!("{:x}", Md5::digest(norm.as_bytes()))
}

pub fn upsert_paper(conn: &Connection, parsed: &Value) -> Result<()> {
    let mut parsed=parsed.clone();
    if let Some(metadata)=metadata_override(conn,parsed["paper_id"].as_str().unwrap_or(""))? {
        apply_metadata_override(&mut parsed,&metadata);
    }
    let authors = match &parsed["authors"] {
        Value::Array(a) => a
            .iter()
            .map(|v| v.as_str().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("; "),
        Value::String(s) => s.clone(),
        _ => String::new(),
    };
    conn.execute(
        "INSERT INTO papers (paper_id, title, authors, year, source_pdf, doi, journal, volume, issue, pages, publisher, url, abstract) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT(paper_id) DO UPDATE SET \
         title=CASE WHEN papers.title_original IS NOT NULL AND papers.title_original<>'' THEN papers.title ELSE excluded.title END, \
         authors=CASE WHEN excluded.authors<>'' THEN excluded.authors ELSE papers.authors END, \
         year=COALESCE(papers.year,excluded.year), source_pdf=excluded.source_pdf, \
         doi=COALESCE(NULLIF(excluded.doi,''),papers.doi), journal=COALESCE(NULLIF(excluded.journal,''),papers.journal), \
         volume=COALESCE(NULLIF(excluded.volume,''),papers.volume), issue=COALESCE(NULLIF(excluded.issue,''),papers.issue), \
         pages=COALESCE(NULLIF(excluded.pages,''),papers.pages), publisher=COALESCE(NULLIF(excluded.publisher,''),papers.publisher), \
         url=COALESCE(NULLIF(excluded.url,''),papers.url), abstract=COALESCE(NULLIF(excluded.abstract,''),papers.abstract)",
        rusqlite::params![
            parsed["paper_id"].as_str().unwrap_or(""),
            parsed["title"].as_str().unwrap_or(""),
            authors,
            parsed["year"].as_i64(),
            parsed["source_pdf"].as_str().unwrap_or(""),
            parsed["doi"].as_str().unwrap_or(""),
            parsed["journal"].as_str().unwrap_or(""),
            parsed["volume"].as_str().unwrap_or(""),
            parsed["issue"].as_str().unwrap_or(""),
            parsed["pages"].as_str().unwrap_or(""),
            parsed["publisher"].as_str().unwrap_or(""),
            parsed["url"].as_str().unwrap_or(""),
            parsed["abstract"].as_str().unwrap_or(""),
        ],
    )?;
    Ok(())
}

pub fn metadata_override(conn:&Connection,id:&str)->Result<Option<Value>> {
    use rusqlite::OptionalExtension;
    let exists:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='paper_metadata_overrides')",[],|r|r.get(0))?;
    if !exists {return Ok(None);}
    let value:Option<String>=conn.query_row("SELECT metadata_json FROM paper_metadata_overrides WHERE paper_id=?",[id],|r|r.get(0)).optional()?;
    value.map(|v|serde_json::from_str(&v).map_err(Into::into)).transpose()
}
pub fn apply_metadata_override(parsed:&mut Value,metadata:&Value) {
    for key in ["title","authors","year","doi","journal","volume","issue","pages","publisher","url","abstract"] {
        if let Some(value)=metadata.get(key) {parsed[key]=value.clone();}
    }
}

pub fn insert_chunk(conn: &Connection, c: &Value) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO chunks (chunk_id, paper_id, section_name, page_start, page_end, position, text) VALUES (?,?,?,?,?,?,?)",
        rusqlite::params![
            c["chunk_id"].as_str().unwrap_or(""),
            c["paper_id"].as_str().unwrap_or(""),
            c["section_name"].as_str().unwrap_or(""),
            c["page_start"].as_i64(),
            c["page_end"].as_i64(),
            c["position"].as_i64(),
            c["text"].as_str().unwrap_or(""),
        ],
    )?;
    Ok(())
}

pub fn insert_vec(conn: &Connection, chunk_id: &str, vec: &[f32]) -> Result<()> {
    let bytes: Vec<u8> = vec.iter().flat_map(|f| f.to_le_bytes()).collect();
    conn.execute(
        "INSERT OR IGNORE INTO chunks_vec (chunk_id, embedding) VALUES (?, ?)",
        rusqlite::params![chunk_id, bytes],
    )?;
    Ok(())
}

pub fn rebuild_fts(conn: &Connection) -> Result<()> {
    conn.execute_batch("INSERT INTO chunks_fts(chunks_fts) VALUES('rebuild');")?;
    Ok(())
}

pub fn paper_exists(conn: &Connection, paper_id: &str) -> Result<bool> {
    Ok(conn
        .query_row("SELECT 1 FROM papers WHERE paper_id=?", [paper_id], |_| Ok(()))
        .is_ok())
}

pub fn chunk_exists(conn: &Connection, chunk_id: &str) -> Result<bool> {
    Ok(conn
        .query_row("SELECT 1 FROM chunks WHERE chunk_id=?", [chunk_id], |_| Ok(()))
        .is_ok())
}
