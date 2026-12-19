//! SQLite access with statically linked sqlite-vec.
//!
//! The vec0 extension is registered once per process via sqlite3_auto_extension
//! (the documented static-linking pattern), so every connection — including
//! read-only ones — can query chunks_vec without load_extension.

use std::ffi::{c_char, c_int};
use std::path::Path;
use std::sync::Once;

use anyhow::{Context, Result};
use rusqlite::Connection;

extern "C" {
    fn sqlite3_vec_init(
        db: *mut rusqlite::ffi::sqlite3,
        pz_err_msg: *mut *mut c_char,
        p_api: *const rusqlite::ffi::sqlite3_api_routines,
    ) -> c_int;
}

static VEC_INIT: Once = Once::new();

pub fn init_vec() {
    VEC_INIT.call_once(|| unsafe {
        // rusqlite 0.37 types sqlite3_auto_extension with the real
        // extension-entry signature, so the init fn passes directly.
        let rc = rusqlite::ffi::sqlite3_auto_extension(Some(sqlite3_vec_init));
        assert_eq!(rc, rusqlite::ffi::SQLITE_OK, "sqlite3_auto_extension failed");
    });
}

/// Open a LabUI database read-only. Fails explicitly when the file is missing
/// (never creates an empty DB — the lesson from the linking.py path bug).
pub fn open_readonly(path: &Path) -> Result<Connection> {
    init_vec();
    anyhow::ensure!(path.exists(), "database not found: {}", path.display());
    let conn = Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .with_context(|| format!("open read-only {}", path.display()))?;
    conn.execute_batch("PRAGMA query_only = ON;")?;
    Ok(conn)
}

/// Open read-write (engine-owned databases only; take the advisory lock first).
pub fn open_rw(path: &Path) -> Result<Connection> {
    init_vec();
    let conn = Connection::open(path).with_context(|| format!("open {}", path.display()))?;
    conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")?;
    Ok(conn)
}

/// vec0 version string, for /api/ready diagnostics.
pub fn vec_version(conn: &Connection) -> Result<String> {
    Ok(conn.query_row("SELECT vec_version()", [], |r| r.get(0))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vec0_available_in_memory() {
        init_vec();
        let conn = Connection::open_in_memory().unwrap();
        let v: String = conn
            .query_row("SELECT vec_version()", [], |r| r.get(0))
            .unwrap();
        assert!(v.starts_with("v0.1"), "unexpected vec version {v}");
        conn.execute_batch(
            "CREATE VIRTUAL TABLE t USING vec0(embedding float[4]);
             INSERT INTO t(rowid, embedding) VALUES (1, '[1,0,0,0]'), (2, '[0,1,0,0]');",
        )
        .unwrap();
        let mut stmt = conn
            .prepare("SELECT rowid FROM t WHERE embedding MATCH '[1,0,0,0]' AND k = 1")
            .unwrap();
        let id: i64 = stmt.query_row([], |r| r.get(0)).unwrap();
        assert_eq!(id, 1);
    }

    #[test]
    fn missing_db_fails_without_creating() {
        let path = std::env::temp_dir().join("labui-core-missing-xyz.db");
        let _ = std::fs::remove_file(&path);
        assert!(open_readonly(&path).is_err());
        assert!(!path.exists());
    }
}
