//! Writing projects — Rust port of `Local_Rag/rag/writing.py`.
//!
//! Files live on disk (`<manuscripts>/<project-slug>/<file-slug>.md`) with a
//! small registry DB (`manuscripts.db`) next to rag.db. Citations resolve
//! against indexed papers and the citation catalog in rag.db; exports rebuild
//! the combined manuscript and BibTeX exactly like the Python app.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use fancy_regex::Regex;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::{json, Map, Value};

use labui_core::Config;

pub mod audit;
pub mod skills;
pub mod style;
mod recovery;
mod catalog;
pub use catalog::{autocomplete, sync_catalog};

// ── Constants (verbatim from writing.py) ────────────────────────────────────

pub const MAX_FILE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_ASSET_BYTES: usize = 15 * 1024 * 1024;
pub const PAGE_STYLES: [&str; 6] = ["manuscript", "blank", "lined", "grid", "dot", "tinted"];
pub const ASSET_MIME_EXT: [(&str, &str); 5] = [
    ("image/png", ".png"),
    ("image/jpeg", ".jpg"),
    ("image/webp", ".webp"),
    ("image/gif", ".gif"),
    ("image/svg+xml", ".svg"),
];

pub fn default_layout() -> Value {
    json!({
        "page_size": "letter",
        "margin_top": 22,
        "margin_right": 22,
        "margin_bottom": 22,
        "margin_left": 22,
        "font_size": 14,
        "line_height": 1.72,
        "measure": 86,
        "font_family": "serif",
        "page_style": "manuscript",
        "page_color": "#fffdf8"
    })
}

const DDL: &str = r#"
CREATE TABLE IF NOT EXISTS writing_commit (slot INTEGER PRIMARY KEY CHECK(slot=1),id TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS writing_projects (
    id                  TEXT PRIMARY KEY,
    slug                TEXT UNIQUE NOT NULL,
    title               TEXT NOT NULL,
    jfr_manuscript_id   TEXT,
    principal_claim     TEXT NOT NULL DEFAULT '',
    techniques          TEXT NOT NULL DEFAULT '',
    settings_json       TEXT NOT NULL DEFAULT '{}',
    created_at          REAL NOT NULL,
    updated_at          REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS writing_files (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id  TEXT NOT NULL REFERENCES writing_projects(id) ON DELETE CASCADE,
    slug        TEXT NOT NULL,
    title       TEXT NOT NULL,
    sort_order  INTEGER NOT NULL DEFAULT 0,
    created_at  REAL NOT NULL,
    updated_at  REAL NOT NULL,
    page_style  TEXT NOT NULL DEFAULT 'manuscript',
    layout_json TEXT NOT NULL DEFAULT '{}',
    UNIQUE(project_id, slug)
);
CREATE INDEX IF NOT EXISTS idx_writing_files_project ON writing_files(project_id, sort_order);
CREATE TABLE IF NOT EXISTS writing_assets (
    id            TEXT PRIMARY KEY,
    project_id    TEXT NOT NULL REFERENCES writing_projects(id) ON DELETE CASCADE,
    stored_name   TEXT NOT NULL,
    original_name TEXT NOT NULL,
    mime_type     TEXT NOT NULL,
    byte_size     INTEGER NOT NULL,
    created_at    REAL NOT NULL,
    UNIQUE(project_id, stored_name)
);
CREATE INDEX IF NOT EXISTS idx_writing_assets_project ON writing_assets(project_id, created_at);
"#;

const CITATION_DDL: &str = r#"
CREATE TABLE IF NOT EXISTS citation_catalog (
    citation_key TEXT PRIMARY KEY,
    paper_id TEXT UNIQUE,
    title TEXT NOT NULL DEFAULT '',
    authors TEXT NOT NULL DEFAULT '',
    year INTEGER,
    doi TEXT NOT NULL DEFAULT '',
    journal TEXT NOT NULL DEFAULT '',
    volume TEXT NOT NULL DEFAULT '',
    issue TEXT NOT NULL DEFAULT '',
    pages TEXT NOT NULL DEFAULT '',
    publisher TEXT NOT NULL DEFAULT '',
    url TEXT NOT NULL DEFAULT '',
    abstract TEXT NOT NULL DEFAULT '',
    source TEXT NOT NULL DEFAULT 'rag',
    external_id TEXT NOT NULL DEFAULT '',
    aliases_json TEXT NOT NULL DEFAULT '[]',
    confidence REAL NOT NULL DEFAULT 1.0,
    created_at REAL NOT NULL,
    updated_at REAL NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_citation_catalog_title ON citation_catalog(title);
CREATE INDEX IF NOT EXISTS idx_citation_catalog_doi ON citation_catalog(doi);
"#;

// ── Errors ──────────────────────────────────────────────────────────────────

#[derive(Debug)]
pub struct WError {
    pub msg: String,
    pub not_found: bool,
    pub conflict: bool,
}

impl WError {
    pub fn bad(msg: impl Into<String>) -> Self {
        Self { msg: msg.into(), not_found: false, conflict: false }
    }
    pub fn missing(msg: impl Into<String>) -> Self {
        Self { msg: msg.into(), not_found: true, conflict: false }
    }
}

impl std::fmt::Display for WError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.msg)
    }
}
impl std::error::Error for WError {}

impl From<rusqlite::Error> for WError {
    fn from(e: rusqlite::Error) -> Self {
        WError::bad(e.to_string())
    }
}
impl From<std::io::Error> for WError {
    fn from(e: std::io::Error) -> Self {
        WError::bad(e.to_string())
    }
}
impl From<serde_json::Error> for WError {
    fn from(e: serde_json::Error) -> Self {
        WError::bad(e.to_string())
    }
}
impl From<fancy_regex::Error> for WError {
    fn from(e: fancy_regex::Error) -> Self {
        WError::bad(e.to_string())
    }
}

pub type WResult<T> = Result<T, WError>;

// ── Paths / DB ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct Paths {
    pub rag_db: PathBuf,
    pub manuscripts_db: PathBuf,
    pub manuscripts_root: PathBuf,
    pub style_dir: PathBuf,
    pub skills_dir: PathBuf,
    pub read_only: bool,
}

impl Paths {
    pub fn from_config(cfg: &Config) -> Self {
        Self {
            rag_db: cfg.rag_db_path(),
            manuscripts_db: cfg.manuscripts_db_path(),
            manuscripts_root: cfg.manuscripts_dir(),
            style_dir: cfg.style_dir(),
            skills_dir: cfg.skills_dir(),
            read_only: !cfg.allow_writes,
        }
    }

    pub fn project_dir(&self, slug: &str) -> PathBuf {
        self.manuscripts_root.join(slug)
    }

    pub fn file_path(&self, project_slug: &str, file_slug: &str) -> PathBuf {
        self.project_dir(project_slug).join(format!("{file_slug}.md"))
    }

    pub fn asset_path(&self, project_slug: &str, stored_name: &str) -> PathBuf {
        self.project_dir(project_slug).join("assets").join(stored_name)
    }
}

fn ro_conn(path: &Path) -> WResult<Connection> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    Ok(conn)
}

fn writing_conn(paths: &Paths) -> WResult<Connection> {
    if paths.read_only {
        let conn = ro_conn(&paths.manuscripts_db)?;
        recovery::recover(paths, &conn)?;
        return Ok(conn);
    }
    if let Some(parent) = paths.manuscripts_db.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let conn = Connection::open(&paths.manuscripts_db)?;
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")?;
    conn.execute_batch(DDL)?;
    migrate(&conn)?;
    recovery::recover(paths, &conn)?;
    Ok(conn)
}

fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    let has_col = |table: &str, col: &str| -> rusqlite::Result<bool> {
        let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
        let names: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(1))?
            .collect::<Result<_, _>>()?;
        Ok(names.iter().any(|n| n == col))
    };
    if !has_col("writing_projects", "settings_json")? {
        conn.execute("ALTER TABLE writing_projects ADD COLUMN settings_json TEXT NOT NULL DEFAULT '{}'", [])?;
    }
    for (col, ddl) in [
        ("page_style", "TEXT NOT NULL DEFAULT 'manuscript'"),
        ("layout_json", "TEXT NOT NULL DEFAULT '{}'"),
    ] {
        if !has_col("writing_files", col)? {
            conn.execute(&format!("ALTER TABLE writing_files ADD COLUMN {col} {ddl}"), [])?;
        }
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS writing_assets (
            id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES writing_projects(id) ON DELETE CASCADE,
            stored_name TEXT NOT NULL, original_name TEXT NOT NULL, mime_type TEXT NOT NULL,
            byte_size INTEGER NOT NULL, created_at REAL NOT NULL, UNIQUE(project_id, stored_name));
         CREATE INDEX IF NOT EXISTS idx_writing_assets_project ON writing_assets(project_id, created_at);",
    )?;
    Ok(())
}

