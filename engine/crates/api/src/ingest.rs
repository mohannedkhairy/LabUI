//! Distinct library-import and ephemeral chat-attachment upload contracts.
use std::{io::Write, path::{Path, PathBuf}, sync::Arc};
use axum::{extract::{DefaultBodyLimit, Multipart, Query, State}, http::StatusCode,
    response::{IntoResponse, Response}, routing::{get, post}, Json, Router};
use base64::Engine;
use serde_json::{json, Value};
use tower_http::limit::RequestBodyLimitLayer;
use crate::AppState;

const PAPER_LIMIT: usize = 200 * 1024 * 1024;
const ATTACH_LIMIT: usize = 50 * 1024 * 1024;
const MAX_FILES: usize = 64;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/upload", post(attachment)
            .layer::<_, std::convert::Infallible>(DefaultBodyLimit::disable())
            .layer(RequestBodyLimitLayer::new(ATTACH_LIMIT + 1024 * 1024)))
        .route("/papers/upload", post(papers)
            .layer::<_, std::convert::Infallible>(DefaultBodyLimit::disable())
            .layer(RequestBodyLimitLayer::new(1024 * 1024 * 1024 + 1024 * 1024)))
        .route("/ingest/run", post(run))
        .route("/reprocess-garbled", post(repair))
        .route("/reprocess-garbled/status", get(repair_status))
        .route("/ingest/stop", post(stop))
        .route("/ingest/status", get(status))
}

fn error(code: StatusCode, message: impl ToString) -> Response {
    (code, Json(json!({"detail": message.to_string()}))).into_response()
}

// Strip both POSIX and Windows directory components, normalize the extension,
// and bound UTF-8 bytes without dropping ".pdf" or making a hidden filename.
fn safe_name(raw: &str) -> String {
    let leaf = raw.rsplit(['/', '\\']).next().filter(|s| !s.is_empty()).unwrap_or("upload.pdf");
    let safe: String = leaf.chars().map(|c|
        if !c.is_control() && (c.is_alphanumeric() || "._- ".contains(c)) { c } else { '_' }).collect();
    let safe = safe.trim().trim_start_matches('.');
    let stem = if safe.to_lowercase().ends_with(".pdf") { &safe[..safe.len()-4] } else { safe };
    let stem = if stem.trim().is_empty() { "upload" } else { stem.trim() };
    let stem: String = stem.chars().scan(0, |bytes, c| {
        *bytes += c.len_utf8(); (*bytes <= 180).then_some(c)
    }).collect();
    format!("{stem}.pdf")
}

struct Staged {
    original: String,
    name: String,
    bytes: usize,
    file: tempfile::NamedTempFile,
}

