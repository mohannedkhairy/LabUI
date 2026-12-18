//! Pair a durable undo manifest with a marker in the registry transaction.
//! SQLite's immediate writer lock serializes manifest creation and replay.
//! Never infer ownership from a filename glob in a user's manuscript folder.
use super::*;
use rusqlite::{Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;

#[derive(Serialize, Deserialize)]
struct Manifest {
    id: String,
    files: Vec<Entry>,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    project: String,
    name: String,
    asset: bool,
    digest: String,
    action: Action,
}

#[derive(Serialize, Deserialize)]
enum Action {
    Delete,
    Create,
    Replace(String),
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn journal(paths: &Paths) -> PathBuf {
    paths.manuscripts_db.with_extension("db.pending.json")
}

fn conflict() -> WError {
    WError { conflict: true, ..WError::bad("Manuscript recovery needs attention. Preserve the manuscript folder and the pending JSON beside manuscripts.db. A file changed outside the interrupted operation.") }
}

impl Entry {
    fn new(paths: &Paths, path: &Path, digest: String, action: Action) -> WResult<Self> {
        let relative = path.strip_prefix(&paths.manuscripts_root).map_err(|_| conflict())?;
        let parts: Vec<_> = relative.iter().map(|v| v.to_str().unwrap_or("")).collect();
        let (project, name, asset) = match parts.as_slice() {
            [p, n] => (*p, *n, false),
            [p, "assets", n] => (*p, *n, true),
            _ => return Err(conflict()),
        };
        let entry = Self { project: project.into(), name: name.into(), asset, digest, action };
        if entry.path(paths)? != path { return Err(conflict()); }
        Ok(entry)
    }

    fn path(&self, paths: &Paths) -> WResult<PathBuf> {
        validate_disk_name(&self.project)?;
        let (stem, ext) = self.name.rsplit_once('.').ok_or_else(conflict)?;
        validate_disk_name(stem)?;
        if self.asset {
            if !stem.starts_with("asset_") || !matches!(ext, "png"|"jpg"|"webp"|"gif"|"svg") { return Err(conflict()); }
        } else if ext != "md" { return Err(conflict()); }
        let dir = paths.project_dir(&self.project);
        let path = if self.asset {dir.join("assets").join(&self.name)} else {dir.join(&self.name)};
        if paths.manuscripts_root.is_symlink() || dir.is_symlink() || path.parent().is_some_and(Path::is_symlink) || path.is_symlink() {
            return Err(conflict());
        }
        Ok(path)
    }

    fn backup(&self, path: &Path, id: &str) -> PathBuf {
        path.with_file_name(format!(".pending_delete_{id}.{}", self.name))
    }

    fn reconcile(&self, paths: &Paths, id: &str, committed: bool) -> WResult<()> {
        let path = self.path(paths)?;
        match &self.action {
            Action::Delete => {
                let backup = self.backup(&path, id);
                if backup.is_symlink() { return Err(conflict()); }
                if !backup.try_exists()? {
                    if !committed && !path.try_exists()? { return Err(conflict()); }
                    return Ok(());
                }
                if digest(&fs::read(&backup)?) != self.digest { return Err(conflict()); }
                if committed { fs::remove_file(backup)?; }
                else if path.try_exists()? { return Err(conflict()); }
                else {fs::rename(backup, path)?; }
            }
            _ if committed => (),
            Action::Replace(previous) => {
                let current = fs::read(&path)?;
                if current != previous.as_bytes() {
                    if digest(&current) != self.digest { return Err(conflict()); }
                    // Keep the author's attempted edit even when SQLite
                    // rolled back. A second interruption here is replayable.
                    let copy = path.with_file_name(format!(".recovered_{id}.{}", self.name));
                    if copy.is_symlink() { return Err(conflict()); }
                    if !copy.try_exists()? {
                        labui_core::write_document(&copy, &current, true)?;
                    } else if fs::read(&copy)? != current {
                        return Err(conflict());
                    }
                    labui_core::write_document(&path, previous.as_bytes(), false)?;
                }
            }
            Action::Create if path.try_exists()? => {
                if digest(&fs::read(&path)?) != self.digest { return Err(conflict()); }
                // Preserve the only copy of an interrupted new document.
                let copy = path.with_file_name(format!(".recovered_{id}.{}", self.name));
                if copy.is_symlink() || copy.try_exists()? { return Err(conflict()); }
                fs::rename(path, copy)?;
            }
            Action::Create => (),
        }
        Ok(())
    }
}

fn reconcile_locked(paths: &Paths, db: &Connection) -> WResult<()> {
    let file = journal(paths);
    if file.is_symlink() { return Err(conflict()); }
    if !file.try_exists()? { return Ok(()); }
    let manifest: Manifest = serde_json::from_slice(&fs::read(&file)?)?;
    if manifest.id.len() != 32 || !manifest.id.bytes().all(|b| b.is_ascii_hexdigit()) { return Err(conflict()); }
    let committed: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM writing_commit WHERE id=?)", [&manifest.id], |r| r.get(0))?;
    for entry in &manifest.files {entry.reconcile(paths, &manifest.id, committed)?; }
    fs::remove_file(file)?;
    Ok(())
}

pub(super) fn recover(paths: &Paths, db: &Connection) -> WResult<()> {
    if !journal(paths).try_exists()? && !journal(paths).is_symlink() { return Ok(()); }
    if paths.read_only { return Err(WError::bad("Interrupted manuscript operation. Open this library in writable mode to recover it.")); }
    let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    reconcile_locked(paths, &tx)?;
    tx.commit()?;
    Ok(())
}

pub(super) fn begin<'a>(paths: &Paths, db: &'a Connection) -> WResult<Transaction<'a>> {
    if paths.read_only { return Err(WError::bad("Read-only library")); }
    let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    reconcile_locked(paths, &tx)?;
    Ok(tx)
}