// ── Small helpers ───────────────────────────────────────────────────────────

pub fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

pub fn gen_id(prefix: &str) -> String {
    use rand::Rng;
    let mut rng = rand::rng();
    let hex: String = (0..8).map(|_| format!("{:x}", rng.random_range(0..16))).collect();
    format!("{prefix}_{hex}")
}

pub fn word_count(text: &str) -> usize {
    text.split_whitespace().count()
}

fn slug_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9_\-]{0,79}$").unwrap())
}

pub fn validate_slug(slug: &str) -> WResult<String> {
    let slug = slug.trim();
    if !slug_re().is_match(slug).unwrap_or(false) {
        return Err(WError::bad(
            "invalid name — use letters, numbers, '_' or '-' (no spaces, dots, slashes)",
        ));
    }
    Ok(slug.to_string())
}

pub fn slugify(text: &str, taken: &HashSet<String>) -> String {
    let mut base = String::new();
    for c in text.trim().chars() {
        if c.is_alphanumeric() || c == '_' || c == '-' {
            base.push(c);
        } else if !base.ends_with('-') {
            base.push('-');
        }
    }
    let base: String = base.trim_matches('-').to_lowercase().chars().take(60).collect();
    let base = if base.is_empty() { "untitled".to_string() } else { base };
    if taken.is_empty() {
        return base;
    }
    if !taken.contains(&base) {
        return base;
    }
    let mut i = 2;
    loop {
        let candidate = format!("{base}-{i}");
        if !taken.contains(&candidate) {
            return candidate;
        }
        i += 1;
    }
}

fn row_to_json(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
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

fn json_str(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

fn merge_layout(saved: Option<&Value>) -> Value {
    let mut merged = default_layout();
    if let (Some(Value::Object(base)), Some(Value::Object(extra))) = (Some(&mut merged), saved) {
        for (k, v) in extra {
            base.insert(k.clone(), v.clone());
        }
    }
    merged
}

fn parse_json_or_object(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap_or_else(|_| json!({}))
}

// ── Projects ────────────────────────────────────────────────────────────────

fn project_json(conn: &Connection, project_id: &str) -> WResult<Value> {
    let mut stmt = conn.prepare(
        "SELECT p.*, (SELECT COUNT(*) FROM writing_files f WHERE f.project_id = p.id) AS file_count
         FROM writing_projects p WHERE p.id = ?",
    )?;
    let row = stmt.query_row([project_id], |r| row_to_json(r)).optional()?;
    let mut d = match row {
        Some(v) => v,
        None => return Err(WError::missing("project not found")),
    };
    validate_disk_name(&json_str(&d, "slug"))?;
    let saved = d.get("settings_json").and_then(Value::as_str).map(parse_json_or_object);
    d["settings"] = merge_layout(saved.as_ref());

    let mut fs = conn.prepare(
        "SELECT slug, title, sort_order, page_style, layout_json FROM writing_files
         WHERE project_id=? ORDER BY sort_order, slug",
    )?;
    let files: Vec<Value> = fs
        .query_map([project_id], |r| row_to_json(r))?
        .collect::<Result<_, _>>()?;
    let mut files = files;
    for f in &mut files {
        validate_disk_name(&json_str(f, "slug"))?;
        f["layout"] = parse_json_or_object(f.get("layout_json").and_then(Value::as_str).unwrap_or("{}"));
    }
    d["files"] = Value::Array(files);
    Ok(d)
}

pub fn load_project(paths: &Paths, project_id: &str) -> WResult<Value> {
    let conn = writing_conn(paths)?;
    project_details(paths, &conn, project_id)
}

fn project_details(paths: &Paths, conn: &Connection, project_id: &str) -> WResult<Value> {
    let mut d = project_json(conn, project_id)?;
    // Fill word counts from disk for the returned file list.
    let slug = json_str(&d, "slug");
    let mut total = 0usize;
    if let Some(files) = d.get_mut("files").and_then(Value::as_array_mut) {
        for f in files.iter_mut() {
            let fs = json_str(f, "slug");
            let path = paths.file_path(&slug, &fs);
            let words = match read_text(&path) {
                Ok(text) => word_count(&text),
                Err(e) => {
                    f["read_error"] = json!(e.msg);
                    continue;
                }
            };
            f["words"] = json!(words);
            total += words;
        }
    }
    d["total_words"] = json!(total);
    Ok(d)
}

pub fn list_projects(paths: &Paths) -> WResult<Vec<Value>> {
    let conn = writing_conn(paths)?;
    let mut stmt = conn.prepare(
        "SELECT id FROM writing_projects ORDER BY updated_at DESC",
    )?;
    let ids: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<_, _>>()?;
    let mut out = Vec::new();
    for id in ids {
        out.push(project_details(paths, &conn, &id)?);
    }
    Ok(out)
}

pub fn create_project(
    paths: &Paths,
    title: &str,
    slug: &str,
    principal_claim: &str,
    techniques: &str,
) -> WResult<Value> {
    let mut conn = writing_conn(paths)?;
    let title = {
        let t = title.trim();
        if t.is_empty() { "Untitled manuscript" } else { t }
    };
    let taken: HashSet<String> = {
        let mut stmt = conn.prepare("SELECT slug FROM writing_projects")?;
        let rows: Vec<String> = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<_, _>>()?;
        rows.into_iter().collect()
    };
    let slug = if slug.trim().is_empty() {
        slugify(title, &taken)
    } else {
        validate_slug(slug)?
    };
    if taken.contains(&slug) {
        return Err(WError::bad(format!("a project named '{slug}' already exists")));
    }
    let pid = gen_id("wp");
    let now = now();
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO writing_projects (id, slug, title, principal_claim, techniques, created_at, updated_at)
         VALUES (?,?,?,?,?,?,?)",
        rusqlite::params![pid, slug, title, principal_claim, techniques, now, now],
    )?;
    tx.commit()?;
    drop(conn);
    load_project(paths, &pid)
}

pub fn update_project(
    paths: &Paths,
    project_id: &str,
    title: Option<&str>,
    jfr_manuscript_id: Option<&str>,
    principal_claim: Option<&str>,
    techniques: Option<&str>,
    settings: Option<&Value>,
) -> WResult<Value> {
    let conn = writing_conn(paths)?;
    let _ = project_json(&conn, project_id)?;
    let mut fields: Vec<String> = Vec::new();
    let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
    if let Some(t) = title {
        let t = t.trim();
        fields.push("title=?".into());
        params.push(Box::new(if t.is_empty() { "Untitled manuscript".to_string() } else { t.to_string() }));
    }
    if let Some(v) = jfr_manuscript_id {
        fields.push("jfr_manuscript_id=?".into());
        params.push(Box::new(if v.is_empty() { None::<String> } else { Some(v.to_string()) }));
    }
    if let Some(v) = principal_claim {
        fields.push("principal_claim=?".into());
        params.push(Box::new(v.to_string()));
    }
    if let Some(v) = techniques {
        fields.push("techniques=?".into());
        params.push(Box::new(v.to_string()));
    }
    if let Some(s) = settings {
        let mut merged = merge_layout(Some(s));
        let page_size = json_str(&merged, "page_size");
        merged["page_size"] = json!(if page_size == "a4" { "a4" } else { "letter" });
        let style = json_str(&merged, "page_style");
        merged["page_style"] = json!(if PAGE_STYLES.contains(&style.as_str()) { style } else { "manuscript".into() });
        fields.push("settings_json=?".into());
        params.push(Box::new(serde_json::to_string(&merged)?));
    }
    if !fields.is_empty() {
        fields.push("updated_at=?".into());
        params.push(Box::new(now()));
        params.push(Box::new(project_id.to_string()));
        let sql = format!("UPDATE writing_projects SET {} WHERE id=?", fields.join(", "));
        conn.execute(
            &sql,
            rusqlite::params_from_iter(params.iter().map(|b| b.as_ref())),
        )?;
    }
    load_project(paths, project_id)
}

pub fn delete_project(paths: &Paths, project_id: &str) -> WResult<()> {
    let db = writing_conn(paths)?;
    let conn = recovery::begin(paths, &db)?;
    let slug = json_str(&project_json(&conn, project_id)?, "slug");
    let dir = paths.project_dir(&slug);
    let mut files: Vec<_> = file_slugs(&conn, project_id)?.iter()
        .map(|name| paths.file_path(&slug, name)).collect();
    {
        let mut assets = conn.prepare("SELECT stored_name FROM writing_assets WHERE project_id=?")?;
        for name in assets.query_map([project_id], |r| r.get::<_, String>(0))? {
            let name = name?;
            if Path::new(&name).file_name().and_then(|n| n.to_str()) != Some(&name) {
                return Err(WError::bad("Invalid manuscript asset path"));
            }
            files.push(paths.asset_path(&slug, &name));
        }
    }
    conn.execute("DELETE FROM writing_projects WHERE id=?", [project_id])?;
    recovery::delete(paths, &db, conn, files)?;
    // Never recursively delete a manuscript folder: it may contain the
    // author's own files. Empty directory cleanup is optional.
    if !dir.is_symlink() {
        let _ = std::fs::remove_dir(dir.join("assets"));
        let _ = std::fs::remove_dir(dir);
    }
    Ok(())
}

// ── Files ───────────────────────────────────────────────────────────────────

fn file_slugs(conn: &Connection, project_id: &str) -> WResult<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT slug FROM writing_files WHERE project_id=? ORDER BY sort_order, slug",
    )?;
    let rows: Vec<String> = stmt.query_map([project_id], |r| r.get::<_, String>(0))?.collect::<Result<_, _>>()?;
    Ok(rows)
}

