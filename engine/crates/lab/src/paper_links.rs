//! Manuscript evidence lives in the tracker, independent of the paper index.
//! An unavailable index must never erase a link or create a new rag.db.
use super::{open, row_to_json, LResult, LabError, Paths};
use labui_core::{content_revision, db::open_readonly, Config};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};

fn index(cfg: &Config) -> LResult<Option<Connection>> {
    let path = cfg.rag_db_path();
    if !path.try_exists()? {
        return Ok(None);
    }
    let conn = open_readonly(&path).map_err(|_| LabError::bad("Cannot read the paper index."))?;
    Ok(conn.table_exists(None, "papers")?.then_some(conn))
}

fn check_manuscript(conn: &Connection, ms: &str) -> LResult<()> {
    if !conn.table_exists(None, "manuscript")?
        || !conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM manuscript WHERE id=?)",
            [ms],
            |r| r.get(0),
        )?
    {
        return Err(LabError::missing("Manuscript not found."));
    }
    Ok(())
}

fn revision(id: i64, note: &str) -> String {
    content_revision(&format!("{id}:{note}"))
}

pub fn list(cfg: &Config, ms: &str) -> LResult<Value> {
    let mut paths = Paths::from_config(cfg);
    // Do not initialize or migrate an existing tracker on a GET.
    paths.read_only = true;
    let conn = open(&paths)?;
    check_manuscript(&conn, ms)?;
    if !conn.table_exists(None, "paper_links")? {
        return Ok(json!({"links": [], "total": 0}));
    }
    let mut stmt = conn.prepare(
        "SELECT id,rag_paper_id,link_type,note,created_at FROM paper_links
         WHERE manuscript_id=? ORDER BY created_at DESC,id DESC",
    )?;
    let mut rows = stmt.query([ms])?;
    let mut links = Vec::new();
    let library = index(cfg)?;
    let mut metadata = library.as_ref().map(|c| c.prepare(
        "SELECT title,authors,year,coalesce(source_pdf,'')<>'' AS has_pdf FROM papers WHERE paper_id=?"
    )).transpose()?;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get("id")?;
        let paper: String = row.get("rag_paper_id")?;
        let note: String = row.get("note")?;
        let record = match metadata.as_mut() {
            Some(stmt) => stmt.query_row([&paper], row_to_json).optional()?,
            None => None,
        };
        let available = record.is_some();
        let info = record.unwrap_or_default();
        links.push(json!({
            "id": id, "rag_paper_id": paper, "note": note,
            "link_type": row.get::<_, String>("link_type")?,
            "created_at": row.get::<_, String>("created_at")?,
            "title": info["title"].as_str().filter(|s| !s.is_empty()).unwrap_or(&paper),
            "authors": info["authors"].as_str().unwrap_or_default(), "year": info["year"],
            "available": available, "has_pdf": info["has_pdf"] == 1,
            "revision": revision(id, &note),
        }));
    }
    Ok(json!({"total":links.len(),"links":links}))
}

fn writer(cfg: &Config) -> LResult<Connection> {
    if !cfg.allow_writes {
        return Err(LabError::conflict("This library is read-only."));
    }
    open(&Paths::from_config(cfg))
}

fn stale() -> LabError {
    LabError::conflict("This link changed elsewhere. Reload the links before trying again.")
}

pub fn save(
    cfg: &Config,
    ms: &str,
    paper: &str,
    kind: &str,
    note: Option<&str>,
    base: Option<&str>,
) -> LResult<Value> {
    if !matches!(
        kind,
        "cites" | "supports" | "contrasts" | "background" | "extends" | "related"
    ) {
        return Err(LabError::bad("Choose a valid paper relationship."));
    }
    let mut conn = writer(cfg)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    check_manuscript(&tx, ms)?;
    let library = index(cfg)?.ok_or_else(|| LabError::missing("No paper index is available."))?;
    if !library.query_row(
        "SELECT EXISTS(SELECT 1 FROM papers WHERE paper_id=?)",
        [paper],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(LabError::missing("Paper not found in the current index."));
    }
    let existing = tx.query_row(
        "SELECT id,note FROM paper_links WHERE manuscript_id=? AND rag_paper_id=? AND link_type=?",
        [ms,paper,kind], |r| Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?))
    ).optional()?;
    if let Some((id, old)) = existing {
        if base.is_some_and(|v| v != revision(id, &old)) {
            return Err(stale());
        }
        // An ordinary Link click is idempotent. Only explicit note edits replace text.
        if let Some(text) = note {
            tx.execute(
                "UPDATE paper_links SET note=? WHERE id=?",
                rusqlite::params![text, id],
            )?;
        }
    } else {
        if base.is_some() {
            return Err(stale());
        }
        tx.execute(
            "INSERT INTO paper_links(manuscript_id,rag_paper_id,link_type,note) VALUES (?,?,?,?)",
            [ms, paper, kind, note.unwrap_or_default()],
        )?;
    }
    tx.commit()?;
    Ok(json!({"success":true,"message":"Paper link created"}))
}

pub fn remove(cfg: &Config, id: i64, ms: Option<&str>, base: Option<&str>) -> LResult<Value> {
    let mut conn = writer(cfg)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let note = tx
        .query_row(
            "SELECT note FROM paper_links WHERE id=?1 AND (?2 IS NULL OR manuscript_id=?2)",
            rusqlite::params![id, ms],
            |r| r.get::<_, String>(0),
        )
        .optional()?
        .ok_or_else(|| LabError::missing("Link not found."))?;
    if base.is_some_and(|v| v != revision(id, &note)) {
        return Err(stale());
    }
    tx.execute("DELETE FROM paper_links WHERE id=?", [id])?;
    tx.commit()?;
    Ok(json!({"ok":true}))
}
