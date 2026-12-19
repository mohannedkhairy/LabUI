//! Lab operations — Rust port of `submission_strategy/jfr` (equipment inventory
//! and the manuscript/submission tracker).
//!
//! The registry is the existing `jfr/db.sqlite`; schema, ids, validation
//! messages, and list/detail payloads follow the Python app so the same data
//! directory opens unchanged. Attachments live under
//! `<jfr>/attachments/equipment/<equipment-id>/`.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::{json, Map, Value};

use labui_core::Config;

pub mod equipment;
pub mod journal_edit;
pub mod paper_links;
mod manuscript_details;
pub mod tracker;
pub mod planner;
pub mod notes;
pub mod review;

#[cfg(test)]
mod tests;

// ── Errors ──────────────────────────────────────────────────────────────────

#[derive(Debug)]
pub struct LabError {
    pub msg: String,
    pub not_found: bool,
    pub conflict: bool,
}

impl LabError {
    pub fn bad(msg: impl Into<String>) -> Self {
        Self { msg: msg.into(), not_found: false, conflict: false }
    }
    pub fn conflict(msg: impl Into<String>) -> Self {
        Self { msg: msg.into(), not_found: false, conflict: true }
    }
    pub fn missing(msg: impl Into<String>) -> Self {
        Self { msg: msg.into(), not_found: true, conflict: false }
    }
}

impl std::fmt::Display for LabError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.msg)
    }
}
impl std::error::Error for LabError {}

impl From<rusqlite::Error> for LabError {
    fn from(e: rusqlite::Error) -> Self {
        LabError::bad(e.to_string())
    }
}
impl From<std::io::Error> for LabError {
    fn from(e: std::io::Error) -> Self {
        LabError::bad(e.to_string())
    }
}
impl From<serde_json::Error> for LabError {
    fn from(e: serde_json::Error) -> Self {
        LabError::bad(e.to_string())
    }
}

pub type LResult<T> = Result<T, LabError>;

// ── Paths / connection ──────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct Paths {
    pub db: PathBuf,
    pub attachments: PathBuf,
    pub read_only: bool,
}

impl Paths {
    pub fn from_config(cfg: &Config) -> Self {
        Self {
            db: cfg.jfr_db_path(),
            attachments: cfg.jfr_attachments_dir(),
            read_only: !cfg.allow_writes,
        }
    }

    pub fn equipment_root(&self) -> PathBuf {
        self.attachments.join("equipment")
    }
}