fn require_file(conn: &Connection, project_id: &str, slug: &str) -> WResult<(Value, String, String)> {
    // Generated names can contain non-ASCII letters even though explicitly
    // supplied slugs use the narrower legacy validator.
    validate_disk_name(slug)?;
    let slug = slug.to_owned();
    let project = project_json(conn, project_id)?;
    let project_slug = json_str(&project, "slug");
    let mut stmt = conn.prepare(
        "SELECT * FROM writing_files WHERE project_id=? AND slug=?",
    )?;
    let row = stmt.query_row(rusqlite::params![project_id, slug], |r| row_to_json(r)).optional()?;
    match row {
        Some(v) => Ok((v, project_slug, slug)),
        None => Err(WError::missing("file not found")),
    }
}

fn cite_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?<![\w\.\-@])@([\w\-]+)").unwrap())
}
fn wikilink_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"\[\[\s*([\w\-]+)(?:\s*\|\s*([^\[\]]+?))?\s*\]\]").unwrap())
}
fn md_filelink_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"\[[^\]]+\]\(([\w\-]+)\.md\)").unwrap())
}

fn validate_disk_name(name: &str) -> WResult<()> {
    if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_')) {
        return Err(WError::bad("Invalid manuscript path component"));
    }
    Ok(())
}

fn read_text(path: &Path) -> WResult<String> {
    if path.is_symlink() || path.parent().is_some_and(Path::is_symlink) {
        return Err(WError::bad("Linked manuscript sections cannot be opened safely"));
    }
    std::fs::read_to_string(path).map_err(|e| WError::bad(format!(
        "Cannot read section {}. Check the original Markdown file: {e}", path.file_name().unwrap_or_default().to_string_lossy()
    )))
}

pub fn load_file(paths: &Paths, project_id: &str, slug: &str) -> WResult<Value> {
    let conn = writing_conn(paths)?;
    file_snapshot(paths, &conn, project_id, slug, None)
}

fn file_snapshot(paths: &Paths, conn: &Connection, project_id: &str, slug: &str, pending: Option<&str>) -> WResult<Value> {
    let (row, project_slug, slug) = require_file(conn, project_id, slug)?;
    let path = paths.file_path(&project_slug, &slug);
    let content = match pending { Some(text) => text.to_owned(), None => read_text(&path)? };
    let mut d = row;
    d["content"] = json!(content);
    d["word_count"] = json!(word_count(&content));
    d["project_slug"] = json!(project_slug);
    let style = json_str(&d, "page_style");
    d["page_style"] = json!(if PAGE_STYLES.contains(&style.as_str()) { style } else { "manuscript".into() });
    d["layout"] = parse_json_or_object(d.get("layout_json").and_then(Value::as_str).unwrap_or("{}"));
    d["cites"] = json!(resolve_citations(paths, &content)?);
    let slugs = file_slugs(conn, project_id)?;
    let valid: HashSet<String> = slugs.iter().cloned().collect();
    d["links"] = json!(resolve_wikilinks(&content, &valid));
    let mut backlinks = Vec::new();
    for other in &slugs {
        if other != &slug && file_references(paths, &project_slug, other, &slug) {
            backlinks.push(other.clone());
        }
    }
    d["backlinks"] = json!(backlinks);
    Ok(d)
}

fn file_references(paths: &Paths, project_slug: &str, other_slug: &str, target_slug: &str) -> bool {
    let path = paths.file_path(project_slug, other_slug);
    let Ok(text) = read_text(&path) else { return false };
    let esc = fancy_regex::escape(target_slug);
    let link = Regex::new(&format!(r"\[\[\s*{esc}(?:\s*\||\s*\]\])")).ok();
    let md = Regex::new(&format!(r"\]\({esc}\.md\)")).ok();
    link.map(|r| r.is_match(&text).unwrap_or(false)).unwrap_or(false)
        || md.map(|r| r.is_match(&text).unwrap_or(false)).unwrap_or(false)
}

pub fn create_file(
    paths: &Paths,
    project_id: &str,
    title: &str,
    slug: &str,
    content: &str,
    page_style: &str,
    layout: &Value,
) -> WResult<Value> {
    let db = writing_conn(paths)?;
    let conn = recovery::begin(paths, &db)?;
    let project = project_json(&conn, project_id)?;
    let project_slug = json_str(&project, "slug");
    let title = {
        let t = title.trim();
        if t.is_empty() { "Untitled section" } else { t }
    };
    let taken: HashSet<String> = file_slugs(&conn, project_id)?.into_iter().collect();
    let slug = if slug.trim().is_empty() {
        slugify(title, &taken)
    } else {
        validate_slug(slug)?
    };
    if taken.contains(&slug) {
        return Err(WError::bad(format!("a file named '{slug}' already exists in this project")));
    }
    if content.len() > MAX_FILE_BYTES {
        return Err(WError::bad("content too large (max 2 MB)"));
    }
    let style = if PAGE_STYLES.contains(&page_style) { page_style } else { "manuscript" };
    let now = now();
    let next_order: i64 = conn.query_row(
        "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM writing_files WHERE project_id=?",
        [project_id],
        |r| r.get(0),
    )?;
    conn.execute(
        "INSERT INTO writing_files (project_id, slug, title, sort_order, created_at, updated_at, page_style, layout_json)
         VALUES (?,?,?,?,?,?,?,?)",
        rusqlite::params![project_id, slug, title, next_order, now, now, style, serde_json::to_string(layout)?],
    )?;
    let dir = paths.project_dir(&project_slug);
    if dir.is_symlink() { return Err(WError::bad("Cannot create a section in a linked directory")); }
    std::fs::create_dir_all(&dir)?;
    conn.execute("UPDATE writing_projects SET updated_at=? WHERE id=?", rusqlite::params![now, project_id])?;
    let saved = file_snapshot(paths, &conn, project_id, &slug, Some(content))?;
    recovery::write(paths, &db, conn, &paths.file_path(&project_slug, &slug), content.as_bytes(), None)?;
    Ok(saved)
}

