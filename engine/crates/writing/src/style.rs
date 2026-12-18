//! Writing samples share the original UTF-8 file layout. A bank is derived
//! from current samples, so reads never create a cache in the user's library.
mod bank;

use std::{collections::BTreeSet, fs, path::PathBuf, sync::Mutex};
use labui_core::{content_revision, write_document};
use serde_json::{json, Value};
use crate::{Paths, WError, WResult, MAX_FILE_BYTES};

const HIDDEN: &str = ".phrasebank-hidden.json";
// The engine holds the library writer lock. Serialize read-modify-write
// operations between windows of the same engine as well.
static WRITER: Mutex<()> = Mutex::new(());

struct Sample {
    path: PathBuf,
    id: String,
    title: String,
    modified: f64,
}

fn check_root(paths: &Paths) -> WResult<()> {
    if paths.style_dir.is_symlink() {
        return Err(WError::bad("The writing samples directory is a symbolic link."));
    }
    Ok(())
}

fn start_write(paths: &Paths) -> WResult<std::sync::MutexGuard<'static, ()>> {
    if paths.read_only { return Err(WError::bad("This library is read-only.")); }
    let guard = WRITER.lock().map_err(|_| WError::bad("Reopen the library to resume writing."))?;
    check_root(paths)?;
    Ok(guard)
}

fn files(paths: &Paths) -> WResult<Vec<Sample>> {
    check_root(paths)?;
    let mut samples = Vec::new();
    if !paths.style_dir.try_exists()? { return Ok(samples); }
    for entry in fs::read_dir(&paths.style_dir)? {
        let entry = entry?;
        let path = entry.path();
        if !entry.file_type()?.is_file() { continue; }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else { continue };
        let Some((stem, ext)) = name.rsplit_once('.') else { continue };
        if name.starts_with('.') || !matches!(ext.to_ascii_lowercase().as_str(),"md"|"txt") { continue; }
        let modified = entry.metadata()?.modified()?.duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default().as_secs_f64();
        // Only plain stems use the legacy route. Names containing periods
        // reserve the filename namespace for ambiguous and reserved stems.
        let id = if stem.contains('.') || stem == "phrasebank" ||
            (ext.eq_ignore_ascii_case("txt") && paths.style_dir.join(format!("{stem}.md")).exists()) {
            name
        } else { stem };
        samples.push(Sample { id:id.into(), title:stem.into(), modified, path });
    }
    samples.sort_by(|a,b| a.path.cmp(&b.path));
    let mut ids = BTreeSet::new();
    for s in &mut samples {
        if !ids.insert(s.id.clone()) {
            s.id = s.path.file_name().unwrap().to_string_lossy().into_owned();
        }
    }
    Ok(samples)
}

fn read(sample: &Sample) -> WResult<String> {
    let meta = fs::symlink_metadata(&sample.path)?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES as u64 {
        return Err(WError::bad(format!("Check sample {}. Expected a UTF-8 file up to 2 MB.",sample.title)));
    }
    Ok(fs::read_to_string(&sample.path)?)
}

fn find(paths: &Paths, id: &str) -> WResult<Sample> {
    files(paths)?.into_iter().find(|s| s.id == id).ok_or_else(|| WError::missing("Sample not found."))
}

pub fn list(paths: &Paths) -> WResult<Value> {
    let mut rows = files(paths)?;
    rows.sort_by(|a,b| b.modified.total_cmp(&a.modified));
    let mut out = Vec::new();
    for s in rows {
        let text = read(&s)?;
        out.push(json!({"id":s.id,"title":s.title,"modified":s.modified,"chars":text.chars().count(),
            "preview":text.chars().take(200).collect::<String>().replace('\n'," ")}));
    }
    Ok(Value::Array(out))
}

pub fn get(paths: &Paths, id: &str) -> WResult<Value> {
    let sample = find(paths,id)?;
    let text = read(&sample)?;
    Ok(json!({"id":id,"title":sample.title,"content":text,"revision":content_revision(&text)}))
}