/// Open the tracker DB. Read paths tolerate a missing DB (fresh install) and
/// report empty data instead of failing.
pub fn open(paths: &Paths) -> LResult<Connection> {
    if paths.read_only && !paths.db.exists() {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(DDL)?;
        return Ok(conn);
    }
    if paths.read_only {
        let conn = Connection::open_with_flags(&paths.db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        return Ok(conn);
    }
    if let Some(parent) = paths.db.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let conn = Connection::open(&paths.db)?;
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")?;
    conn.execute_batch(DDL)?;
    migrate(&conn)?;
    Ok(conn)
}

/// Additive schema migrations for databases created by earlier versions.
fn migrate(conn: &Connection) -> LResult<()> {
    let manuscript = conn.prepare("PRAGMA table_info(manuscript)")?
        .query_map([], |r| r.get(1))?.collect::<Result<Vec<String>, _>>()?;
    for (column, default) in [
        ("authors_json", "[]"), ("corresponding_author", ""),
        ("target_journal", ""), ("file_links_json", "[]"),
    ] {
        if !manuscript.iter().any(|name| name == column) {
            conn.execute_batch(&format!("ALTER TABLE manuscript ADD COLUMN {column} TEXT NOT NULL DEFAULT '{default}'"))?;
        }
    }
    let columns: Vec<String> = conn
        .prepare("PRAGMA table_info(submission)")?
        .query_map([], |r| r.get(1))?
        .collect::<Result<_, _>>()?;
    if !columns.iter().any(|c| c == "manuscript_number") {
        conn.execute_batch("ALTER TABLE submission ADD COLUMN manuscript_number TEXT NOT NULL DEFAULT ''")?;
    }
    if !columns.iter().any(|c| c == "revision_suffix") {
        conn.execute_batch("ALTER TABLE submission ADD COLUMN revision_suffix TEXT NOT NULL DEFAULT ''")?;
    }
    let events = conn.prepare("PRAGMA table_info(submission_transition)")?
        .query_map([], |r| r.get(1))?.collect::<Result<Vec<String>, _>>()?;
    if !events.iter().any(|c| c == "occurred_on") {
        conn.execute_batch("ALTER TABLE submission_transition ADD COLUMN occurred_on TEXT;
            UPDATE submission_transition SET occurred_on=(SELECT date(publication_date) FROM submission
                WHERE id=submission_id) WHERE to_state='published'")?;
    }
    if !events.iter().any(|c| c == "date_estimated") {
        conn.execute_batch("ALTER TABLE submission_transition ADD COLUMN date_estimated INTEGER NOT NULL DEFAULT 0")?;
    }
    if !events.iter().any(|c| c == "rejection_reason") {
        conn.execute_batch("ALTER TABLE submission_transition ADD COLUMN rejection_reason TEXT")?;
    }
    Ok(())
}

/// Minimal schema for a fresh data dir. Existing Python databases already
/// carry these tables; `CREATE ... IF NOT EXISTS` is a no-op there.
const DDL: &str = r#"
CREATE TABLE IF NOT EXISTS equipment (
 id TEXT PRIMARY KEY, name TEXT NOT NULL, description TEXT NOT NULL DEFAULT '',
 category TEXT NOT NULL DEFAULT '', manufacturer TEXT NOT NULL DEFAULT '', model TEXT NOT NULL DEFAULT '',
 serial_number TEXT NOT NULL DEFAULT '', asset_tag TEXT COLLATE NOCASE UNIQUE,
 location TEXT NOT NULL DEFAULT '', owner TEXT NOT NULL DEFAULT '',
 status TEXT NOT NULL DEFAULT 'operational' CHECK(status IN ('operational','in_use','maintenance','out_of_service','retired')),
 purchased_on TEXT, commissioned_on TEXT, warranty_until TEXT, calibration_due_on TEXT, next_maintenance_on TEXT,
 vendor_name TEXT NOT NULL DEFAULT '', vendor_contact TEXT NOT NULL DEFAULT '', vendor_email TEXT NOT NULL DEFAULT '',
 vendor_phone TEXT NOT NULL DEFAULT '', vendor_url TEXT NOT NULL DEFAULT '', notes TEXT NOT NULL DEFAULT '',
 created_at TEXT NOT NULL, updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS equipment_status ON equipment(status);
CREATE TABLE IF NOT EXISTS equipment_file (
 id TEXT PRIMARY KEY, equipment_id TEXT NOT NULL REFERENCES equipment(id),
 kind TEXT NOT NULL CHECK(kind IN ('photo','document')), original_name TEXT NOT NULL,
 stored_name TEXT NOT NULL UNIQUE, mime_type TEXT NOT NULL, byte_size INTEGER NOT NULL,
 caption TEXT NOT NULL DEFAULT '', maintenance_id TEXT REFERENCES equipment_maintenance(id),
 interaction_id TEXT REFERENCES equipment_interaction(id), created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS equipment_file_parent ON equipment_file(equipment_id,created_at);
CREATE TABLE IF NOT EXISTS equipment_interaction (
 id TEXT PRIMARY KEY, equipment_id TEXT NOT NULL REFERENCES equipment(id),
 occurred_on TEXT NOT NULL, subject TEXT NOT NULL,
 channel TEXT NOT NULL CHECK(channel IN ('email','phone','meeting','visit','portal','other')),
 contact TEXT NOT NULL DEFAULT '', notes TEXT NOT NULL DEFAULT '', reference TEXT NOT NULL DEFAULT '',
 follow_up_on TEXT, status TEXT NOT NULL DEFAULT 'open' CHECK(status IN ('open','closed')),
 created_at TEXT NOT NULL, updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS equipment_interaction_due ON equipment_interaction(equipment_id,status,follow_up_on);
CREATE TABLE IF NOT EXISTS equipment_maintenance (
 id TEXT PRIMARY KEY, equipment_id TEXT NOT NULL REFERENCES equipment(id),
 title TEXT NOT NULL, kind TEXT NOT NULL CHECK(kind IN ('service','repair','calibration','inspection')),
 scheduled_for TEXT NOT NULL, completed_on TEXT,
 status TEXT NOT NULL DEFAULT 'planned' CHECK(status IN ('planned','in_progress','completed','cancelled')),
 performed_by TEXT NOT NULL DEFAULT '', notes TEXT NOT NULL DEFAULT '', next_due_on TEXT,
 created_at TEXT NOT NULL, updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS equipment_maintenance_due ON equipment_maintenance(equipment_id,status,scheduled_for);
CREATE TABLE IF NOT EXISTS equipment_milestone (
 id TEXT PRIMARY KEY, equipment_id TEXT NOT NULL REFERENCES equipment(id),
 title TEXT NOT NULL, occurs_on TEXT NOT NULL, notes TEXT NOT NULL DEFAULT '',
 created_at TEXT NOT NULL, updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS journal (
 id TEXT PRIMARY KEY, name TEXT NOT NULL, publisher TEXT NOT NULL, publisher_family TEXT NOT NULL,
 issn_print TEXT, issn_electronic TEXT,
 is_fully_oa INTEGER NOT NULL DEFAULT 0, is_hybrid_oa INTEGER NOT NULL DEFAULT 0,
 impact_factor REAL, society_affiliation TEXT, submission_url TEXT, abstract_format TEXT,
 scope_statement TEXT, last_corpus_refresh TEXT, metadata_json TEXT NOT NULL DEFAULT '{}'
);
CREATE TABLE IF NOT EXISTS corpus_article (
 id INTEGER PRIMARY KEY AUTOINCREMENT, journal_id TEXT NOT NULL REFERENCES journal(id),
 doi TEXT UNIQUE, title TEXT, abstract TEXT,
 keywords_json TEXT NOT NULL DEFAULT '[]', topics_json TEXT NOT NULL DEFAULT '[]',
 published_date TEXT, vector_id TEXT, embedding_model TEXT, ingested_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_corpus_journal ON corpus_article(journal_id);
-- Mirror complete rows, including original article IDs and vector references.
CREATE TABLE IF NOT EXISTS journal_trash AS SELECT * FROM journal WHERE 0;
CREATE UNIQUE INDEX IF NOT EXISTS idx_trash_journal ON journal_trash(id);
CREATE TABLE IF NOT EXISTS corpus_article_trash AS SELECT * FROM corpus_article WHERE 0;
CREATE INDEX IF NOT EXISTS idx_trash_corpus ON corpus_article_trash(journal_id);
CREATE TABLE IF NOT EXISTS manuscript (
 id TEXT PRIMARY KEY, title TEXT NOT NULL, abstract TEXT NOT NULL,
 abstract_format TEXT, principal_claim TEXT NOT NULL,
 techniques_json TEXT NOT NULL DEFAULT '[]', figures_json TEXT NOT NULL DEFAULT '[]',
 bibtex_key TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS paper_links (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    manuscript_id   TEXT NOT NULL REFERENCES manuscript(id) ON DELETE CASCADE,
    rag_paper_id    TEXT NOT NULL,
    link_type       TEXT NOT NULL DEFAULT 'related'
                    CHECK (link_type IN ('cites', 'contrasts', 'supports',
                                         'background', 'extends', 'related')),
    note            TEXT NOT NULL DEFAULT '',
    created_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    UNIQUE (manuscript_id, rag_paper_id, link_type)
);
CREATE INDEX IF NOT EXISTS idx_paper_links_manuscript ON paper_links(manuscript_id);
CREATE INDEX IF NOT EXISTS idx_paper_links_rag_paper  ON paper_links(rag_paper_id);

CREATE TABLE IF NOT EXISTS submission (
 id TEXT PRIMARY KEY, manuscript_id TEXT NOT NULL REFERENCES manuscript(id),
 journal_id TEXT NOT NULL REFERENCES journal(id), current_state TEXT NOT NULL,
 submitted_at TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
 publication_date TEXT, publication_doi TEXT, publication_url TEXT,
 publication_pdf TEXT, publication_pdf_name TEXT
);
CREATE INDEX IF NOT EXISTS idx_sub_manuscript ON submission(manuscript_id);
CREATE INDEX IF NOT EXISTS idx_sub_journal ON submission(journal_id);
CREATE INDEX IF NOT EXISTS idx_sub_state ON submission(current_state);
CREATE TABLE IF NOT EXISTS reviewer_comment (
    id INTEGER PRIMARY KEY AUTOINCREMENT, submission_id TEXT NOT NULL REFERENCES submission(id),
    round INTEGER NOT NULL DEFAULT 1, reviewer_number INTEGER NOT NULL,
    comment_text TEXT NOT NULL, response_text TEXT, received_at TEXT NOT NULL,
    is_addressed INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS submission_transition (
 id INTEGER PRIMARY KEY AUTOINCREMENT, submission_id TEXT NOT NULL REFERENCES submission(id),
 from_state TEXT, to_state TEXT NOT NULL, transitioned_at TEXT NOT NULL,
 notes TEXT, occurred_on TEXT
);
CREATE INDEX IF NOT EXISTS idx_trans_sub ON submission_transition(submission_id);
CREATE TABLE IF NOT EXISTS submission_correction (
 id INTEGER PRIMARY KEY AUTOINCREMENT, submission_id TEXT NOT NULL REFERENCES submission(id),
 transition_id INTEGER NOT NULL REFERENCES submission_transition(id),
 previous_to_state TEXT NOT NULL, corrected_to_state TEXT NOT NULL,
 audit_note TEXT NOT NULL, corrected_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_sub_correction ON submission_correction(submission_id);
CREATE TABLE IF NOT EXISTS experiment (
 id TEXT PRIMARY KEY, manuscript_id TEXT REFERENCES manuscript(id) ON DELETE SET NULL,
 name TEXT NOT NULL, ran_on TEXT, scheduled_for TEXT, status TEXT NOT NULL DEFAULT 'planned',
 objective TEXT, methodology TEXT, conditions_json TEXT NOT NULL DEFAULT '{}', equipment TEXT,
 observations TEXT, results_md TEXT, notes_md TEXT, tags_json TEXT NOT NULL DEFAULT '[]',
 linked_papers_json TEXT NOT NULL DEFAULT '[]',
 created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now')),
 updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now'))
);
CREATE INDEX IF NOT EXISTS idx_experiment_manuscript ON experiment(manuscript_id);
CREATE INDEX IF NOT EXISTS idx_experiment_status ON experiment(status);
CREATE INDEX IF NOT EXISTS idx_experiment_ran_on ON experiment(ran_on);
CREATE INDEX IF NOT EXISTS idx_experiment_scheduled_for ON experiment(scheduled_for);
CREATE TABLE IF NOT EXISTS task (
 id TEXT PRIMARY KEY, title TEXT NOT NULL, description_md TEXT,
 status TEXT NOT NULL DEFAULT 'todo', priority TEXT NOT NULL DEFAULT 'normal', due_date TEXT,
 manuscript_id TEXT REFERENCES manuscript(id) ON DELETE SET NULL,
 experiment_id TEXT REFERENCES experiment(id) ON DELETE SET NULL,
 mentions_json TEXT NOT NULL DEFAULT '[]', tags_json TEXT NOT NULL DEFAULT '[]', position INTEGER NOT NULL DEFAULT 0,
 created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now')),
 updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now')), completed_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_task_status ON task(status);
CREATE INDEX IF NOT EXISTS idx_task_due_date ON task(due_date);
CREATE INDEX IF NOT EXISTS idx_task_manuscript ON task(manuscript_id);
CREATE INDEX IF NOT EXISTS idx_task_experiment ON task(experiment_id);
"#;

// ── Time helpers (UTC ISO-8601, no chrono dependency) ───────────────────────

fn unix_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Days since 1970-01-01 → `(year, month, day)` (Howard Hinnant's algorithm).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn today_iso() -> String {
    let days = unix_secs().div_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn days_from_today(days: i64) -> String {
    let base = unix_secs().div_euclid(86_400);
    let (y, m, d) = civil_from_days(base + days);
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn now_iso() -> String {
    let secs = unix_secs();
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}+00:00",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Full dates, month-only dates or empty/None. Mirrors `jfr.tracker._event_date`.
pub fn event_date(value: Option<&Value>) -> LResult<Option<String>> {
    let text = match value {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Null) | None => return Ok(None),
        Some(other) => other.to_string(),
    };
    if text.is_empty() {
        return Ok(None);
    }
    if text.len() == 7 && is_iso_day(&format!("{text}-01")) {
        return Ok(Some(text));
    }
    if !is_iso_day(&text) {
        return Err(LabError::bad(
            "Enter a valid event date in YYYY-MM-DD or YYYY-MM format.",
        ));
    }
    Ok(Some(text))
}

pub fn is_iso_day(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-'
        || !b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit()) {
        return false;
    }
    if s.matches('-').count() != 2 {
        return false;
    }
    let (Ok(y), Ok(m), Ok(d)) = (
        s[0..4].parse::<i32>(),
        s[5..7].parse::<u32>(),
        s[8..10].parse::<u32>(),
    ) else {
        return false;
    };
    if !(1..=9999).contains(&y) || !(1..=12).contains(&m) || d < 1 {
        return false;
    }
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let max = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if leap { 29 } else { 28 }
        }
        _ => return false,
    };
    d <= max
}

// ── JSON helpers ────────────────────────────────────────────────────────────

pub fn row_to_json(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let mut map = Map::new();
    for i in 0..row.as_ref().column_count() {
        let name = row.as_ref().column_name(i)?.to_string();
        let value = match row.get_ref(i)? {
            rusqlite::types::ValueRef::Null => Value::Null,
            rusqlite::types::ValueRef::Integer(v) => json!(v),
            rusqlite::types::ValueRef::Real(v) => json!(v),
            rusqlite::types::ValueRef::Text(t) => json!(String::from_utf8_lossy(t)),
            rusqlite::types::ValueRef::Blob(b) => json!(String::from_utf8_lossy(b)),
        };
        map.insert(name, value);
    }
    Ok(Value::Object(map))
}

/// Python json.dumps default separators and ensure_ascii, for persistent JSON
/// columns shared with the legacy engine.
pub fn py_json(v:&Value)->String{
    match v{
        Value::Array(a)=>format!("[{}]",a.iter().map(py_json).collect::<Vec<_>>().join(", ")),
        Value::Object(o)=>format!("{{{}}}",o.iter().map(|(k,v)|format!("{}: {}",py_json(&json!(k)),py_json(v))).collect::<Vec<_>>().join(", ")),
        Value::String(s)=>serde_json::to_string(s).unwrap().chars().map(|c|if c.is_ascii(){c.to_string()}else{
            let mut b=[0u16;2];c.encode_utf16(&mut b).iter().map(|n|format!("\\u{n:04x}")).collect()
        }).collect(),
        _=>v.to_string(),
    }
}

pub(crate) fn valid_web_url(value: &str) -> bool {
    let Some(rest) = value.strip_prefix("https://").or_else(|| value.strip_prefix("http://")) else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    !authority.is_empty() && !authority.contains('@') && !authority.ends_with(':')
        && !value.contains('\\') && !value.contains(char::is_whitespace)
        && url::Url::parse(value).is_ok_and(|url| url.has_host() && url.port() != Some(0))
}

pub fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

pub fn opt_s(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_string)
}

/// Python `text()`: strip, optional required check, length cap.
pub fn text(value: Option<&Value>, label: &str, required: bool, maximum: usize) -> LResult<String> {
    let raw = match value {
        Some(Value::String(x)) => x.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    };
    let trimmed = raw.trim().to_string();
    if required && trimmed.is_empty() {
        return Err(LabError::bad(format!("{label} is required.")));
    }
    if trimmed.chars().count() > maximum {
        return Err(LabError::bad(format!(
            "{label} must be at most {maximum} characters."
        )));
    }
    Ok(trimmed)
}

/// Python `day()`: optional strict `YYYY-MM-DD`.
pub fn day(value: Option<&Value>, label: &str, required: bool) -> LResult<Option<String>> {
    let raw = text(value, label, required, 300)?;
    if raw.is_empty() {
        return Ok(None);
    }
    if !is_iso_day(&raw) {
        return Err(LabError::bad(format!(
            "{label} must be a valid date (YYYY-MM-DD)."
        )));
    }
    Ok(Some(raw))
}

pub fn choice<'a>(value: &str, allowed: &'a [&'a str], label: &str) -> LResult<&'a str> {
    allowed
        .iter()
        .find(|a| **a == value)
        .copied()
        .ok_or_else(|| LabError::bad(format!("Choose a valid {label}.")))
}

/// Python `uuid.uuid4().hex` (32 lowercase hex chars), used for equipment and
/// equipment record ids.
pub fn uuid_hex() -> String {
    use rand::Rng;
    let mut rng = rand::rng();
    (0..32)
        .map(|_| format!("{:x}", rng.random_range(0..16)))
        .collect()
}

pub fn gen_id(prefix: &str) -> String {
    use rand::Rng;
    let mut rng = rand::rng();
    let hex: String = (0..8)
        .map(|_| format!("{:x}", rng.random_range(0..16)))
        .collect();
    format!("{prefix}_{hex}")
}

pub fn require_row(conn: &Connection, table: &str, column: &str, id: &str, missing: &str) -> LResult<Value> {
    let mut stmt = conn.prepare(&format!("SELECT * FROM {table} WHERE {column}=?"))?;
    let row = stmt.query_row([id], row_to_json).optional()?;
    row.ok_or_else(|| LabError::missing(missing))
}

pub fn exists(conn: &Connection, sql: &str, params: &[&dyn rusqlite::ToSql]) -> rusqlite::Result<bool> {
    let mut stmt = conn.prepare(sql)?;
    let found = stmt
        .query_row(params, |r| r.get::<_, i64>(0))
        .optional()?
        .unwrap_or(0);
    Ok(found != 0)
}

/// Guard against path traversal when serving attachments.
pub fn safe_join(base: &Path, name: &str) -> Option<PathBuf> {
    if name.contains('/') || name.contains('\\') || name == ".." {
        return None;
    }
    let p = base.join(name);
    p.is_file().then_some(p)
}