pub fn update_file(
    paths: &Paths,
    project_id: &str,
    slug: &str,
    title: Option<&str>,
    content: Option<&str>,
    page_style: Option<&str>,
    layout: Option<&Value>,
    base_revision: Option<&str>,
) -> WResult<Value> {
    let db = writing_conn(paths)?;
    let conn = recovery::begin(paths, &db)?;
    let (row, project_slug, slug) = require_file(&conn, project_id, slug)?;
    let path = paths.file_path(&project_slug, &slug);
    let previous = read_text(&path)?;
    if base_revision.is_some_and(|r| r != labui_core::content_revision(&previous)) {
        return Err(WError { conflict: true, ..WError::bad("This section changed on disk. Keep a copy of your draft before reloading.") });
    }
    if let Some(c) = content {
        if c.len() > MAX_FILE_BYTES {
            return Err(WError::bad("content too large (max 2 MB)"));
        }
    }
    let now = now();
    if let Some(t) = title {
        let t = t.trim();
        let t = if t.is_empty() { json_str(&row, "title") } else { t.to_string() };
        conn.execute(
            "UPDATE writing_files SET title=?, updated_at=? WHERE project_id=? AND slug=?",
            rusqlite::params![t, now, project_id, slug],
        )?;
    }
    if let Some(s) = page_style {
        if !PAGE_STYLES.contains(&s) {
            return Err(WError::bad(format!("unknown page style: {s}")));
        }
        conn.execute(
            "UPDATE writing_files SET page_style=? WHERE project_id=? AND slug=?",
            rusqlite::params![s, project_id, slug],
        )?;
    }
    if let Some(l) = layout {
        conn.execute(
            "UPDATE writing_files SET layout_json=? WHERE project_id=? AND slug=?",
            rusqlite::params![serde_json::to_string(l)?, project_id, slug],
        )?;
    }
    conn.execute(
        "UPDATE writing_files SET updated_at=? WHERE project_id=? AND slug=?",
        rusqlite::params![now, project_id, slug],
    )?;
    conn.execute("UPDATE writing_projects SET updated_at=? WHERE id=?", rusqlite::params![now, project_id])?;
    let saved = file_snapshot(paths, &conn, project_id, &slug, Some(content.unwrap_or(&previous)))?;
    if let Some(text) = content.filter(|c| *c != previous) {
        recovery::write(paths, &db, conn, &path, text.as_bytes(), Some(&previous))?;
    } else {
        conn.commit()?;
    }
    Ok(saved)
}

pub fn delete_file(paths: &Paths, project_id: &str, slug: &str) -> WResult<()> {
    let db = writing_conn(paths)?;
    let conn = recovery::begin(paths, &db)?;
    let (_, project_slug, slug) = require_file(&conn, project_id, slug)?;
    conn.execute("DELETE FROM writing_files WHERE project_id=? AND slug=?", rusqlite::params![project_id, slug])?;
    conn.execute("UPDATE writing_projects SET updated_at=? WHERE id=?", rusqlite::params![now(), project_id])?;
    let path = paths.file_path(&project_slug, &slug);
    recovery::delete(paths, &db, conn, vec![path])
}

pub fn reorder_files(paths: &Paths, project_id: &str, slugs: &[String]) -> WResult<()> {
    reorder_checked(paths, project_id, slugs, None)
}

pub fn reorder_checked(paths: &Paths, project_id: &str, slugs: &[String], base: Option<&[String]>) -> WResult<()> {
    let db = writing_conn(paths)?;
    let conn = recovery::begin(paths, &db)?;
    let _ = project_json(&conn, project_id)?;
    let current = file_slugs(&conn, project_id)?;
    if base.is_some_and(|order| order != current) {
        return Err(WError { conflict: true, ..WError::bad("Section order changed elsewhere. Reload the project before reordering.") });
    }
    let known: HashSet<String> = current.into_iter().collect();
    let given: HashSet<String> = slugs.iter().cloned().collect();
    if known != given || slugs.len() != known.len() {
        return Err(WError::bad("reorder list must contain every file slug exactly once"));
    }
    for (i, s) in slugs.iter().enumerate() {
        conn.execute(
            "UPDATE writing_files SET sort_order=? WHERE project_id=? AND slug=?",
            rusqlite::params![i as i64, project_id, s],
        )?;
    }
    conn.execute("UPDATE writing_projects SET updated_at=? WHERE id=?", rusqlite::params![now(),project_id])?;
    conn.commit()?;
    Ok(())
}

// ── Assets ──────────────────────────────────────────────────────────────────

fn asset_ext(original_name: &str, mime: &str) -> String {
    if let Some((_, ext)) = ASSET_MIME_EXT.iter().find(|(m, _)| *m == mime) {
        return (*ext).to_string();
    }
    let ext = std::path::Path::new(original_name)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
        .unwrap_or_default();
    if ASSET_MIME_EXT.iter().any(|(_, e)| *e == ext) {
        ext
    } else {
        ".bin".into()
    }
}

pub fn list_assets(paths: &Paths, project_id: &str) -> WResult<Vec<Value>> {
    let conn = writing_conn(paths)?;
    let project = project_json(&conn, project_id)?;
    let slug = json_str(&project, "slug");
    let mut stmt = conn.prepare(
        "SELECT id, original_name, mime_type, byte_size, created_at, stored_name
         FROM writing_assets WHERE project_id=? ORDER BY created_at DESC",
    )?;
    let rows: Vec<Value> = stmt.query_map([project_id], |r| row_to_json(r))?.collect::<Result<_, _>>()?;
    let mut out = Vec::new();
    for mut r in rows {
        let stored = json_str(&r, "stored_name");
        if paths.asset_path(&slug, &stored).exists() {
            let id = json_str(&r, "id");
            r["url"] = json!(format!("/api/rag/projects/{project_id}/assets/{id}"));
            out.push(r);
        }
    }
    Ok(out)
}

pub fn get_asset(paths: &Paths, project_id: &str, asset_id: &str) -> WResult<(Value, PathBuf)> {
    let conn = writing_conn(paths)?;
    lookup_asset(&conn, paths, project_id, asset_id)
}

fn lookup_asset(conn: &Connection, paths: &Paths, project_id: &str, asset_id: &str) -> WResult<(Value, PathBuf)> {
    let project = project_json(conn, project_id)?;
    let slug = json_str(&project, "slug");
    let mut stmt = conn.prepare("SELECT * FROM writing_assets WHERE project_id=? AND id=?")?;
    let row = stmt.query_row(rusqlite::params![project_id, asset_id], |r| row_to_json(r)).optional()?;
    let row = match row {
        Some(r) => r,
        None => return Err(WError::missing("asset not found")),
    };
    let stored = json_str(&row, "stored_name");
    let path = paths.asset_path(&slug, &stored);
    if Path::new(&stored).file_name().and_then(|n| n.to_str()) != Some(&stored)
        || paths.project_dir(&slug).is_symlink() || path.parent().is_some_and(Path::is_symlink)
        || path.is_symlink() || !path.is_file() {
        return Err(WError::missing("asset file not found"));
    }
    Ok((row, path))
}

pub fn create_asset(
    paths: &Paths,
    project_id: &str,
    original_name: &str,
    mime_type: &str,
    data: &[u8],
) -> WResult<Value> {
    let db = writing_conn(paths)?;
    let conn = recovery::begin(paths, &db)?;
    let project = project_json(&conn, project_id)?;
    let slug = json_str(&project, "slug");
    let mime = mime_type.split(';').next().unwrap_or("").trim().to_lowercase();
    if !ASSET_MIME_EXT.iter().any(|(m, _)| *m == mime) {
        return Err(WError::bad("unsupported image type — use PNG, JPEG, WebP, GIF, or SVG"));
    }
    if data.is_empty() || data.len() > MAX_ASSET_BYTES {
        return Err(WError::bad("image is empty or larger than 15 MB"));
    }
    let original: String = std::path::Path::new(original_name)
        .file_name()
        .map(|n| n.to_string_lossy().chars().take(180).collect())
        .unwrap_or_else(|| "figure".into());
    let asset_id = gen_id("asset");
    let stored = format!("{asset_id}{}", asset_ext(&original, &mime));
    let path = paths.asset_path(&slug, &stored);
    if let Some(parent) = path.parent() {
        if paths.project_dir(&slug).is_symlink() || parent.is_symlink() {
            return Err(WError::bad("Cannot write manuscript assets to a linked directory"));
        }
        std::fs::create_dir_all(parent)?;
    }
    let now = now();
    conn.execute(
        "INSERT INTO writing_assets (id, project_id, stored_name, original_name, mime_type, byte_size, created_at)
         VALUES (?,?,?,?,?,?,?)",
        rusqlite::params![asset_id, project_id, stored, original, mime, data.len() as i64, now],
    )?;
    conn.execute("UPDATE writing_projects SET updated_at=? WHERE id=?", rusqlite::params![now, project_id])?;
    let mut row = conn.query_row("SELECT * FROM writing_assets WHERE project_id=? AND id=?",
        [project_id, &asset_id], row_to_json)?;
    recovery::write(paths, &db, conn, &path, data, None)?;
    row["url"] = json!(format!("/api/rag/projects/{project_id}/assets/{asset_id}"));
    Ok(row)
}

