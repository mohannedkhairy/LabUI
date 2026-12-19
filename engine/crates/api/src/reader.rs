//! PDF reading and saved clips. Same schema/paths as rag_routes.py, with bounded
//! PNG validation, path containment and write gates added for the native app.
use std::{path::{Path as FsPath, PathBuf}, sync::Arc};
use axum::{extract::{DefaultBodyLimit, Path, Query, Request, State}, http::{header, StatusCode}, response::{IntoResponse, Response}, routing::{get, patch}, Json, Router};
use base64::{engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD}, Engine};
use labui_core::{db, Config};
use rusqlite::{Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use crate::AppState;

const DDL: &str = "
CREATE TABLE IF NOT EXISTS clips (
 clip_id TEXT PRIMARY KEY,paper_id TEXT NOT NULL,page INTEGER DEFAULT 1,type TEXT NOT NULL,
 text TEXT DEFAULT '',note TEXT DEFAULT '',image_path TEXT DEFAULT '',rect TEXT DEFAULT '',
 manuscript_id TEXT DEFAULT '',created_at REAL NOT NULL);
CREATE INDEX IF NOT EXISTS idx_clips_paper ON clips(paper_id);
";
pub fn routes() -> Router<Arc<AppState>> {
    Router::new().route("/pdf", get(pdf))
        .route("/clips", get(list).post(create))
        .route("/clips/{id}", patch(attach).delete(remove))
        .route("/clips/{id}/image", get(image))
        .layer(DefaultBodyLimit::max(12*1024*1024))
}
fn error(code: StatusCode, msg: impl ToString) -> Response {
    (code,Json(json!({"detail":msg.to_string()}))).into_response()
}
fn result(r: anyhow::Result<Value>) -> Response {
    match r { Ok(v)=>Json(v).into_response(), Err(e)=>error(StatusCode::INTERNAL_SERVER_ERROR,e) }
}
fn writable(cfg: &Config) -> Option<Response> {
    (!cfg.allow_writes).then(||error(StatusCode::CONFLICT,"writes disabled: open a writable library first"))
}
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len()<=240 && regex::Regex::new(r"^[\w\-]+$").unwrap().is_match(id)
}
fn clips_db(cfg: &Config) -> PathBuf { cfg.rag_data_dir().join("clips.db") }
fn clips_dir(cfg: &Config) -> PathBuf { cfg.rag_data_dir().join("clips") }
fn writer(cfg: &Config) -> anyhow::Result<Connection> {
    std::fs::create_dir_all(cfg.rag_data_dir())?;
    let conn=db::open_rw(&clips_db(cfg))?;
    conn.execute_batch(DDL)?;
    Ok(conn)
}
fn read_clip(cfg: &Config, id: &str) -> anyhow::Result<Option<Value>> {
    if !clips_db(cfg).exists() { return Ok(None); }
    let conn=db::open_readonly(&clips_db(cfg))?;
    Ok(conn.query_row("SELECT * FROM clips WHERE clip_id=?",[id],labui_lab::row_to_json).optional()?)
}
fn file_inside(root: &FsPath, relative: &str) -> Option<PathBuf> {
    let root=root.canonicalize().ok()?;
    let path=root.join(relative).canonicalize().ok()?;
    (path.is_file() && path.starts_with(root)).then_some(path)
}