async fn stage(mut field: axum::extract::multipart::Field<'_>, dir: &Path, limit: usize)
    -> Result<Result<Staged, Value>, axum::extract::multipart::MultipartError> {
    let original = field.file_name().unwrap_or("upload.pdf").to_string();
    let mut file = match tempfile::NamedTempFile::new_in(dir) {
        Ok(file) => file,
        Err(e) => return Ok(Err(json!({"filename":original,"ok":false,"error":e.to_string()}))),
    };
    let mut total = 0usize;
    let mut magic: Vec<u8> = Vec::new();
    while let Some(chunk) = field.chunk().await? {
        total = total.saturating_add(chunk.len());
        if magic.len() < 5 { magic.extend(chunk.iter().take(5-magic.len())); }
        if total <= limit {
            if let Err(e) = file.write_all(&chunk) {
                return Ok(Err(json!({"filename":original,"ok":false,"error":e.to_string()})));
            }
        }
    }
    let failure = if total > limit { Some(format!("file > {} MB cap", limit/1024/1024)) }
        else if total == 0 { Some("empty file".into()) }
        else if magic != b"%PDF-" { Some("not a valid PDF (missing %PDF- magic bytes)".into()) }
        else { None };
    if let Some(message) = failure { return Ok(Err(json!({"filename":original,"ok":false,"error":message}))); }
    Ok(Ok(Staged { name: safe_name(&original), original, bytes: total, file }))
}

// Never overwrite an upload or a different paper with the same canonical slug.
fn persist(mut file: tempfile::NamedTempFile, name: &str, dir: &Path) -> anyhow::Result<PathBuf> {
    file.as_file_mut().sync_all()?;
    let stem = name.strip_suffix(".pdf").unwrap_or(name);
    let timestamp = chrono::Local::now().format("%Y%m%d_%H%M%S").to_string();
    for n in 0..10000 {
        let candidate = match n {
            0 => name.to_string(), 1 => format!("{stem}_{timestamp}.pdf"),
            _ => format!("{stem}_{timestamp}_{n}.pdf"),
        };
        let path = dir.join(candidate);
        let slug = labui_ingest::pipeline::slug(&path);
        if slug.is_empty() { anyhow::bail!("Filename does not produce a valid paper identifier"); }
        let collision = std::fs::read_dir(dir)?.filter_map(Result::ok).any(|entry| {
            entry.path().extension().is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
                && labui_ingest::pipeline::slug(&entry.path()) == slug
        });
        if collision { continue; }
        match file.persist_noclobber(&path) {
            Ok(_) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644));
                }
                return Ok(path);
            }
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => { file = e.file; },
            Err(e) => return Err(e.error.into()),
        }
    }
    anyhow::bail!("Too many filename collisions; rename this PDF before retrying")
}

async fn papers(State(state): State<Arc<AppState>>, mut multipart: Multipart) -> Response {
    if !state.config.allow_writes { return error(StatusCode::CONFLICT, "Paper import is disabled for this read-only library"); }
    let dir = labui_ingest::pipeline::papers_dir(&state.config);
    if let Err(e) = std::fs::create_dir_all(&dir) { return error(StatusCode::INTERNAL_SERVER_ERROR, e); }
    let mut pending = Vec::new();
    let mut found = 0usize;
    loop {
        let field = match multipart.next_field().await {
            Ok(Some(field)) => field, Ok(None) => break,
            Err(e) => return error(e.status(), e.body_text()),
        };
        if field.name() != Some("files") { continue; }
        found += 1;
        if found > MAX_FILES { return error(StatusCode::PAYLOAD_TOO_LARGE, "At most 64 files per request; upload additional files in another request"); }
        if field.file_name().is_none() { return error(StatusCode::UNPROCESSABLE_ENTITY, "files must contain uploaded files"); }
        match stage(field, &dir, PAPER_LIMIT).await {
            Ok(result) => pending.push(result),
            Err(e) => return error(e.status(), e.body_text()),
        }
    }
    if found == 0 { return error(StatusCode::UNPROCESSABLE_ENTITY, "Missing files field"); }
    // Do not commit any staged file until the multipart request is complete.
    let mut results = Vec::with_capacity(pending.len());
    for file in pending {
        match file {
            Err(result) => results.push(result),
            Ok(file) => {
                let (original, bytes) = (file.original, file.bytes);
                match persist(file.file, &file.name, &dir) {
                    Ok(path) => results.push(json!({"filename":original,"ok":true,"saved_as":path.file_name().unwrap().to_string_lossy(),"bytes":bytes,"path":path})),
                    Err(e) => results.push(json!({"filename":original,"ok":false,"error":e.to_string()})),
                }
            }
        }
    }
    let uploaded = results.iter().filter(|r| r["ok"] == true).count();
    if uploaded > 0 {
        let mut job = state.ingest.lock().unwrap();
        if !job.running {
            job.new_count = uploaded;
            job.message = format!("{uploaded} new paper(s) just uploaded — auto-indexer will run shortly");
        }
    }
    Json(json!({"uploaded":uploaded,"failed":results.len()-uploaded,"results":results,"papers_dir":dir,
        "auto_index_interval_seconds":poll_interval(&state.config)})).into_response()
}

