//! Single-writer advisory lock for a data dir.
//!
//! Desktop and server modes must never run against the same live data dir
//! simultaneously (plan §1). The lock is an OS flock on `<data_dir>/.labui.lock`
//! held for the process lifetime; a second engine fails fast with a clear
//! message instead of corrupting state.

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use fs2::FileExt;

pub struct DataLock {
    _file: File,
    pub path: PathBuf,
}

pub fn acquire(data_dir: &Path) -> Result<DataLock> {
    std::fs::create_dir_all(data_dir)
        .with_context(|| format!("create data dir {}", data_dir.display()))?;
    let path = data_dir.join(".labui.lock");
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&path)
        .with_context(|| format!("open lock {}", path.display()))?;
    file.try_lock_exclusive().map_err(|_| {
        anyhow::anyhow!(
            "data dir {} is locked by another LabUI engine (desktop app or server mode). \
             Stop the other instance first — two writers on one library are not supported.",
            data_dir.display()
        )
    })?;
    Ok(DataLock { _file: file, path })
}

/// Read-only inspection (spikes, parity harness) does not take the lock but
/// must report if one is held.
pub fn is_locked(data_dir: &Path) -> bool {
    let path = data_dir.join(".labui.lock");
    let Ok(file) = File::open(&path) else {
        return false;
    };
    match file.try_lock_exclusive() {
        Ok(_) => {
            let _ = file.unlock();
            false
        }
        Err(_) => true,
    }
}

#[allow(dead_code)]
fn _assert_send() {
    fn check<T: Send>() {}
    check::<DataLock>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_acquire_fails() {
        let dir = std::env::temp_dir().join(format!("labui-lock-test-{}", std::process::id()));
        let _a = acquire(&dir).unwrap();
        assert!(is_locked(&dir));
        let err = acquire(&dir).err().expect("second acquire must fail");
        assert!(err.to_string().contains("locked"));
        drop(_a);
        assert!(!is_locked(&dir));
        std::fs::remove_dir_all(&dir).ok();
    }
}