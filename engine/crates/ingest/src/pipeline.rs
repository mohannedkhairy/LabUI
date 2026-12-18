//! Orchestration: parse → sections → chunks → remote embed → index, plus the
//! papers-dir scan and shared ingest status (API contract of rag_routes).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use labui_core::Config;
use serde_json::{json, Value};

use crate::{chunk, garbled, index, layout, ocr, pdf, sections};

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct IngestState {
    pub running: bool,
    pub operation: String,
    pub stopping: bool,
    pub retry_files: Vec<String>,
    pub message: String,
    pub indexed: usize,
    pub skipped: usize,
    pub failed: usize,
    pub total_papers: usize,
    pub total: usize,
    pub completed: usize,
    pub stage: String,
    pub current_file: Option<String>,
    pub last_check: Option<f64>,
    pub last_returncode: Option<i32>,
    pub new_count: usize,
    pub files: Vec<FileState>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct FileState {
    pub filename: String,
    pub status: String,
    pub error: Option<String>,
}

pub type SharedState = Arc<Mutex<IngestState>>;

pub fn new_state() -> SharedState {
    Arc::new(Mutex::new(IngestState::default()))
}

pub fn papers_dir(cfg: &Config) -> PathBuf {
    let p = cfg.setting("RAG_PAPERS_DIR", "");
    if !p.is_empty() {
        return PathBuf::from(p);
    }
    cfg.data_dir.join("papers")
}

/// paper_id slug parity with parse_pdfs._slug.
pub fn slug(path: &Path) -> String {
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let re = fancy_regex::Regex::new(r"[^\w\-]").unwrap();
    let name = re.replace_all(&stem, "_");
    let re2 = fancy_regex::Regex::new(r"_+").unwrap();
    let name = re2.replace_all(&name, "_");
    name.trim_matches('_').chars().take(120).collect()
}

pub struct ParsedPaper {
    pub value: Value,
    pub sections: Vec<chunk::Section>,
}

/// Parse one PDF into the parsed-paper shape (title/authors/year/sections).
pub fn parse_pdf(
    path: &Path,
    model: &mut layout::LayoutModel,
    ocr_engine: Option<&ocr::OcrEngine>,
) -> Result<ParsedPaper> {
    parse_with_mode(path, model, ocr_engine, false)
}

/// Repairs must actually read the rendered pages. A broken OCR model
/// must never silently replace the old passages with embedded glyphs.
pub fn reocr_pdf(path: &Path, model: &mut layout::LayoutModel, engine: &ocr::OcrEngine) -> Result<ParsedPaper> {
    parse_with_mode(path, model, Some(engine), true)
}

fn parse_with_mode(path: &Path, model: &mut layout::LayoutModel, ocr_engine: Option<&ocr::OcrEngine>, force: bool) -> Result<ParsedPaper> {
    let doc = pdf::PdfDoc::open(path)?;
    let raw_lines = doc.text_lines()?;
    // Title/author/year verification is grounded in the embedded text layer,
    // like PyMuPDF in the Python pipeline. Its explicit parsed-header and
    // year fallbacks can also use OCR sections, but metadata tags alone cannot.
    let text_layer = raw_lines.clone();
    let page_count = doc.page_count()?;
    let mut page_heights = Vec::new();
    for page in 1..=page_count {
        page_heights.push((page, doc.page_size(page)?.1));
    }

    // Pages without a text layer, or with glyph-soup text, are OCRed with the
    // same PP-OCRv6 models the Python Docling pipeline selects on this machine.
    let mut ocr_pages = std::collections::HashSet::new();
    for page in 1..=page_count {
        let text: String = raw_lines
            .iter()
            .filter(|l| l.page == page)
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let chars = text.chars().filter(|c| !c.is_whitespace()).count();
        let ratio = garbled::garbage_ratio(&text);
        if force || chars < 40 || (chars >= 80 && ratio >= 0.25) {
            ocr_pages.insert(page);
        }
    }

    // Rendering is 2x PDF user space; ONNX returns pixel boxes in that rendered
    // space, while MuPDF text lines are in PDF points. Compare like units.
    let mut widths = Vec::new();
    let mut dets = Vec::new();
    let mut ocr_lines = Vec::new();
    for start in (0..page_count).step_by(2) {
        let images = doc.render_page_range(start, 2)?;
        widths.extend(images.iter().map(|i| (i.page, i.width as f32 / 2.0)));
        dets.extend(model.detect(&images)?);
        if let Some(engine) = ocr_engine {
            for image in &images {
                if !ocr_pages.contains(&image.page) {
                    continue;
                }
                match engine.lines(image.page, image.width, image.height, &image.rgb) {
                    Ok(mut lines) => ocr_lines.append(&mut lines),
                    Err(e) if force => return Err(e),
                    Err(e) => tracing::warn!("OCR failed on page {} of {}: {e}", image.page, path.display()),
                }
            }
        }
    }
    if ocr_engine.is_none() && !ocr_pages.is_empty() {
        tracing::warn!(
            "OCR models unavailable; keeping embedded text for {} ({} page(s) need OCR)",
            path.display(),
            ocr_pages.len()
        );
    }
    for d in &mut dets {
        d.x0 /= 2.0;
        d.y0 /= 2.0;
        d.x1 /= 2.0;
        d.y1 /= 2.0;
    }
    let ex_raw = sections::extract(&dets, &raw_lines, &widths);
    let mut effective_lines = raw_lines.clone();
    if force {
        anyhow::ensure!(!ocr_lines.is_empty(), "OCR returned no readable lines");
    }
    if !ocr_lines.is_empty() {
        effective_lines.retain(|l| !ocr_pages.contains(&l.page));
        effective_lines.extend(ocr_lines);
        effective_lines.sort_by(|a, b| {
            a.page
                .cmp(&b.page)
                .then(a.y0.total_cmp(&b.y0))
                .then(a.x0.total_cmp(&b.x0))
        });
    }
    let ex_ocr = (!effective_lines.is_empty() && ocr_pages.iter().any(|p| effective_lines.iter().any(|l| l.page == *p)))
        .then(|| sections::extract(&dets, &effective_lines, &widths));
    let use_ocr = match &ex_ocr {
        Some(candidate) => {
            let raw_text = garbled::sections_text(&ex_raw.sections, ex_raw.title.as_deref(), 40000);
            let ocr_text = garbled::sections_text(&candidate.sections, candidate.title.as_deref(), 40000);
            let raw_g = garbled::garbage_ratio(&raw_text);
            let ocr_g = garbled::garbage_ratio(&ocr_text);
            ex_raw.sections.is_empty()
                || (ocr_g <= raw_g && ocr_text.chars().count() > raw_text.chars().count())
                || (raw_g >= 0.25 && ocr_g < raw_g)
        }
        None => false,
    };
    let ex = if force || use_ocr {
        ex_ocr.ok_or_else(|| anyhow::anyhow!("No usable OCR sections"))?
    } else {
        ex_raw
    };

    let meta_title = doc.metadata_title();
    let meta_author = doc.metadata_author();
    let paper_id = slug(path);
    let source = path.to_string_lossy().to_string();
    // Keep the conservative text-layer guard on layout title fallback for now;
    // native layout/OCR title labels still need a direct Docling comparison.
    let has_text_layer = text_layer.iter().any(|l| l.page == 1 && !l.text.trim().is_empty());
    let title = sections::verified_title(&meta_title, &text_layer, &page_heights, &paper_id, &source)
        .or_else(|| {
            has_text_layer
                .then(|| ex.title.clone())
                .flatten()
                .filter(|t| !sections::junk_title(t))
        })
        .unwrap_or_else(|| path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default());
    let mut authors =
        sections::verified_authors(&text_layer, &title, &meta_author);
    let header = sections::parsed_header(&ex.sections).or_else(|| {
        sections::placeholder_title(&title, &paper_id, &source)
            .then(|| sections::embedded_header(&ex.sections, &text_layer, &meta_author))
            .flatten()
    });
    let (title, header_authors) = match header {
        Some((header_title, header_authors)) => {
            let title = if sections::placeholder_title(&title, &paper_id, &source) {
                header_title
            } else {
                title
            };
            (title, Some(header_authors))
        }
        None => (title, None),
    };
    if authors.is_empty() {
        if let Some(header_authors) = header_authors {
            authors = header_authors;
        }
    }
    let year = sections::recovered_year(&text_layer, page_count, &source, &ex.sections);

    let value = json!({
        "paper_id": paper_id,
        "title": title,
        "authors": authors,
        "year": year,
        "source_pdf": source,
        "sections": ex.sections.iter().map(|s| json!({
            "name": s.name, "text": s.text, "page_start": s.page_start, "page_end": s.page_end,
        })).collect::<Vec<_>>(),
        "references_raw": ex.references_raw,
    });
    let secs: Vec<chunk::Section> = ex
        .sections
        .iter()
        .map(|s| chunk::Section {
            name: s.name.clone(),
            text: s.text.clone(),
            page_start: s.page_start,
            page_end: s.page_end,
        })
        .collect();
    Ok(ParsedPaper { value, sections: secs })
}

/// Index one parsed paper (write-gated). Returns (new_chunks, skipped_dup).
pub async fn index_paper(
    cfg: &Config,
    encoder: &labui_retrieval::RemoteEncoder,
    parsed: &ParsedPaper,
    seen_hashes: &mut std::collections::HashMap<String, String>,
) -> Result<(usize, bool)> {
    anyhow::ensure!(cfg.allow_writes, "writes are disabled: adopt the library in the desktop setup wizard (single-writer rule)");
    let paper_id = parsed.value["paper_id"].as_str().unwrap_or("").to_string();
    let chash = index::content_hash(&parsed.sections);
    if let Some(other) = seen_hashes.get(&chash) {
        tracing::info!("skipping duplicate content: {paper_id} (== {other})");
        return Ok((0, true));
    }
    let mut parsed_value=parsed.value.clone();
    let metadata_override=if cfg.rag_db_path().exists() {
        index::metadata_override(&labui_core::db::open_readonly(&cfg.rag_db_path())?,&paper_id)?
    } else {None};
    if let Some(metadata)=&metadata_override {index::apply_metadata_override(&mut parsed_value,metadata);}
    let chunks = chunk::chunk_paper(&paper_id, parsed_value["title"].as_str().unwrap_or(&paper_id), &parsed.sections);
    anyhow::ensure!(!paper_id.is_empty(), "Parsed paper has no identifier");
    anyhow::ensure!(!chunks.is_empty(), "No indexable text was extracted. Scanned PDFs require installed OCR models.");
    let db_path = cfg.rag_db_path();
    let existing = if db_path.exists() { Some(labui_core::db::open_readonly(&db_path)?) } else { None };
    if let Some(conn) = &existing {
        use rusqlite::OptionalExtension;
        let other: Option<String> = conn.query_row("SELECT source_pdf FROM papers WHERE paper_id=?", [&paper_id], |r| r.get(0)).optional()?;
        anyhow::ensure!(other.as_deref().is_none_or(|p| Some(p) == parsed.value["source_pdf"].as_str()),
            "Paper identifier already belongs to another PDF. Rename the new PDF before retrying; existing paper was not changed.");
    }
    let new_chunks = if let Some(conn) = &existing {
        // A previous partial write is not complete just because a chunk row exists.
        let mut pending = Vec::new();
        for c in chunks {
            let complete: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM chunks c JOIN chunks_vec v ON v.chunk_id=c.chunk_id WHERE c.chunk_id=?)",
                [c["chunk_id"].as_str().unwrap_or("")], |r| r.get(0))?;
            if !complete { pending.push(c); }
        }
        pending
    } else { chunks };
    drop(existing);
    // Fetch all missing vectors before changing any records. An offline server
    // leaves the PDF retryable, not a misleading half-indexed paper.
    let mut vectors = Vec::with_capacity(new_chunks.len());
    for batch in new_chunks.chunks(16) {
        let texts = batch.iter().map(|c| c["embedded_text"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>();
        vectors.extend(encoder.encode(&texts).await?);
    }
    anyhow::ensure!(vectors.len() == new_chunks.len(), "Embedding count does not match chunks");
    std::fs::create_dir_all(db_path.parent().ok_or_else(|| anyhow::anyhow!("Index path has no parent"))?)?;
    let mut conn = labui_core::db::open_rw(&db_path)?;
    index::init_db(&conn, cfg)?;
    {
        let tx = conn.transaction()?;
        anyhow::ensure!(index::metadata_override(&tx,&paper_id)?==metadata_override,
            "Paper metadata was edited during indexing. No index records were changed; retry the paper.");
        index::upsert_paper(&tx, &parsed_value)?;
        for (c, v) in new_chunks.iter().zip(&vectors) {
            index::insert_chunk(&tx, c)?;
            index::insert_vec(&tx, c["chunk_id"].as_str().unwrap_or(""), v)?;
        }
        index::rebuild_fts(&tx)?;
        tx.commit()?;
    }
    seen_hashes.insert(chash, paper_id);
    Ok((new_chunks.len(), false))
}

pub fn reserve_scan(state: &SharedState) -> Result<()> {
    reserve_job(state, "scan")
}

pub fn reserve_job(state: &SharedState, operation: &str) -> Result<()> {
    let mut s = state.lock().map_err(|_| anyhow::anyhow!("Index status lock unavailable"))?;
    anyhow::ensure!(!s.running, "Indexer already running; wait for it to finish");
    if operation == "retry" { anyhow::ensure!(!s.retry_files.is_empty(), "No failed files to retry"); }
    *s = IngestState {
        operation: operation.into(), retry_files: std::mem::take(&mut s.retry_files),
        running: true, message: "Index run queued…".into(), stage: "queued".into(),
        last_check: Some(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs_f64()),
        total_papers: s.total_papers, ..Default::default()
    };
    Ok(())
}

/// Scan the papers dir for PDFs not yet in the index; parse+index each.
pub async fn run_scan(cfg: &Config, state: SharedState, limit: Option<usize>) -> Result<()> {
    anyhow::ensure!(cfg.allow_writes, "Indexing is disabled for this read-only library");
    // Leave the previous results visible across idle watcher polls.
    if state.lock().unwrap().running { return Ok(()); }
    let pending = pending_pdfs(cfg)?;
    let retry = state.lock().unwrap().retry_files.clone();
    if !pending.iter().any(|p| !retry.contains(&filename(p))) { return Ok(()); }
    reserve_job(&state, "auto")?;
    run_reserved_scan(cfg, state, limit).await
}

pub async fn run_reserved_scan(cfg: &Config, state: SharedState, limit: Option<usize>) -> Result<()> {
    let result = scan_inner(cfg, &state, limit).await;
    let mut s = state.lock().unwrap();
    s.running = false;
    s.current_file = None;
    s.last_returncode = Some(if result.is_ok() && s.failed == 0 { 0 } else { 1 });
    s.stage = if s.last_returncode == Some(0) { "complete" } else { "failed" }.into();
    s.message = match &result {
        Ok(()) => format!("done: {} indexed, {} skipped, {} failed", s.indexed, s.skipped, s.failed),
        Err(e) => {
            let error = e.to_string();
            for file in &mut s.files {
                if file.status == "queued" || file.status == "parsing" || file.status == "embedding" {
                    file.status = "failed".into(); file.error = Some(error.clone());
                }
            }
            s.failed = s.files.iter().filter(|f| f.status == "failed").count();
            format!("error: {e}")
        },
    };
    let mut retry = std::mem::take(&mut s.retry_files);
    for f in &s.files {
        retry.retain(|name| name != &f.filename);
        if f.status == "failed" { retry.push(f.filename.clone()); }
    }
    s.retry_files = retry;
    result
}

fn filename(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn pending_pdfs(cfg: &Config) -> Result<Vec<PathBuf>> {
    anyhow::ensure!(cfg.allow_writes, "Indexing is disabled for this read-only library");
    let dir = papers_dir(cfg);
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut pdfs: Vec<PathBuf> = std::fs::read_dir(&dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            !p.is_symlink() && p.is_file()
                && p.extension().map(|e| e.eq_ignore_ascii_case("pdf")).unwrap_or(false)
                && !p.file_name().map(|n| n.to_string_lossy().starts_with("._")).unwrap_or(false)
        })
        .collect();
    pdfs.sort();

    let known: std::collections::HashSet<String> = {
        let conn = if cfg.rag_db_path().exists() { Some(labui_core::db::open_readonly(&cfg.rag_db_path())?) } else { None };
        match conn {
            Some(c) => c
                .prepare("SELECT p.source_pdf FROM papers p WHERE EXISTS(SELECT 1 FROM chunks c WHERE c.paper_id=p.paper_id) AND NOT EXISTS(SELECT 1 FROM chunks c LEFT JOIN chunks_vec v ON v.chunk_id=c.chunk_id WHERE c.paper_id=p.paper_id AND v.chunk_id IS NULL)")?
                .query_map([], |r| r.get::<_, Option<String>>(0))?
                .filter_map(|r| r.ok().flatten())
                .collect(),
            None => std::collections::HashSet::new(),
        }
    };
    Ok(pdfs
        .into_iter()
        .filter(|p| !known.contains(&p.to_string_lossy().to_string()))
        .collect())
}

async fn scan_inner(cfg: &Config, state: &SharedState, limit: Option<usize>) -> Result<()> {
    let mut todo = pending_pdfs(cfg)?;
    {
        let mut s = state.lock().unwrap();
        s.retry_files.retain(|name| todo.iter().any(|p| filename(p) == *name));
        if matches!(s.operation.as_str(),"auto" | "retry") {
            todo.retain(|p| s.retry_files.contains(&filename(p)) == (s.operation == "retry"));
        }
        if let Some(n) = limit { todo.truncate(n); }
        s.total = todo.len(); s.new_count = todo.len();
        s.files = todo.iter().map(|p| FileState { filename: filename(p), status: "queued".into(), error: None }).collect();
    }
    if todo.is_empty() { return Ok(()); }
    state.lock().unwrap().stage = "models".into();
    state.lock().unwrap().message = "Preparing local PDF parsing models (first use may download them)…".into();
    layout::ensure_model(&layout::model_dir(&cfg.data_dir)).await?;
    let mut model = layout::LayoutModel::load(&layout::model_dir(&cfg.data_dir))?;
    let ocr_dir = ocr::model_dir(cfg);
    let mut ocr_engine = if ocr::available(&ocr_dir) {
        match ocr::OcrEngine::load(&ocr_dir) {
            Ok(engine) => Some(engine),
            Err(e) => {
                tracing::warn!("OCR models could not be loaded: {e}");
                None
            }
        }
    } else {
        tracing::warn!("OCR models not installed at {}", ocr_dir.display());
        None
    };
    let encoder = labui_retrieval::RemoteEncoder::from_config(cfg);
    let mut seen = std::collections::HashMap::new();
    for (i, path) in todo.into_iter().enumerate() {
        {
            let mut s = state.lock().unwrap();
            s.stage = "parsing".into(); s.current_file = Some(s.files[i].filename.clone());
            s.files[i].status = "parsing".into(); s.message = format!("Parsing {}", s.files[i].filename);
        }
        let parsed = tokio::task::spawn_blocking(move || {
            let parsed = parse_pdf(&path, &mut model, ocr_engine.as_ref());
            (parsed, model, ocr_engine)
        }).await?;
        model = parsed.1; ocr_engine = parsed.2;
        match parsed.0 {
            Ok(parsed) => {
                {
                    let mut s = state.lock().unwrap();
                    s.stage = "embedding".into(); s.files[i].status = "embedding".into();
                    s.message = format!("Embedding and indexing {}", s.files[i].filename);
                }
                match index_paper(cfg, &encoder, &parsed, &mut seen).await {
                Ok((n, dup)) => {
                    let mut s = state.lock().unwrap();
                    if dup {
                        s.skipped += 1;
                        s.files[i].status = "duplicate".into();
                    } else {
                        s.indexed += 1;
                        s.files[i].status = "indexed".into();
                    }
                    let _ = n;
                }
                Err(e) => {
                    let mut s = state.lock().unwrap();
                    s.failed += 1; s.files[i].status = "failed".into(); s.files[i].error = Some(e.to_string());
                }
            }},
            Err(e) => {
                let mut s = state.lock().unwrap();
                s.failed += 1; s.files[i].status = "failed".into(); s.files[i].error = Some(e.to_string());
            }
        }
        state.lock().unwrap().completed = i + 1;
    }
    let conn = labui_core::db::open_readonly(&cfg.rag_db_path()).ok();
    if let Some(c) = conn {
        state.lock().unwrap().total_papers =
            c.query_row("SELECT COUNT(*) FROM papers", [], |r| r.get::<_, i64>(0)).unwrap_or(0) as usize;
    }
    Ok(())
}

pub fn public_state(state: &SharedState) -> Value {
    serde_json::to_value(&*state.lock().unwrap()).unwrap_or_else(|_| json!({"running":false,"message":"Index status unavailable"}))
}