pub fn delete_asset(paths: &Paths, project_id: &str, asset_id: &str) -> WResult<()> {
    let db = writing_conn(paths)?;
    let conn = recovery::begin(paths, &db)?;
    let (_, path) = lookup_asset(&conn, paths, project_id, asset_id)?;
    conn.execute("DELETE FROM writing_assets WHERE project_id=? AND id=?", rusqlite::params![project_id, asset_id])?;
    conn.execute("UPDATE writing_projects SET updated_at=? WHERE id=?", rusqlite::params![now(), project_id])?;
    recovery::delete(paths, &db, conn, vec![path])
}

// ── Citations ───────────────────────────────────────────────────────────────

// Use Markdown source ranges to keep examples and link destinations literal.
fn citation_tokens(text: &str) -> Vec<(std::ops::Range<usize>, &str)> {
    use pulldown_cmark::{Event, Parser, Tag, TagEnd};
    let mut tokens = Vec::new();
    if !text.contains('@') { return tokens; }
    let mut skip = false;
    for (event, range) in Parser::new(text).into_offset_iter() {
        match event {
            Event::Start(Tag::CodeBlock(_)) => skip = true,
            Event::End(TagEnd::CodeBlock) => skip = false,
            Event::Text(_) if !skip => {
                for m in cite_re().captures_iter(&text[range.clone()]).flatten() {
                    let key = m.get(1).unwrap();
                    let start = range.start + key.start() - 1;
                    if text[..start].ends_with(['\\', '@']) { continue; }
                    tokens.push((start..range.start + key.end(), key.as_str()));
                }
            }
            _ => (),
        }
    }
    tokens
}

pub fn resolve_citations(paths: &Paths, text: &str) -> WResult<Vec<String>> {
    let (rows, _) = catalog::bibliography(paths, std::iter::once(text))?;
    Ok(rows.iter().map(|row| row["paper_id"].as_str().or_else(|| row["citation_key"].as_str())
        .unwrap_or_default().to_string()).collect())
}

pub fn resolve_wikilinks(text: &str, valid: &HashSet<String>) -> Vec<Value> {
    let mut seen: Vec<Value> = Vec::new();
    for cap in wikilink_re().captures_iter(text).flatten() {
        let slug = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let label = cap.get(2).map(|m| m.as_str()).unwrap_or(slug).trim();
        if valid.contains(slug) && !seen.iter().any(|v| v["slug"] == slug) {
            seen.push(json!({"slug": slug, "label": label}));
        }
    }
    for cap in md_filelink_re().captures_iter(text).flatten() {
        let slug = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        if valid.contains(slug) && !seen.iter().any(|v| v["slug"] == slug) {
            seen.push(json!({"slug": slug, "label": slug}));
        }
    }
    seen
}

fn catalog_row<P: rusqlite::Params>(paths: &Paths, sql: &str, params: P) -> WResult<Option<Value>> {
    if !paths.rag_db.exists() {
        return Ok(None);
    }
    let conn = ro_conn(&paths.rag_db)?;
    if !catalog::has_table(&conn, "citation_catalog")? { return Ok(None); }
    let mut stmt = conn.prepare(sql)?;
    let row = stmt.query_row(params, |r| row_to_json(r)).optional()?;
    Ok(row.map(catalog_decorate))
}

fn catalog_decorate(mut d: Value) -> Value {
    let aliases = d
        .get("aliases_json")
        .and_then(Value::as_str)
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .unwrap_or_else(|| json!([]));
    d["aliases"] = aliases;
    if let Some(o) = d.as_object_mut() {
        o.remove("aliases_json");
    }
    d["key"] = d.get("citation_key").cloned().unwrap_or(Value::Null);
    d
}

pub fn resolve_key(paths: &Paths, token: &str) -> WResult<Option<Value>> {
    let token = token.trim().trim_start_matches('@');
    if token.is_empty() {
        return Ok(None);
    }
    if let Some(row) = catalog_row(
        paths,
        "SELECT * FROM citation_catalog WHERE citation_key=? OR paper_id=? LIMIT 1",
        rusqlite::params![token, token],
    )? {
        return Ok(Some(row));
    }
    catalog_row(
        paths,
        "SELECT * FROM citation_catalog WHERE EXISTS
         (SELECT 1 FROM json_each(citation_catalog.aliases_json) WHERE value=?) LIMIT 1",
        rusqlite::params![token],
    )
}

struct Manuscript {
    project: Value,
    files: Vec<(String, String, String)>,
    citations: Vec<Value>,
    numbered: HashMap<String, usize>,
}

fn manuscript(paths: &Paths, project_id: &str) -> WResult<Manuscript> {
    let db = writing_conn(paths)?;
    // Serialize with the writer across the file reads, not just the SELECTs.
    let tx = if paths.read_only { db.unchecked_transaction()? } else { recovery::begin(paths, &db)? };
    let project = project_json(&tx, project_id)?;
    let slug = json_str(&project, "slug");
    let mut files = Vec::new();
    for file in project["files"].as_array().unwrap() {
        let name = json_str(file, "slug");
        let body = read_text(&paths.file_path(&slug, &name))?;
        files.push((name, json_str(file, "title"), body));
    }
    tx.commit()?;
    let (citations, numbered) = catalog::bibliography(paths, files.iter().map(|f| f.2.as_str()))?;
    Ok(Manuscript { project, files, citations, numbered })
}

pub fn project_citations(paths: &Paths, project_id: &str) -> WResult<Vec<Value>> {
    Ok(manuscript(paths, project_id)?.citations)
}

fn escape_like(q: &str) -> String {
    q.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

pub fn catalog_search(paths: &Paths, q: &str, limit: usize) -> WResult<Vec<Value>> {
    let q = q.trim().trim_start_matches('@');
    if !paths.rag_db.exists() {
        return Ok(Vec::new());
    }
    let conn = ro_conn(&paths.rag_db)?;
    if !catalog::has_table(&conn, "citation_catalog")? { return Ok(Vec::new()); }
    let like = format!("%{}%", escape_like(q));
    let prefix = format!("{}%", escape_like(q));
    let limit = limit.clamp(1, 50) as i64;
    let mut stmt = conn.prepare(
        "SELECT * FROM citation_catalog c WHERE
           (c.paper_id IS NULL OR EXISTS(SELECT 1 FROM papers p WHERE p.paper_id=c.paper_id)) AND
           (citation_key LIKE ? ESCAPE '\\' OR title LIKE ? ESCAPE '\\' OR authors LIKE ? ESCAPE '\\'
            OR doi LIKE ? ESCAPE '\\' OR paper_id LIKE ? ESCAPE '\\' OR aliases_json LIKE ? ESCAPE '\\')
         ORDER BY CASE WHEN citation_key LIKE ? ESCAPE '\\' THEN 0 ELSE 1 END,
                  (year IS NULL), year DESC, title, citation_key LIMIT ?",
    )?;
    let rows: Vec<Value> = stmt
        .query_map(
            rusqlite::params![like, like, like, like, like, like, prefix, limit],
            |r| row_to_json(r),
        )?
        .collect::<Result<_, _>>()?;
    Ok(rows.into_iter().map(catalog_decorate).collect())
}

pub fn catalog_all(paths: &Paths, limit: usize) -> WResult<Vec<Value>> {
    read_catalog(paths, limit.clamp(1, 1000) as i64)
}

fn read_catalog(paths: &Paths, limit: i64) -> WResult<Vec<Value>> {
    if !paths.rag_db.exists() {
        return Ok(Vec::new());
    }
    let conn = ro_conn(&paths.rag_db)?;
    if !catalog::has_table(&conn, "citation_catalog")? { return Ok(Vec::new()); }
    let mut stmt = conn.prepare(
        "SELECT * FROM citation_catalog ORDER BY citation_key LIMIT ?",
    )?;
    let rows: Vec<Value> = stmt
        .query_map([limit], |r| row_to_json(r))?
        .collect::<Result<_, _>>()?;
    Ok(rows.into_iter().map(catalog_decorate).collect())
}

pub fn search_papers(paths: &Paths, q: &str, limit: usize) -> WResult<Vec<Value>> {
    let q = q.trim();
    if q.chars().count() < 2 || !paths.rag_db.exists() {
        return Ok(Vec::new());
    }
    autocomplete(paths, q, limit)
}

// ── Export ──────────────────────────────────────────────────────────────────

pub fn bibtex_key(paper_id: &str) -> String {
    let key: String = paper_id.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let key: String = key.chars().take(40).collect();
    if key.is_empty() { "ref".into() } else { key }
}

pub fn render_bibtex(citations: &[Value]) -> String {
    let mut lines = vec![
        "% References — cited in this manuscript (generated by LabUI)".to_string(),
        String::new(),
    ];
    for c in citations {
        let key = c
            .get("citation_key")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| bibtex_key(&json_str(c, "paper_id")));
        let mut fields = Vec::new();
        for (prefix, field) in [
            ("  author  = ", "authors"),
            ("  title   = ", "title"),
            ("  year    = ", "year"),
            ("  journal = ", "journal"),
            ("  volume  = ", "volume"),
            ("  number  = ", "issue"),
            ("  pages   = ", "pages"),
            ("  publisher = ", "publisher"),
            ("  doi     = ", "doi"),
            ("  url     = ", "url"),
        ] {
            let val = c.get(field).cloned().unwrap_or(Value::Null);
            let text = match val {
                Value::String(s) => s,
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            };
            if !text.is_empty() {
                fields.push(format!("{prefix}{{{text}}},"));
            }
        }
        lines.push(format!("@article{{{key},"));
        lines.extend(fields);
        lines.push("}".into());
        lines.push(String::new());
    }
    lines.join("\n")
}