async fn attachment(mut multipart: Multipart) -> Response {
    let mut attachment = None;
    loop {
        let mut field = match multipart.next_field().await {
            Ok(Some(field)) => field, Ok(None) => break,
            Err(e) => return error(e.status(), e.body_text()),
        };
        if field.name() != Some("file") { continue; }
        if attachment.is_some() || field.file_name().is_none() { return error(StatusCode::UNPROCESSABLE_ENTITY, "Upload exactly one file attachment"); }
        let name = field.file_name().unwrap_or("upload").to_string();
        let mut data = Vec::new();
        loop {
            match field.chunk().await {
                Ok(Some(chunk)) => {
                    if data.len().saturating_add(chunk.len()) > ATTACH_LIMIT { return error(StatusCode::PAYLOAD_TOO_LARGE, "attachment > 50 MB cap"); }
                    data.extend_from_slice(&chunk);
                }
                Ok(None) => break,
                Err(e) => return error(e.status(), e.body_text()),
            }
        }
        attachment = Some((name, data));
    }
    let Some((filename, data)) = attachment else { return error(StatusCode::UNPROCESSABLE_ENTITY, "Missing file field"); };
    let ext = filename.rsplit('.').next().unwrap_or("").to_lowercase();
    if ["jpg","jpeg","png","gif","webp","bmp"].contains(&ext.as_str()) {
        let mime = format!("image/{}", if ext == "jpg" { "jpeg" } else { &ext });
        return Json(json!({"type":"image","filename":filename,"data":base64::engine::general_purpose::STANDARD.encode(data),"mime":mime})).into_response();
    }
    let text = if ext == "pdf" {
        match tokio::task::spawn_blocking(move || labui_ingest::pdf::attachment_text(&data,12000)).await {
            Ok(Ok(text)) => text,
            Ok(Err(e)) => return error(StatusCode::INTERNAL_SERVER_ERROR, format!("PDF extraction failed: {e}")),
            Err(_) => return error(StatusCode::INTERNAL_SERVER_ERROR, "PDF extraction failed"),
        }
    } else { String::from_utf8_lossy(&data).chars().take(12000).collect() };
    Json(json!({"type":"document","filename":filename,"text":text})).into_response()
}

