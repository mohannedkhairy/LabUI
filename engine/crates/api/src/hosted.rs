//! A dedicated server keeps its account binding on the same volume as its library.
use axum::{http::StatusCode, response::{IntoResponse, Response}, Json};
use rusqlite::{Connection, OptionalExtension};
use serde_json::json;
use std::path::Path;

pub fn owner(root: &Path, subject: &str, claim: bool, reserve: bool) -> anyhow::Result<&'static str> {
    let conn = Connection::open_with_flags(root.join(".subscriber.sqlite"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = conn.unchecked_transaction()?;
    if reserve || claim {
        tx.execute("DELETE FROM reservation WHERE until<=unixepoch()", [])?;
        tx.execute("INSERT OR IGNORE INTO reservation SELECT 1,?1,unixepoch()+3600 WHERE NOT EXISTS(SELECT 1 FROM owner)", [subject])?;
        if claim {
            tx.execute("INSERT OR IGNORE INTO owner SELECT 1,subject FROM reservation WHERE subject=?1", [subject])?;
        }
    }
    let saved: Option<String> = tx.query_row("SELECT subject FROM owner WHERE id=1", [], |r| r.get(0)).optional()?;
    let held: Option<String> = tx.query_row("SELECT subject FROM reservation WHERE until>unixepoch()", [], |r| r.get(0)).optional()?;
    tx.commit()?;
    Ok(match (saved.as_deref(),held.as_deref()) {
        (Some(s), _) if s == subject => "assigned",
        (Some(_), _) => "occupied",
        (None, Some(s)) if s == subject => "reserved",
        (None, Some(_)) => "occupied",
        _ => "available",
    })
}

pub fn authorize(root: &Path, subject: &str, method: &axum::http::Method, path: &str) -> Option<Response> {
    if !subject.starts_with("user_") || subject.len() > 128 ||
        !subject.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        return Some(StatusCode::FORBIDDEN.into_response());
    }
    let assignment = path == "/api/hosted/assignment";
    let status = match owner(root, subject, assignment && *method == axum::http::Method::PUT, assignment && *method == axum::http::Method::POST) {
        Ok(s) => s, Err(_) => return Some(StatusCode::SERVICE_UNAVAILABLE.into_response()),
    };
    if assignment { return Some(Json(json!({"status":status})).into_response()); }
    (status != "assigned").then(|| StatusCode::FORBIDDEN.into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_library_can_only_be_claimed_once() {
        let dir=tempfile::tempdir().unwrap();
        assert!(owner(dir.path(),"user_a",true,false).is_err());
        let conn=Connection::open(dir.path().join(".subscriber.sqlite")).unwrap();
        conn.execute_batch("CREATE TABLE owner(id INTEGER PRIMARY KEY CHECK(id=1),subject TEXT NOT NULL); CREATE TABLE reservation(id INTEGER PRIMARY KEY,subject TEXT,until INTEGER)").unwrap();
        assert_eq!(owner(dir.path(),"user_a",false,false).unwrap(),"available");
        assert_eq!(owner(dir.path(),"user_a",false,true).unwrap(),"reserved");
        assert_eq!(owner(dir.path(),"user_b",true,false).unwrap(),"occupied");
        assert_eq!(owner(dir.path(),"user_a",true,false).unwrap(),"assigned");
        assert_eq!(owner(dir.path(),"user_b",true,false).unwrap(),"occupied");
        assert_eq!(owner(dir.path(),"user_a",false,false).unwrap(),"assigned");
    }
}
