//! LabUI native backend: a local SQLite library of PDFs.
//!
//! Each imported PDF is recorded even when extraction fails, with the real error
//! stored in `papers.error`, so failures stay visible in the UI.

use rusqlite::{params, Connection};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{Manager, State};

pub struct Db(pub Mutex<Connection>);

#[derive(Serialize)]
pub struct Paper {
    pub id: i64,
    pub title: String,
    pub file_name: String,
    pub path: String,
    pub pages: i64,
    pub text_chars: i64,
    pub status: String,
    pub error: Option<String>,
    pub added_at: String,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS papers (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    title       TEXT NOT NULL,
    file_name   TEXT NOT NULL,
    path        TEXT NOT NULL UNIQUE,
    pages       INTEGER NOT NULL DEFAULT 0,
    text_chars  INTEGER NOT NULL DEFAULT 0,
    status      TEXT NOT NULL,
    error       TEXT,
    added_at    TEXT NOT NULL DEFAULT (datetime('now'))
);";

fn row_to_paper(row: &rusqlite::Row) -> rusqlite::Result<Paper> {
    Ok(Paper {
        id: row.get(0)?,
        title: row.get(1)?,
        file_name: row.get(2)?,
        path: row.get(3)?,
        pages: row.get(4)?,
        text_chars: row.get(5)?,
        status: row.get(6)?,
        error: row.get(7)?,
        added_at: row.get(8)?,
    })
}

const SELECT_COLS: &str =
    "id, title, file_name, path, pages, text_chars, status, error, added_at";

/// Extracts (page_count, full_text), page by page. A page that fails to decode is
/// skipped and counted, so one bad font does not discard the whole document. A
/// panic inside the parser becomes an error message instead of crashing the app.
fn extract_pdf(path: &Path) -> Result<(i64, String), String> {
    let owned: PathBuf = path.to_path_buf();
    match std::panic::catch_unwind(move || -> Result<(i64, String), String> {
        let doc = lopdf::Document::load(&owned).map_err(|e| format!("cannot open PDF: {e}"))?;
        let page_numbers: Vec<u32> = doc.get_pages().keys().cloned().collect();
        let mut text = String::new();
        let mut first_error: Option<String> = None;
        for n in &page_numbers {
            match doc.extract_text(&[*n]) {
                Ok(t) => {
                    text.push_str(&t);
                    text.push('\n');
                }
                Err(e) => {
                    first_error.get_or_insert_with(|| format!("page {n}: {e}"));
                }
            }
        }
        if text.trim().is_empty() {
            if let Some(e) = first_error {
                return Err(format!("no readable text ({e})"));
            }
        }
        Ok((page_numbers.len() as i64, text))
    }) {
        Ok(result) => result,
        Err(_) => Err("PDF parser panicked on this file".to_string()),
    }
}

/// First plausible title line from the extracted text, else the file stem.
fn guess_title(text: &str, path: &Path) -> String {
    text.lines()
        .map(str::trim)
        .find(|l| {
            let n = l.chars().count();
            (12..=200).contains(&n) && !l.contains("http") && !l.contains("doi")
        })
        .map(str::to_string)
        .unwrap_or_else(|| {
            path.file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Untitled".to_string())
        })
}

#[tauri::command]
fn list_papers(db: State<Db>) -> Result<Vec<Paper>, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare(&format!("SELECT {SELECT_COLS} FROM papers ORDER BY id DESC"))
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], row_to_paper)
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

/// Imports PDFs by path. Returns the rows added in this call (ok or error).
/// Files already in the library are skipped.
#[tauri::command]
fn import_pdfs(db: State<Db>, paths: Vec<String>) -> Result<Vec<Paper>, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    let mut added = Vec::new();
    for raw in paths {
        let path = PathBuf::from(&raw);
        let is_pdf = path
            .extension()
            .map(|e| e.eq_ignore_ascii_case("pdf"))
            .unwrap_or(false);
        if !is_pdf {
            continue;
        }
        let already: i64 = conn
            .query_row("SELECT COUNT(*) FROM papers WHERE path = ?1", params![raw], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if already > 0 {
            continue;
        }
        let file_name = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (status, error, pages, text_chars, title) = match extract_pdf(&path) {
            Ok((pages, text)) => {
                let chars = text.chars().count() as i64;
                // Pages present but no extractable text usually means a scanned PDF.
                let status = if chars == 0 { "no_text" } else { "ok" };
                (
                    status.to_string(),
                    None,
                    pages,
                    chars,
                    guess_title(&text, &path),
                )
            }
            Err(reason) => (
                "error".to_string(),
                Some(reason),
                0,
                0,
                guess_title("", &path),
            ),
        };
        conn.execute(
            "INSERT INTO papers (title, file_name, path, pages, text_chars, status, error)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![title, file_name, raw, pages, text_chars, status, error],
        )
        .map_err(|e| e.to_string())?;
        let id = conn.last_insert_rowid();
        let paper = conn
            .query_row(
                &format!("SELECT {SELECT_COLS} FROM papers WHERE id = ?1"),
                params![id],
                row_to_paper,
            )
            .map_err(|e| e.to_string())?;
        added.push(paper);
    }
    Ok(added)
}

#[tauri::command]
fn delete_paper(db: State<Db>, id: i64) -> Result<(), String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    conn.execute("DELETE FROM papers WHERE id = ?1", params![id])
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            let conn = Connection::open(dir.join("labui.db"))?;
            conn.execute_batch(SCHEMA)?;
            app.manage(Db(Mutex::new(conn)));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![list_papers, import_pdfs, delete_paper])
        .run(tauri::generate_context!())
        .expect("error while running LabUI");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run with: LABUI_TEST_PDFS="a.pdf:b.pdf" cargo test -- --nocapture
    #[test]
    fn extracts_sample_pdfs() {
        let Ok(list) = std::env::var("LABUI_TEST_PDFS") else { return };
        for p in list.split(':').filter(|s| !s.is_empty()) {
            match extract_pdf(Path::new(p)) {
                Ok((pages, text)) => {
                    let title = guess_title(&text, Path::new(p));
                    println!("OK {pages} pages, {} chars, title={title:?}", text.chars().count());
                }
                Err(e) => println!("ERR {p}: {e}"),
            }
        }
    }
}