pub fn catalog_bibtex(paths: &Paths) -> WResult<String> {
    let records = read_catalog(paths, i64::MAX)?;
    let mut lines = vec![
        "% Citation catalog — generated by LabUI".to_string(),
        String::new(),
    ];
    for c in records {
        let mut fields = Vec::new();
        for (name, field) in [
            ("author", "authors"),
            ("title", "title"),
            ("year", "year"),
            ("journal", "journal"),
            ("volume", "volume"),
            ("number", "issue"),
            ("pages", "pages"),
            ("publisher", "publisher"),
            ("doi", "doi"),
            ("url", "url"),
        ] {
            let val = c.get(field).cloned().unwrap_or(Value::Null);
            let text = match val {
                Value::String(s) => s,
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            };
            if !text.is_empty() {
                let escaped = text.replace('{', "\\{").replace('}', "\\}");
                fields.push(format!("  {name:<10}= {{{escaped}}},"));
            }
        }
        let key = c
            .get("citation_key")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("reference");
        lines.push(format!("@article{{{key},"));
        lines.extend(fields);
        lines.push("}".into());
        lines.push(String::new());
    }
    Ok(lines.join("\n"))
}

/// `@key` becomes `[1]`; a group in brackets, `[@a; @b]`, becomes `[1, 2]`.
fn replace_citations(text: &str, numbered: &HashMap<String, usize>) -> String {
    let tokens = citation_tokens(text);
    let mut out = String::with_capacity(text.len());
    let (mut last, mut i) = (0, 0);
    while i < tokens.len() {
        let mut end = i;
        while end + 1 < tokens.len()
            && matches!(text[tokens[end].0.end..tokens[end + 1].0.start].trim(), ";" | ",") {
            end += 1;
        }
        let head = text[last..tokens[i].0.start].trim_end_matches([' ', '\t']);
        let tail = text[tokens[end].0.end..].trim_start_matches([' ', '\t']);
        let numbers: Option<Vec<usize>> = tokens[i..=end].iter().map(|(_, key)| numbered.get(*key).copied()).collect();
        let numbers = numbers.filter(|_| head.ends_with('[') && tail.starts_with(']') && !tail.starts_with("]("));
        if let Some(mut numbers) = numbers {
            numbers.sort_unstable();
            numbers.dedup();
            out.push_str(head);
            out.push_str(&numbers.iter().map(ToString::to_string).collect::<Vec<_>>().join(", "));
            last = text.len() - tail.len();
            i = end + 1;
            continue;
        }
        let (range, key) = &tokens[i];
        out.push_str(&text[last..range.start]);
        match numbered.get(*key) {
            Some(n) => out.push_str(&format!("[{n}]")),
            None => out.push_str(&text[range.clone()]),
        }
        last = range.end;
        i += 1;
    }
    out.push_str(&text[last..]);
    out
}

fn flatten_filelinks(text: &str, titles: &HashMap<String, String>) -> String {
    let mut out = String::new();
    let mut last = 0;
    for cap in wikilink_re().captures_iter(text).flatten() {
        let Some(whole) = cap.get(0) else { continue };
        out.push_str(&text[last..whole.start()]);
        let slug = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let label = cap.get(2).map(|m| m.as_str().trim().to_string());
        out.push_str(&label.unwrap_or_else(|| titles.get(slug).cloned().unwrap_or_else(|| slug.to_string())));
        last = whole.end();
    }
    out.push_str(&text[last..]);
    // [text](slug.md) → text
    let mut final_out = String::new();
    let mut last = 0;
    for cap in md_filelink_re().captures_iter(&out).flatten() {
        let Some(whole) = cap.get(0) else { continue };
        final_out.push_str(&out[last..whole.start()]);
        let inner = &whole.as_str()[1..];
        if let Some(idx) = inner.find("](") {
            final_out.push_str(&inner[..idx]);
        }
        last = whole.end();
    }
    final_out.push_str(&out[last..]);
    final_out
}

pub fn render_export_md(paths: &Paths, project_id: &str) -> WResult<String> {
    let Manuscript { project, files, citations, numbered } = manuscript(paths, project_id)?;
    let titles = files.iter().map(|(slug, title, _)| (slug.clone(), title.clone())).collect();

    let mut parts = vec![format!("# {}", json_str(&project, "title")), String::new()];
    for (_, title, body) in &files {
        let body = body.trim();
        if body.is_empty() {
            continue;
        }
        let first = body.lines().next().unwrap_or("").trim();
        if !first.starts_with('#') {
            parts.push(format!("## {title}"));
            parts.push(String::new());
        }
        parts.push(flatten_filelinks(&replace_citations(body, &numbered), &titles));
        parts.push(String::new());
    }
    if !citations.is_empty() {
        parts.push("## References".into());
        parts.push(String::new());
        for c in &citations {
            let n = c.get("n").and_then(Value::as_u64).unwrap_or(0);
            let authors = c
                .get("authors")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(|s| format!("{s}. "))
                .unwrap_or_default();
            let year = c
                .get("year")
                .and_then(|v| match v {
                    Value::Number(n) => Some(n.to_string()),
                    Value::String(s) if !s.is_empty() => Some(s.clone()),
                    _ => None,
                })
                .map(|y| format!(" {y}."))
                .unwrap_or_default();
            let doi = c
                .get("doi")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(|d| format!(" DOI: {d}."))
                .unwrap_or_default();
            let title = c
                .get("title")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| json_str(c, "paper_id"));
            parts.push(format!("[{n}] {authors}{title}.{year}{doi}"));
        }
    }
    Ok(parts.join("\n").trim_end().to_string() + "\n")
}

pub fn abstract_text(paths: &Paths, project_id: &str) -> WResult<String> {
    let conn = writing_conn(paths)?;
    let project = project_json(&conn, project_id)?;
    let slug = json_str(&project, "slug");
    let slugs = file_slugs(&conn, project_id)?;
    let mut candidates: Vec<String> = Vec::new();
    if slugs.iter().any(|s| s == "abstract") {
        candidates.push("abstract".into());
    }
    if let Some(first) = slugs.first() {
        candidates.push(first.clone());
    }
    for s in candidates {
        let text = read_text(&paths.file_path(&slug, &s))?;
        let text = text.trim();
        if !text.is_empty() {
            return Ok(text.to_string());
        }
    }
    Ok(String::new())
}

