//! labui-core: config, data-dir resolution, SQLite access (FTS5 + statically
//! linked sqlite-vec), and the single-writer advisory lock.
//!
//! Compatibility rule (see docs/DESKTOP_APP_PLAN.md §2): schemas, file layout,
//! and env-var names match the Python engine exactly. Existing libraries open
//! unchanged.

pub mod config;
pub mod db;
pub mod lock;
pub mod ort_env;
pub mod model_settings;

pub use config::Config;

pub fn content_revision(text: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

/// Keep the previous document intact until the replacement has been flushed.
pub fn write_document(path: &std::path::Path, bytes: &[u8], create_only: bool) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind, Write};
    let parent = path.parent().ok_or_else(|| Error::new(ErrorKind::InvalidInput, "No document directory"))?;
    if path.is_symlink() {
        return Err(Error::new(ErrorKind::InvalidInput, "Refusing to replace a linked document"));
    }
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    if create_only {
        tmp.persist_noclobber(path).map_err(|err| err.error)?;
    } else {
        tmp.persist(path).map_err(|err| err.error)?;
    }
    Ok(())
}