pub fn add(paths: &Paths, title: &str, content: &str) -> WResult<Value> {
    let _guard = start_write(paths)?;
    let content = content.trim();
    if content.is_empty() || content.contains('\0') || content.len() > MAX_FILE_BYTES {
        return Err(WError::bad("Enter a writing sample up to 2 MB."));
    }
    let safe: String = title.chars().take(60)
        .map(|c| if c.is_alphanumeric() || c == '-' {c} else {'_'}).collect();
    let stem = match safe.trim_matches('_') {
        "" => "sample", "phrasebank" => "phrasebank_sample", s => s,
    };
    fs::create_dir_all(&paths.style_dir)?;
    let existing: BTreeSet<_> = files(paths)?.iter().map(|s| s.title.to_lowercase()).collect();
    for n in 1.. {
        let id = if n==1 {stem.to_owned()} else {format!("{stem}_{n}")};
        if existing.contains(&id.to_lowercase()) { continue; }
        let path = paths.style_dir.join(format!("{id}.md"));
        if path.is_symlink() || path.try_exists()? { continue; }
        match write_document(&path,content.as_bytes(),true) {
            Ok(()) => return Ok(json!({"id":id,"chars":content.chars().count()})),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    unreachable!()
}

pub fn remove(paths: &Paths, id: &str, revision: &str) -> WResult<Value> {
    let _guard = start_write(paths)?;
    let sample = find(paths,id)?;
    if content_revision(&read(&sample)?) != revision {
        return Err(WError { conflict:true, ..WError::bad("The sample changed. Reopen it before deleting.") });
    }
    fs::remove_file(sample.path)?;
    Ok(json!({"ok":true}))
}

fn valid_id(id: &str) -> bool {
    id.len()==12 && id.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn hidden(paths: &Paths) -> WResult<BTreeSet<String>> {
    check_root(paths)?;
    let path = paths.style_dir.join(HIDDEN);
    if path.is_symlink() { return Err(WError::bad("Linked phrase preferences cannot be used.")); }
    if !path.try_exists()? { return Ok(BTreeSet::new()); }
    let ids: BTreeSet<String> = serde_json::from_slice(&fs::read(path)?)?;
    if !ids.iter().all(|s| valid_id(s)) { return Err(WError::bad("Invalid hidden phrase list.")); }
    Ok(ids)
}

pub fn set_hidden(paths: &Paths, ids: &[String], hide: bool) -> WResult<Value> {
    let _guard = start_write(paths)?;
    let mut saved = hidden(paths)?;
    if !hide && ids == ["all"] {
        saved.clear();
    } else {
        if ids.is_empty() || !ids.iter().all(|s| valid_id(s)) { return Err(WError::bad("Invalid phrase ID.")); }
        for id in ids {
            if hide { saved.insert(id.clone()); } else { saved.remove(id); }
        }
    }
    let bank = bank::build(paths,&saved)?;
    fs::create_dir_all(&paths.style_dir)?;
    write_document(&paths.style_dir.join(HIDDEN),&serde_json::to_vec(&saved)?,false)?;
    Ok(json!({"hidden_total":saved.len(),"bank":bank}))
}

pub fn phrasebank(paths: &Paths) -> WResult<Value> {
    bank::build(paths,&hidden(paths)?)
}

pub fn prompt_samples(paths: &Paths) -> WResult<String> {
    let mut rows = files(paths)?;
    rows.sort_by(|a,b| b.modified.total_cmp(&a.modified));
    let mut text = String::new();
    let mut left = 12_000;
    for row in rows {
        let sample = read(&row)?;
        if sample.trim().is_empty() { continue; }
        let block = format!("--- sample: {} ---\n{}\n\n", row.title, sample.trim());
        let chunk: String = block.chars().take(left).collect();
        left -= chunk.chars().count();
        text.push_str(&chunk);
        if left == 0 { break; }
    }
    if text.is_empty() { return Err(WError::bad("Add a writing sample before using your style.")); }
    Ok(text)
}