pub fn guess_section(texts: &[&str]) -> Option<String> {
    const HINTS: [(&str, &str); 13] = [
        ("results and discussion", "results"),
        ("introduction", "intro"),
        ("background", "intro"),
        ("method", "methods"),
        ("experimental", "methods"),
        ("materials", "methods"),
        ("result", "results"),
        ("discussion", "discussion"),
        ("conclusion", "conclusion"),
        ("abstract", "abstract"),
        ("summary", "abstract"),
        ("reviewer", "reviewer"),
        ("intro", "intro"),
    ];
    let blob = texts
        .iter()
        .map(|t| t.to_lowercase().replace('-', " ").replace('_', " "))
        .collect::<Vec<_>>()
        .join(" ");
    for (needle, section) in HINTS {
        if blob.contains(needle) {
            return Some(section.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skills::{DEFAULT_BUDGET_CHARS, DEFAULT_SKILL};

    fn fixture() -> (Paths, PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "labui-writing-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("manuscripts")).unwrap();
        let paths = Paths {
            rag_db: root.join("rag.db"),
            manuscripts_db: root.join("manuscripts.db"),
            manuscripts_root: root.join("manuscripts"),
            style_dir: root.join("style"),
            skills_dir: root.join("skills"),
            read_only: false,
        };
        let conn = Connection::open(&paths.rag_db).unwrap();
        conn.execute_batch(
            "CREATE TABLE papers (paper_id TEXT PRIMARY KEY, title TEXT, authors TEXT, year INTEGER,
             doi TEXT, journal TEXT, volume TEXT, issue TEXT, pages TEXT, publisher TEXT, url TEXT, abstract TEXT);
             INSERT INTO papers VALUES ('p1','Bubble paper','Cai, X.',2024,'10.1/x','J. Test','1','2','3-4','Pub','http://x','A');
             CREATE TABLE citation_catalog (citation_key TEXT PRIMARY KEY, paper_id TEXT UNIQUE, title TEXT NOT NULL DEFAULT '',
             authors TEXT NOT NULL DEFAULT '', year INTEGER, doi TEXT NOT NULL DEFAULT '', journal TEXT NOT NULL DEFAULT '',
             volume TEXT NOT NULL DEFAULT '', issue TEXT NOT NULL DEFAULT '', pages TEXT NOT NULL DEFAULT '',
             publisher TEXT NOT NULL DEFAULT '', url TEXT NOT NULL DEFAULT '', abstract TEXT NOT NULL DEFAULT '',
             source TEXT NOT NULL DEFAULT 'rag', external_id TEXT NOT NULL DEFAULT '', aliases_json TEXT NOT NULL DEFAULT '[]',
             confidence REAL NOT NULL DEFAULT 1.0, created_at REAL NOT NULL, updated_at REAL NOT NULL);",
        )
        .unwrap();
        (paths, root)
    }

    #[test]
    fn draft_audit_uses_export_keys_and_flags_missing_sources() {
        let (paths, root) = fixture();
        let text = "Each study used the same method for comparing the two groups. ".repeat(9)
            + "See @p1 and @p1. Check @Missing. Example `@p1` and me@example.com.";
        let report = audit::audit_draft(&paths, &text, Some("intro")).unwrap();
        assert_eq!(report["section"]["rows"][0]["n"], 2);
        assert_eq!(report["resolved_citations"], 2);
        assert_eq!(report["unresolved_keys"], json!(["Missing"]));
        let plain = audit::audit_text(&text.replace("@Missing", ""), Some("intro"));
        assert_eq!(plain["section"]["rows"][0]["n"], 2);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn grouped_citations_share_one_pair_of_brackets() {
        let n = HashMap::from([("a".to_string(), 1), ("b".to_string(), 2)]);
        assert_eq!(replace_citations("x [@b; @a] y @a.", &n), "x [1, 2] y [1].");
        assert_eq!(replace_citations("one [@a], two [ @b , @b ]", &n), "one [1], two [2]");
        assert_eq!(replace_citations("[@a; @zz] and @a, @b", &n), "[[1]; @zz] and [1], [2]");
    }

    #[test]
    fn project_file_citation_and_export_roundtrip() {
        let (paths, root) = fixture();
        let project = create_project(&paths, "Test manuscript", "", "claim", "technique").unwrap();
        let id = project["id"].as_str().unwrap().to_string();
        assert_eq!(project["slug"], "test-manuscript");
        create_file(
            &paths,
            &id,
            "Introduction",
            "",
            "We study @p1 here.\n\nSee [[methods]].",
            "manuscript",
            &json!({}),
        )
        .unwrap();
        create_file(&paths, &id, "Methods", "", "We did things.", "manuscript", &json!({})).unwrap();

        let loaded = load_project(&paths, &id).unwrap();
        assert_eq!(loaded["files"].as_array().unwrap().len(), 2);
        assert!(loaded["total_words"].as_u64().unwrap() > 0);

        let citations = project_citations(&paths, &id).unwrap();
        assert_eq!(citations.len(), 1);
        assert_eq!(citations[0]["n"], 1);
        assert_eq!(citations[0]["paper_id"], "p1");

        let md = render_export_md(&paths, &id).unwrap();
        assert!(md.starts_with("# Test manuscript"));
        assert!(md.contains("We study [1] here."));
        assert!(md.contains("## References"));
        assert!(md.contains("[1] Cai, X.. Bubble paper. 2024. DOI: 10.1/x."));

        let bib = render_bibtex(&citations);
        assert!(bib.contains("@article{p1,"));
        assert!(bib.contains("author  = {Cai, X.},"));

        let file = load_file(&paths, &id, "introduction").unwrap();
        assert_eq!(file["cites"], json!(["p1"]));
        assert_eq!(file["links"], json!([{"slug":"methods","label":"methods"}]));
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn manuscript_edits_reject_stale_or_invalid_saves_and_incomplete_exports() {
        let (paths, root) = fixture();
        let project = create_project(&paths, "Research", "", "", "").unwrap();
        let id = project["id"].as_str().unwrap();
        let file = create_file(&paths, id, "研究", "", "first", "manuscript", &json!({})).unwrap();
        let slug = file["slug"].as_str().unwrap();
        let revision = labui_core::content_revision("first");
        let edit = |text, style| update_file(&paths, id, slug, Some("Changed"), Some(text), style, None, Some(&revision));
        assert!(edit("invalid", Some("bad-style")).is_err());
        assert_eq!(load_file(&paths, id, slug).unwrap()["title"], "研究");
        edit("second", None).unwrap();
        assert!(edit("stale", None).unwrap_err().conflict);
        assert_eq!(load_file(&paths, id, slug).unwrap()["content"], "second");
        let path = paths.file_path("research", slug);
        std::fs::remove_file(&path).unwrap();
        assert!(load_file(&paths, id, slug).is_err());
        assert!(render_export_md(&paths, id).is_err());
        std::fs::write(path.with_file_name("existing.md"), "untracked").unwrap();
        assert!(create_file(&paths, id, "Existing", "", "replacement", "manuscript", &json!({})).is_err());
        assert_eq!(std::fs::read_to_string(path.with_file_name("existing.md")).unwrap(), "untracked");
        assert_eq!(load_project(&paths, id).unwrap()["file_count"], 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn deferred_commit_failure_restores_sections_and_project_delete_preserves_untracked_files() -> WResult<()> {
        let (paths, root) = fixture();
        let project = create_project(&paths, "Research", "", "", "")?;
        let id = project["id"].as_str().unwrap();
        let dir = paths.project_dir("research");
        create_file(&paths, id, "Intro", "", "original", "manuscript", &json!({}))?;
        let asset = create_asset(&paths, id, "figure.png", "image/png", b"fixture bytes")?;
        let asset_path = get_asset(&paths, id, asset["id"].as_str().unwrap())?.1;
        std::fs::write(dir.join("other.md"), "personal draft")?;
        std::fs::write(dir.join("assets/other.png"), "personal figure")?;
        let db = writing_conn(&paths)?;
        db.execute_batch("CREATE TABLE fail_at_commit(id TEXT REFERENCES writing_projects(id) DEFERRABLE INITIALLY DEFERRED);
            CREATE TRIGGER fail_edit AFTER UPDATE ON writing_projects
              BEGIN INSERT INTO fail_at_commit VALUES('missing'); END;
            CREATE TRIGGER fail_delete AFTER DELETE ON writing_projects
              BEGIN INSERT INTO fail_at_commit VALUES('missing'); END;")?;
        assert!(update_file(&paths, id, "intro", Some("New title"), Some("new content"), None, None, None).is_err());
        assert_eq!(load_file(&paths, id, "intro")?["content"], "original");
        assert_eq!(load_file(&paths, id, "intro")?["title"], "Intro");
        assert!(create_file(&paths, id, "Results", "", "new content", "manuscript", &json!({})).is_err());
        assert!(!dir.join("results.md").exists());
        assert!(delete_project(&paths, id).is_err());
        assert_eq!(load_file(&paths, id, "intro")?["content"], "original");
        assert_eq!(std::fs::read(&asset_path)?, b"fixture bytes");
        db.execute_batch("DROP TRIGGER fail_edit; DROP TRIGGER fail_delete;")?;
        drop(db);
        delete_project(&paths, id)?;
        assert!(!dir.join("intro.md").exists() && !asset_path.exists());
        assert_eq!(std::fs::read_to_string(dir.join("other.md"))?, "personal draft");
        assert_eq!(std::fs::read_to_string(dir.join("assets/other.png"))?, "personal figure");
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn interruption_recovers_only_owned_files_on_reopen() -> WResult<()> {
        // The child exits inside the mutation, bypassing Rust destructors.
        if let Ok(root) = std::env::var("LABUI_CRASH_FIXTURE") {
            let root = PathBuf::from(root);
            let paths = Paths {
                rag_db: root.join("rag.db"), manuscripts_db: root.join("manuscripts.db"),
                manuscripts_root: root.join("manuscripts"), style_dir: root.join("style"),
                skills_dir: root.join("skills"), read_only: false,
            };
            let id = std::env::var("LABUI_CRASH_PROJECT").unwrap();
            match std::env::var("LABUI_CRASH_ACTION").unwrap().as_str() {
                "update" => { update_file(&paths, &id, "intro", Some("Changed"), Some("new"), None, None, None)?; }
                "create" => { create_file(&paths, &id, "Extra", "", "draft", "blank", &json!({}))?; }
                _ => delete_project(&paths, &id)?,
            }
            panic!("missed interruption point");
        }
        for action in ["update", "create", "delete"] {
            for point in ["before", "after"] {
                let (paths, root) = fixture();
                let project = create_project(&paths, "Research", "", "", "")?;
                let id = project["id"].as_str().unwrap();
                create_file(&paths, id, "Intro", "", "old", "blank", &json!({}))?;
                let asset = create_asset(&paths, id, "pic.png", "image/png", b"image")?;
                let image = get_asset(&paths, id, asset["id"].as_str().unwrap())?.1;
                let personal = paths.project_dir("research").join("private.md");
                std::fs::write(&personal, "private")?;
                let status = std::process::Command::new(std::env::current_exe()?)
                    .args(["--exact","tests::interruption_recovers_only_owned_files_on_reopen"])
                    .env("LABUI_CRASH_FIXTURE", &root).env("LABUI_CRASH_PROJECT", id)
                    .env("LABUI_CRASH_ACTION", action).env("LABUI_TEST_MANUSCRIPT_CRASH", point)
                    .status()?;
                assert_eq!(status.code(), Some(73));
                assert!(list_projects(&Paths { read_only: true, ..paths.clone() }).is_err());
                for _ in 0..2 {
                    let deleted = point == "after" && action == "delete";
                    assert_eq!(list_projects(&paths)?.is_empty(), deleted);
                    assert_eq!(image.exists(), !deleted);
                    assert_eq!(std::fs::read_to_string(&personal)?, "private");
                    assert_eq!(paths.file_path("research", "extra").exists(), point == "after" && action == "create");
                    if !deleted {
                        let file = load_file(&paths, id, "intro")?;
                        let changed = point == "after" && action == "update";
                        assert_eq!(file["content"], if changed { "new" } else { "old" });
                        assert_eq!(file["title"], if changed { "Changed" } else { "Intro" });
                    }
                }
                if point == "before" && action != "delete" {
                    let copies = std::fs::read_dir(paths.project_dir("research"))?
                        .flatten().filter(|e| e.file_name().to_string_lossy().starts_with(".recovered_"))
                        .map(|e| std::fs::read_to_string(e.path())).collect::<Result<Vec<_>, _>>()?;
                    assert_eq!(copies, vec![if action == "create" { "draft" } else { "new" }]);
                }
                std::fs::remove_dir_all(root)?;
            }
        }
        Ok(())
    }

    #[test]
    fn autocomplete_sync_aliases_and_literal_examples() -> WResult<()> {
        let (paths, root) = fixture();
        let db = Connection::open(&paths.rag_db)?;
        db.execute_batch("DROP TABLE citation_catalog")?;
        let ro = Paths { read_only: true, ..paths.clone() };
        assert_eq!(autocomplete(&ro, "", 12)?[0]["paper_id"], "p1");
        assert_eq!(autocomplete(&ro, "c", 12)?.len(), 1);
        assert!(!catalog::has_table(&db, "citation_catalog")?);
        assert!(sync_catalog(&ro).is_err());
        assert_eq!(sync_catalog(&paths)?, 1);
        assert_eq!(sync_catalog(&paths)?, 0);
        db.execute_batch(r#"UPDATE citation_catalog SET aliases_json='["old_cai","cai2024a"]';
            INSERT INTO papers(paper_id,title,authors,year) VALUES('p2','Second','X Cai et al.',2024)"#)?;
        assert_eq!(autocomplete(&ro, "cai", 12)?.len(), 2);
        assert_eq!(autocomplete(&ro, "old_c", 12)?[0]["citation_key"], "cai2024");
        assert_eq!(sync_catalog(&paths)?, 1);
        assert_eq!(resolve_key(&ro, "cai2024b")?.unwrap()["paper_id"], "p2");
        let project = create_project(&paths, "Test", "", "", "")?;
        let id = project["id"].as_str().unwrap();
        create_file(&paths,id,"Intro","", "See @old_cai, @p1 and @cai2024. Literal `@p1`, a@p2.\n\n```\n@p2\n```","blank",&json!({}))?;
        let rows = project_citations(&ro,id)?;
        assert_eq!(rows.len(), 1);
        assert!(render_export_md(&ro,id)?.contains("See [1], [1] and [1]. Literal `@p1`, a@p2."));
        assert!(render_bibtex(&rows).contains("@article{cai2024,"));
        drop(db);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn catalog_large_batch_rolls_back_and_exports_all_rows() -> WResult<()> {
        let (paths, root) = fixture();
        let db = Connection::open(&paths.rag_db)?;
        db.execute_batch("WITH RECURSIVE ids(i) AS (VALUES(2) UNION ALL SELECT i+1 FROM ids WHERE i<1101)
            INSERT INTO papers(paper_id,title) SELECT 'p'||i,'Paper '||i FROM ids;
            CREATE TRIGGER fail_sync BEFORE INSERT ON citation_catalog WHEN new.paper_id='p5'
            BEGIN SELECT RAISE(ABORT,'fixture'); END;")?;
        assert!(sync_catalog(&paths).is_err());
        assert!(catalog_all(&paths, 12)?.is_empty());
        db.execute_batch("DROP TRIGGER fail_sync")?;
        assert_eq!(sync_catalog(&paths)?, 1101);
        assert_eq!(catalog_bibtex(&paths)?.matches("@article{").count(), 1101);
        assert_eq!(autocomplete(&paths, "", 12)?.len(), 12);
        drop(db);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn slug_validation_and_dedup() {
        assert!(validate_slug("intro").is_ok());
        assert!(validate_slug("has space").is_err());
        let taken: HashSet<String> = ["intro".to_string()].into_iter().collect();
        assert_eq!(slugify("Intro", &taken), "intro-2");
        assert_eq!(slugify("Results & discussion", &HashSet::new()), "results-discussion");
    }

    #[test]
    fn audit_reports_short_and_long_text() {
        let short = audit::audit_text("Too short.", None);
        assert_eq!(short["ok"], false);
        let prose = "However, the measured values are consistent with earlier work. \
            Thus, we treat the trend as robust within the tested range. \
            The second set of runs used the same salinity and a lower gas fraction. \
            These results suggest that the interface reorganizes slowly. \
            Moreover, the observed lifetime increases with pressure. \
            We therefore compared the two datasets at the same temperature. \
            The remaining scatter is close to the instrument resolution.";
        let report = audit::audit_text(&prose.repeat(3).as_str(), Some("results"));
        assert_eq!(report["ok"], true);
        assert!(report["summary"].as_str().unwrap().contains("words"));
        assert!(report["section"]["name"] == "results");
        assert!(report["markers"].as_array().unwrap().len() == 21);
    }

    #[test]
    fn skills_brief_reads_repo_bundle() {
        let repo_skills = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../Local_Rag/rag/skills");
        if !repo_skills.join(DEFAULT_SKILL).is_dir() {
            return; // bundle not present in a packaged build
        }
        let paths = Paths {
            rag_db: PathBuf::new(),
            manuscripts_db: PathBuf::new(),
            manuscripts_root: PathBuf::new(),
            style_dir: PathBuf::new(),
            skills_dir: repo_skills,
            read_only: true,
        };
        assert!(skills::is_installed(&paths, DEFAULT_SKILL));
        let brief = skills::build_writing_brief(&paths, Some("methods"), "draft", DEFAULT_SKILL, DEFAULT_BUDGET_CHARS, false);
        assert!(brief.contains("# Writing standard"));
        assert!(brief.chars().count() <= DEFAULT_BUDGET_CHARS + 200);
        let stats = skills::brief_stats(&paths, Some("intro"), "revise", DEFAULT_SKILL);
        assert_eq!(stats["installed"], true);
        assert!(stats["chars"].as_u64().unwrap() > 1000);
    }
}