#[derive(serde::Deserialize, Default)]
struct RunBody { limit: Option<usize>, #[serde(default)] retry_failed: bool }
#[derive(serde::Deserialize, Default)]
struct RunQuery { #[serde(default)] force: bool }

async fn run(State(state): State<Arc<AppState>>, Query(query): Query<RunQuery>, body: Option<Json<RunBody>>) -> Response {
    if !state.config.allow_writes { return error(StatusCode::CONFLICT, "Indexing is disabled for this read-only library"); }
    let Json(options) = body.unwrap_or_default();
    if query.force {
        if options.limit.is_some() || options.retry_failed {return error(StatusCode::BAD_REQUEST,"Rebuild cannot be combined with a partial scan");}
        return maintenance(state,"rebuild");
    }
    let operation=if options.retry_failed {"retry"} else {"scan"};
    if state.summaries.lock().unwrap().running {return error(StatusCode::CONFLICT,"Wait for summaries to finish");}
    if let Err(e) = labui_ingest::pipeline::reserve_job(&state.ingest,operation) { return error(StatusCode::CONFLICT, e); }
    let limit = options.limit;
    let (cfg, job) = (state.config.clone(), state.ingest.clone());
    tokio::spawn(async move {
        if let Err(e) = labui_ingest::pipeline::run_reserved_scan(&cfg, job, limit).await { tracing::warn!(error=%e, "index run failed"); }
    });
    Json(json!({"status":"started"})).into_response()
}

fn maintenance(state:Arc<AppState>,kind:&'static str)->Response {
    match crate::maintenance::start(state,kind) {
        Ok(())=>Json(json!({"status":"started"})).into_response(),
        Err(e)=>error(StatusCode::CONFLICT,e)
    }
}

async fn stop(State(state):State<Arc<AppState>>)->Response {
    let mut s=state.ingest.lock().unwrap();
    if !state.config.allow_writes || !s.running || !matches!(s.operation.as_str(),"ocr"|"rebuild") || s.stage=="committing" {
        return error(StatusCode::CONFLICT,"No stoppable maintenance job");
    }
    s.stopping=true;
    Json(json!({"status":"stopping"})).into_response()
}

async fn repair(State(state):State<Arc<AppState>>)->Response {maintenance(state,"ocr")}

async fn repair_status(State(state):State<Arc<AppState>>)->Json<Value>{
    let s=state.ingest.lock().unwrap();
    if s.operation!="ocr" {return Json(json!({"running":false,"message":"Idle"}));}
    Json(json!({"running":s.running,"message":s.message,"found":s.total,"repaired":s.indexed,"failed":s.failed,"files":s.files}))
}

fn poll_interval(cfg: &labui_core::Config) -> u64 {
    cfg.setting("RAG_INGEST_POLL_INTERVAL", "120").parse::<u64>().unwrap_or(120).max(1)
}

async fn status(State(state): State<Arc<AppState>>) -> Json<Value> {
    let mut result = labui_ingest::pipeline::public_state(&state.ingest);
    let mut papers = 0i64; let mut chunks = 0i64;
    if let Ok(conn) = labui_core::db::open_readonly(&state.config.rag_db_path()) {
        papers = conn.query_row("SELECT COUNT(*) FROM papers", [], |r| r.get(0)).unwrap_or(0);
        chunks = conn.query_row("SELECT COUNT(*) FROM chunks", [], |r| r.get(0)).unwrap_or(0);
    }
    result["papers"] = json!(papers); result["chunks"] = json!(chunks);
    result["papers_dir"] = json!(labui_ingest::pipeline::papers_dir(&state.config));
    result["auto_index_interval_seconds"] = json!(poll_interval(&state.config));
    result["allow_writes"] = json!(state.config.allow_writes);
    result["parsing_models"] = json!({
        "layout_installed": labui_ingest::layout::model_dir(&state.config.data_dir).join("model.onnx").is_file(),
        "ocr_installed": labui_ingest::ocr::available(&labui_ingest::ocr::model_dir(&state.config)),
    });
    Json(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{header, Request};
    use tower::ServiceExt;

    fn multipart(path: &str, field: &str, filename: &str, bytes: &[u8]) -> Request<Body> {
        let boundary = "labui-test-boundary";
        let mut body = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"{filename}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
        ).into_bytes();
        body.extend_from_slice(bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        Request::post(path)
            .header(header::CONTENT_TYPE, format!("multipart/form-data; boundary={boundary}"))
            .body(Body::from(body)).unwrap()
    }

    fn config() -> labui_core::Config {
        let root = std::env::temp_dir().join(format!("labui-upload-api-{}", labui_lab::uuid_hex()));
        let mut cfg = labui_core::Config::standalone(root);
        cfg.token = None;
        cfg.allow_writes = true;
        cfg
    }

    const PDF: &[u8] = b"%PDF-1.4\n1 0 obj <</Type/Catalog>> endobj\ntrailer <</Root 1 0 R>>\n%%EOF";

    async fn body_json(response: Response) -> Value {
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn paper_import_reports_per_file_results_and_sanitizes_names() {
        let cfg = config();
        let papers = labui_ingest::pipeline::papers_dir(&cfg);
        let app = crate::router(cfg.clone());
        let response = app.clone().oneshot(multipart("/api/rag/papers/upload", "files", "../paper one.pdf", PDF))
            .await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let result = body_json(response).await;
        assert_eq!(result["uploaded"], 1);
        assert_eq!(result["failed"], 0);
        assert_eq!(result["results"][0]["ok"], true);
        assert_eq!(result["results"][0]["saved_as"], "paper one.pdf");
        assert!(papers.join("paper one.pdf").is_file());
        assert!(!cfg.data_dir.parent().unwrap().join("paper one.pdf").exists());

        let second = app.clone().oneshot(multipart("/api/rag/papers/upload", "files", "paper one.pdf", PDF))
            .await.unwrap();
        let second = body_json(second).await;
        assert_eq!(second["uploaded"], 1);
        assert_ne!(second["results"][0]["saved_as"], "paper one.pdf");
        assert_eq!(std::fs::read_dir(&papers).unwrap().count(), 2);

        let bad = app.clone().oneshot(multipart("/api/rag/papers/upload", "files", "broken.pdf", b"not a pdf"))
            .await.unwrap();
        assert_eq!(bad.status(), StatusCode::OK);
        let bad = body_json(bad).await;
        assert_eq!(bad["uploaded"], 0);
        assert_eq!(bad["failed"], 1);
        assert!(bad["results"][0]["error"].as_str().unwrap().contains("magic"));

        let wrong_field = app.oneshot(multipart("/api/rag/papers/upload", "file", "ok.pdf", PDF)).await.unwrap();
        assert_eq!(wrong_field.status(), StatusCode::UNPROCESSABLE_ENTITY);
        std::fs::remove_dir_all(&cfg.data_dir).unwrap();
    }

    #[tokio::test]
    async fn chat_attachments_stay_separate_and_work_in_read_only_libraries() {
        let mut cfg = config();
        cfg.allow_writes = false;
        let app = crate::router(cfg.clone());
        let blocked = app.clone().oneshot(multipart("/api/rag/papers/upload", "files", "paper.pdf", PDF)).await.unwrap();
        assert_eq!(blocked.status(), StatusCode::CONFLICT);
        assert!(!labui_ingest::pipeline::papers_dir(&cfg).exists());

        let document = app.clone().oneshot(multipart("/api/rag/upload", "file", "notes.txt", b"hello attachment"))
            .await.unwrap();
        assert_eq!(document.status(), StatusCode::OK);
        let document = body_json(document).await;
        assert_eq!(document["type"], "document");
        assert_eq!(document["filename"], "notes.txt");
        assert_eq!(document["text"], "hello attachment");

        let image = app.oneshot(multipart("/api/rag/upload", "file", "figure.png", b"\x89PNG\r\n\x1a\nrest")).await.unwrap();
        let image = body_json(image).await;
        assert_eq!(image["type"], "image");
        assert_eq!(image["mime"], "image/png");
        assert!(image["data"].as_str().unwrap().starts_with("iVBOR"));
        let _ = std::fs::remove_dir_all(&cfg.data_dir);
    }

    #[tokio::test]
    async fn ingest_status_is_read_only_and_reports_caps() {
        let mut cfg = config();
        cfg.allow_writes = false;
        let app = crate::router(cfg.clone());
        let response = app.clone().oneshot(Request::get("/api/rag/ingest/status").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let status = body_json(response).await;
        assert_eq!(status["running"], false);
        assert_eq!(status["papers"], 0);
        assert_eq!(status["allow_writes"], false);
        assert_eq!(status["parsing_models"]["layout_installed"], false);
        assert_eq!(status["auto_index_interval_seconds"], 120);
        let papers_dir = status["papers_dir"].as_str().unwrap().to_string();
        assert!(!std::path::Path::new(&papers_dir).exists(), "status must not create the papers directory");

        let blocked = app.oneshot(Request::post("/api/rag/ingest/run").header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}")).unwrap()).await.unwrap();
        assert_eq!(blocked.status(), StatusCode::CONFLICT);
        let _ = std::fs::remove_dir_all(&cfg.data_dir);
    }
}
