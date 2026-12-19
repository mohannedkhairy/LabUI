//! One ONNX Runtime environment per process.
//!
//! Both the document layout model and the OCR/embedding sessions must share
//! the same environment: ONNX Runtime refuses a second initialization.
//!
//! ONNX Runtime is loaded dynamically (the `load-dynamic` ort feature) so the
//! engine can be built for every desktop target without target-specific
//! prebuilt static archives. Desktop launches set `ORT_DYLIB_PATH` to the
//! bundled shared library; standalone/headless runs may set it explicitly or
//! place it beside the engine binary or in `onnxruntime/` under the repo's
//! staged `desktop/binaries`.

use anyhow::{Context, Result};
use std::path::PathBuf;
use std::sync::Mutex;

static ENV: Mutex<Option<ort::environment::Environment>> = Mutex::new(None);

fn runtime_filename() -> &'static str {
    if cfg!(target_os = "windows") {
        "onnxruntime.dll"
    } else if cfg!(target_os = "macos") {
        "libonnxruntime.dylib"
    } else {
        "libonnxruntime.so"
    }
}

fn existing_file(path: PathBuf) -> Option<PathBuf> {
    path.is_file().then_some(path)
}

fn runtime_library_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("ORT_DYLIB_PATH") {
        let path = PathBuf::from(path);
        if !path.as_os_str().is_empty() {
            return Some(path);
        }
    }
    let name = runtime_filename();
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let mut candidates = vec![dir.join(name), dir.join("onnxruntime").join(name)];
    if cfg!(target_os = "macos") {
        candidates.push(dir.join("../Resources/onnxruntime").join(name));
    }
    // Development builds: stage the runtime under desktop/binaries/onnxruntime.
    if let Ok(project) = std::env::current_dir() {
        candidates.push(project.join("desktop/binaries/onnxruntime").join(name));
    }
    for ancestor in dir.ancestors().take(7) {
        candidates.push(ancestor.join("desktop/binaries/onnxruntime").join(name));
    }
    candidates.into_iter().find_map(existing_file)
}

pub fn shared() -> Result<ort::environment::Environment> {
    let mut slot = ENV.lock().map_err(|_| anyhow::anyhow!("ONNX Runtime environment lock poisoned"))?;
    if let Some(env) = slot.as_ref() {
        return Ok(env.clone());
    }
    let builder = match runtime_library_path() {
        Some(path) => ort::init_from(&path)
            .with_context(|| format!("load ONNX Runtime from {}", path.display()))?,
        None => ort::init(),
    };
    let env = builder.build().context("create ONNX Runtime environment")?;
    *slot = Some(env.clone());
    Ok(env)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_filename_matches_the_platform() {
        let name = runtime_filename();
        if cfg!(target_os = "windows") {
            assert_eq!(name, "onnxruntime.dll");
        } else if cfg!(target_os = "macos") {
            assert_eq!(name, "libonnxruntime.dylib");
        } else {
            assert_eq!(name, "libonnxruntime.so");
        }
    }

    #[test]
    fn existing_file_requires_a_regular_file() {
        let dir = tempfile::tempdir().unwrap();
        assert!(existing_file(dir.path().join("missing")).is_none());
        let file = dir.path().join("runtime");
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(existing_file(file.clone()), Some(file));
    }
}