fn apply(
    paths: &Paths,
    db: &Connection,
    tx: Transaction<'_>,
    files: Vec<Entry>,
    data: Option<&[u8]>,
) -> WResult<()> {
    let id = format!("{:032x}", rand::random::<u128>());
    let manifest = Manifest { id, files };
    tx.execute("INSERT OR REPLACE INTO writing_commit(slot, id) VALUES (1, ?)", [&manifest.id])?;
    labui_core::write_document(&journal(paths), &serde_json::to_vec(&manifest)?, true)?;
    let result=(||->WResult<()> {
        for entry in &manifest.files {
            let path = entry.path(paths)?;
            match &entry.action {
                Action::Delete => {
                    let backup = entry.backup(&path, &manifest.id);
                    if backup.is_symlink() || backup.try_exists()? { return Err(conflict()); }
                    fs::rename(path, backup)?;
                }
                Action::Replace(old) => {
                    if fs::read(&path)? != old.as_bytes() { return Err(conflict()); }
                    labui_core::write_document(&path, data.unwrap(), false)?;
                }
                Action::Create => labui_core::write_document(&path, data.unwrap(), true)?,
            }
        }
        #[cfg(test)]
        crash_at("before");
        tx.commit()?;
        #[cfg(test)]
        crash_at("after");
        Ok(())
    })();
    recover(paths, db)?;
    result
}

pub(super) fn delete(
    paths: &Paths,
    db: &Connection,
    tx: Transaction<'_>,
    files: Vec<PathBuf>,
) -> WResult<()> {
    let mut entries = Vec::new();
    for path in files {
        let mut entry = Entry::new(paths, &path, String::new(), Action::Delete)?;
        if !path.try_exists()? {continue; }
        if !path.is_file() { return Err(conflict()); }
        entry.digest = digest(&fs::read(&path)?);
        entries.push(entry);
    }
    apply(paths, db, tx, entries, None)
}

pub(super) fn write(
    paths: &Paths,
    db: &Connection,
    tx: Transaction<'_>,
    path: &Path,
    data: &[u8],
    previous: Option<&str>,
) -> WResult<()> {
    let action = match previous {
        Some(old) => Action::Replace(old.into()),
        None if path.try_exists()? => return Err(WError::bad("A file already exists at this location.")),
        None => Action::Create,
    };
    let entry = Entry::new(paths, path, digest(data), action)?;
    apply(paths, db, tx, vec![entry], Some(data))
}

#[cfg(test)]
fn crash_at(point: &str) {
    if std::env::var("LABUI_TEST_MANUSCRIPT_CRASH").as_deref() == Ok(point) {std::process::exit(73); }
}