/// Relocated libraries retain the original filename, including Windows paths.
pub(crate) fn resolve_pdf(cfg: &Config, source: &str) -> Option<PathBuf> {
    let root=labui_ingest::pipeline::papers_dir(cfg);
    let allowed=|path: &FsPath| -> Option<PathBuf> {
        let path=path.canonicalize().ok()?;
        if !path.is_file() || !path.extension()?.eq_ignore_ascii_case("pdf") { return None; }
        if cfg.standalone && !path.starts_with(root.canonicalize().ok()?) { return None; }
        Some(path)
    };
    if source.is_empty() { return None; }
    if let Some(path)=allowed(FsPath::new(source)) { return Some(path); }
    let filename=source.rsplit(['/', '\\']).next()?;
    fn find(root: &FsPath, name: &str, depth: usize) -> Option<PathBuf> {
        if depth>32 { return None; }
        let mut entries=std::fs::read_dir(root).ok()?.filter_map(Result::ok).collect::<Vec<_>>();
        entries.sort_by_key(|e|e.file_name());
        for e in entries {
            let kind=e.file_type().ok()?;
            if kind.is_file() && e.file_name()==name { return Some(e.path()); }
            // Never follow directory symlinks (cycles and escaping the library).
            if kind.is_dir() {
                if let Some(p)=find(&e.path(),name,depth+1) { return Some(p); }
            }
        }
        None
    }
    allowed(&find(&root,filename,0)?)
}
#[derive(Deserialize)]
struct IdQuery { #[serde(default)] id: String }
async fn private_file(path: PathBuf, mime: &str, request: Request) -> Response {
    let mut response=match tower_http::services::ServeFile::new(path).try_call(request).await {
        Ok(r)=>r.into_response(), Err(e)=>return error(StatusCode::INTERNAL_SERVER_ERROR,e),
    };
    response.headers_mut().insert(header::CONTENT_TYPE,mime.parse().unwrap());
    response.headers_mut().insert(header::CACHE_CONTROL,"private, no-store".parse().unwrap());
    response.headers_mut().insert(header::X_CONTENT_TYPE_OPTIONS,"nosniff".parse().unwrap());
    response.headers_mut().insert("referrer-policy","no-referrer".parse().unwrap());
    response
}
async fn pdf(State(state): State<Arc<AppState>>, Query(q): Query<IdQuery>, request: Request) -> Response {
    serve_pdf(&state.config,q.id.trim(),request).await
}
pub(crate) async fn serve_pdf(cfg:&Config,id:&str,request:Request)->Response {
    if id.is_empty() { return error(StatusCode::BAD_REQUEST,"missing id parameter"); }
    let source=(|| -> anyhow::Result<Option<String>> {
        if !cfg.rag_db_path().exists() { return Ok(None); }
        let conn=db::open_readonly(&cfg.rag_db_path())?;
        Ok(conn.query_row("SELECT source_pdf FROM papers WHERE paper_id=?",[id],|r|r.get(0)).optional()?.flatten())
    })();
    match source {
        Ok(Some(s))=>match resolve_pdf(cfg,&s) {
            Some(path)=>private_file(path,"application/pdf",request).await,
            None=>error(StatusCode::NOT_FOUND,"PDF not found"),
        },
        Ok(None)=>error(StatusCode::NOT_FOUND,"PDF not found"),
        Err(e)=>error(StatusCode::INTERNAL_SERVER_ERROR,e),
    }
}

/// Tolerates optional metadata columns/catalog on newly indexed libraries,
/// without adding schema or summary columns during a read.
pub(crate) fn paper_detail(cfg: &Config, id: &str) -> anyhow::Result<Option<Value>> {
    let conn=db::open_readonly(&cfg.rag_db_path())?;
    let row=conn.query_row("SELECT * FROM papers WHERE paper_id=?",[id],labui_lab::row_to_json).optional()?;
    let Some(row)=row else { return Ok(None); };
    let mut value=json!({});
    for field in ["title","authors","year","doi","journal","url","abstract","source_pdf"] { value[field]=row[field].clone(); }
    let citation=conn.query_row("SELECT citation_key FROM citation_catalog WHERE paper_id=?",[id],|r|r.get::<_,Option<String>>(0)).optional().ok().flatten().flatten();
    let mut stmt=conn.prepare("SELECT section_name AS name,page_start,page_end FROM chunks WHERE paper_id=? GROUP BY section_name ORDER BY MIN(position)")?;
    let sections=stmt.query_map([id],labui_lab::row_to_json)?.collect::<Result<Vec<_>,_>>()?;
    let mut summary=row["summary"].as_str().unwrap_or("").to_string();
    if summary.is_empty() {
        let summaries=cfg.rag_data_dir().join("summaries");
        if let Ok(entries)=std::fs::read_dir(&summaries) {
            for entry in entries.flatten() {
                let path=entry.path();
                if path.extension().is_some_and(|s|s=="md")
                    && path.file_stem().is_some_and(|s| { let s=s.to_string_lossy(); s.contains(id)||s.contains(&id.replace('_'," ")) }) {
                    if let Some(path)=file_inside(&summaries,&entry.file_name().to_string_lossy()) {
                        summary=std::fs::read_to_string(path).unwrap_or_default();
                        break;
                    }
                }
            }
        }
    }
    value["paper_id"]=json!(id);
    value["citation_key"]=json!(citation);
    value["pdf_available"]=json!(resolve_pdf(cfg,row["source_pdf"].as_str().unwrap_or("")).is_some());
    value["sections"]=json!(sections);
    value["summary_ready"]=json!(!summary.is_empty());
    value["summary"]=json!(summary);
    Ok(Some(value))
}

#[derive(Default,Deserialize)]
struct ClipsQuery { #[serde(default)] paper_id: String, #[serde(default)] manuscript_id: String }
async fn list(State(state): State<Arc<AppState>>, Query(q): Query<ClipsQuery>) -> Response {
    result((|| {
        if !clips_db(&state.config).exists() { return Ok(json!([])); }
        let conn=db::open_readonly(&clips_db(&state.config))?;
        let (sql,param)=if !q.paper_id.trim().is_empty() {
            ("SELECT * FROM clips WHERE paper_id=? ORDER BY created_at DESC",Some(q.paper_id.trim()))
        } else if !q.manuscript_id.trim().is_empty() {
            ("SELECT * FROM clips WHERE manuscript_id=? ORDER BY created_at DESC",Some(q.manuscript_id.trim()))
        } else { ("SELECT * FROM clips ORDER BY created_at DESC LIMIT 500",None) };
        let mut stmt=conn.prepare(sql)?;
        let params: Vec<&str>=param.into_iter().collect();
        let rows=stmt.query_map(rusqlite::params_from_iter(params),labui_lab::row_to_json)?.collect::<Result<Vec<_>,_>>()?;
        Ok(json!(rows))
    })())
}
#[derive(Deserialize)]
struct ClipIn {
    paper_id: String,
    #[serde(default="page_one")] page: i64,
    #[serde(default="highlight",rename="type")] kind: String,
    #[serde(default)] text: String,
    #[serde(default)] note: String,
    rect: Option<Vec<Value>>,
    image_b64: Option<String>,
    #[serde(default)] manuscript_id: String,
}
fn page_one() -> i64 { 1 }
fn highlight() -> String { "highlight".into() }
fn png_bytes(encoded: &str) -> anyhow::Result<Vec<u8>> {
    let raw=STANDARD.decode(encoded.split_once(',').map_or(encoded,|(_,v)|v))?;
    anyhow::ensure!(raw.len()<=8*1024*1024,"Figure exceeds 8 MiB");
    let decoder=::image::ImageReader::with_format(std::io::Cursor::new(&raw),::image::ImageFormat::Png);
    let (w,h)=decoder.into_dimensions()?;
    anyhow::ensure!(w>0 && h>0 && u64::from(w)*u64::from(h)<=16_000_000,"Figure exceeds 16 megapixels");
    let mut reader=::image::ImageReader::with_format(std::io::Cursor::new(&raw),::image::ImageFormat::Png);
    let mut limits=::image::Limits::default();
    limits.max_alloc=Some(128*1024*1024);
    reader.limits(limits);
    reader.decode()?; // Validate actual pixels, not only a PNG header.
    Ok(raw)
}
async fn create(State(state): State<Arc<AppState>>, Json(body): Json<ClipIn>) -> Response {
    if let Some(r)=writable(&state.config) { return r; }
    let pid=body.paper_id.trim();
    if !valid_id(pid) { return error(StatusCode::BAD_REQUEST,"invalid paper_id"); }
    if body.page<1 || body.text.len()>512_000 || body.note.len()>64_000 {
        return error(StatusCode::BAD_REQUEST,"Invalid page or clip text too long");
    }
    if body.rect.as_ref().is_some_and(|r|r.len()!=4 || r.iter().any(|x|x.as_f64().is_none_or(|x|!x.is_finite()||x<0.0))) {
        return error(StatusCode::BAD_REQUEST,"Invalid figure rectangle");
    }
    let kind=if body.kind=="figure" { "figure" } else { "highlight" };
    let bytes=if kind=="figure" {
        match body.image_b64.as_deref().map(png_bytes) {
            Some(Ok(b))=>Some(b),
            _=>return error(StatusCode::BAD_REQUEST,"figure clip requires valid PNG image_b64 (8 MiB / 16 MP maximum)"),
        }
    } else {
        if body.text.trim().is_empty() { return error(StatusCode::BAD_REQUEST,"highlight clip requires text"); }
        None
    };
    // Match Python's best-effort search indexing, but do not hold a DB
    // transaction across network I/O. Offline save remains possible.
    let text=[body.text.trim(),body.note.trim()].into_iter().filter(|s|!s.is_empty()).collect::<Vec<_>>().join("\n\n");
    let indexed_paper=db::open_readonly(&state.config.rag_db_path()).ok().is_some_and(|c|
        c.query_row("SELECT 1 FROM papers WHERE paper_id=?",[pid],|_|Ok(())).is_ok());
    let embedding=if indexed_paper && !text.is_empty() {
        tokio::time::timeout(std::time::Duration::from_secs(8),state.encoder.encode(&[text.clone()])).await.ok()
            .and_then(Result::ok).and_then(|v|v.into_iter().next())
    } else { None };
    result((|| {
        let id=format!("{}_{}",chrono::Local::now().format("%Y%m%d_%H%M%S"),URL_SAFE_NO_PAD.encode(&labui_lab::uuid_hex().as_bytes()[..8]));
        let image_path=if bytes.is_some() { format!("{pid}/{id}.png") } else { String::new() };
        let mut conn=writer(&state.config)?;
        let tx=conn.transaction()?;
        let saved=if let Some(bytes)=bytes {
            let parent=clips_dir(&state.config).join(pid);
            std::fs::create_dir_all(&parent)?;
            // Refuse preexisting symlink escapes, even in adopted libraries.
            let root=clips_dir(&state.config).canonicalize()?;
            let parent=parent.canonicalize()?;
            anyhow::ensure!(parent.starts_with(root),"Unsafe clip destination");
            let mut staged=tempfile::NamedTempFile::new_in(&parent)?;
            use std::io::Write;
            staged.write_all(&bytes)?;
            Some(staged.persist_noclobber(parent.join(format!("{id}.png")))?)
        } else { None };
        let inserted=tx.execute("INSERT INTO clips(clip_id,paper_id,page,type,text,note,image_path,rect,manuscript_id,created_at) VALUES(?,?,?,?,?,?,?,?,?,?)",
            rusqlite::params![id,pid,body.page,kind,body.text.trim(),body.note.trim(),image_path,
                labui_lab::py_json(&json!(body.rect.unwrap_or_default())),body.manuscript_id.trim(),chrono::Utc::now().timestamp_micros() as f64/1_000_000.0]);
        if let Err(e)=inserted.and_then(|_|tx.commit()) {
            if saved.is_some() { let _=std::fs::remove_file(clips_dir(&state.config).join(&image_path)); }
            return Err(e.into());
        }
        // Serialize clip delete with indexing through a clips DB write lock.
        // A delete during the embedding request above cannot leave an orphan.
        let tx=conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let present=tx.query_row("SELECT 1 FROM clips WHERE clip_id=?",[&id],|_|Ok(())).is_ok();
        let indexed=present && embedding.as_ref().is_some_and(|v| index_clip(&state.config,&id,pid,&text,body.page,v).is_ok());
        tx.commit()?;
        Ok(json!({"clip_id":id,"type":kind,"image_path":image_path,"indexed":indexed}))
    })())
}
fn index_clip(cfg: &Config, id: &str, pid: &str, text: &str, page: i64, embedding: &[f32]) -> anyhow::Result<()> {
    let mut conn=Connection::open_with_flags(cfg.rag_db_path(),rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    conn.execute_batch("PRAGMA foreign_keys=ON;")?;
    let tx=conn.transaction()?;
    // The paper may have been deleted while embeddings were fetched.
    anyhow::ensure!(tx.query_row("SELECT 1 FROM papers WHERE paper_id=?",[pid],|_|Ok(())).is_ok(),"Paper no longer indexed");
    let cid=format!("clip_{id}");
    tx.execute("INSERT INTO chunks(chunk_id,paper_id,section_name,page_start,page_end,position,text) VALUES(?,?,'Saved highlight',?,?,1000000,?)",
        rusqlite::params![cid,pid,page,page,text])?;
    labui_ingest::index::insert_vec(&tx,&cid,embedding)?;
    labui_ingest::index::rebuild_fts(&tx)?;
    tx.commit()?;
    Ok(())
}
#[derive(Deserialize)]
struct AttachIn { #[serde(default)] manuscript_id: String }
async fn attach(State(state): State<Arc<AppState>>, Path(id): Path<String>, Json(body): Json<AttachIn>) -> Response {
    if let Some(r)=writable(&state.config) { return r; }
    if !valid_id(&id) { return error(StatusCode::BAD_REQUEST,"invalid id"); }
    if !clips_db(&state.config).exists() { return error(StatusCode::NOT_FOUND,"not found"); }
    match writer(&state.config).and_then(|conn|Ok(conn.execute("UPDATE clips SET manuscript_id=? WHERE clip_id=?",[body.manuscript_id.trim(),&id])?)) {
        Ok(0)=>error(StatusCode::NOT_FOUND,"not found"),
        Ok(_)=>Json(json!({"ok":true,"manuscript_id":body.manuscript_id.trim()})).into_response(),
        Err(e)=>error(StatusCode::INTERNAL_SERVER_ERROR,e),
    }
}
async fn image(State(state): State<Arc<AppState>>, Path(id): Path<String>, request: Request) -> Response {
    if !valid_id(&id) { return error(StatusCode::BAD_REQUEST,"invalid id"); }
    match read_clip(&state.config,&id) {
        Ok(Some(row))=>match file_inside(&clips_dir(&state.config),row["image_path"].as_str().unwrap_or("")) {
            Some(p)=>private_file(p,"image/png",request).await, None=>error(StatusCode::NOT_FOUND,"no image for this clip"),
        },
        Ok(None)=>error(StatusCode::NOT_FOUND,"no image for this clip"),
        Err(e)=>error(StatusCode::INTERNAL_SERVER_ERROR,e),
    }
}
async fn remove(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    if let Some(r)=writable(&state.config) { return r; }
    if !valid_id(&id) { return error(StatusCode::BAD_REQUEST,"invalid id"); }
    if !clips_db(&state.config).exists() { return error(StatusCode::NOT_FOUND,"not found"); }
    let removed=(|| -> anyhow::Result<Option<Value>> {
        let mut conn=writer(&state.config)?;
        let tx=conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let row=tx.query_row("SELECT * FROM clips WHERE clip_id=?",[&id],labui_lab::row_to_json).optional()?;
        let Some(row)=row else { return Ok(None); };
        // Unindex before deleting the saved item; on failure keep it retryable.
        if state.config.rag_db_path().exists() {
            let mut rag=Connection::open_with_flags(state.config.rag_db_path(),rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
            let rag_tx=rag.transaction()?;
            let cid=format!("clip_{id}");
            if rag_tx.query_row("SELECT 1 FROM chunks WHERE chunk_id=?",[&cid],|_|Ok(())).is_ok() {
                rag_tx.execute("DELETE FROM chunks_vec WHERE chunk_id=?",[&cid])?;
                rag_tx.execute("DELETE FROM chunks WHERE chunk_id=?",[&cid])?;
                labui_ingest::index::rebuild_fts(&rag_tx)?;
            }
            rag_tx.commit()?;
        }
        tx.execute("DELETE FROM clips WHERE clip_id=?",[&id])?;
        tx.commit()?;
        if let Some(path)=file_inside(&clips_dir(&state.config),row["image_path"].as_str().unwrap_or("")) {
            if let Err(e)=std::fs::remove_file(path) {
                tracing::warn!(error=%e,"saved clip removed; image file cleanup failed");
            }
        }
        Ok(Some(json!({"ok":true})))
    })();
    match removed {
        Ok(Some(v))=>Json(v).into_response(), Ok(None)=>error(StatusCode::NOT_FOUND,"not found"),
        Err(e)=>error(StatusCode::INTERNAL_SERVER_ERROR,e),
    }
}
