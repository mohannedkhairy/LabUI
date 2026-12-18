//! Research memory shares memory.db with conversations. Only explicit indexing
//! and semantic search contact the configured embedding server.
use std::{path::PathBuf, sync::Arc};
use axum::{extract::{Path, State}, http::StatusCode, routing::{delete, get, post}, Json, Router};
use labui_core::{db, Config};
use labui_retrieval::search::{rrf, sanitize_fts};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::Deserialize;
use serde_json::{json, Value};
use crate::AppState;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/memory", get(list).post(create))
        .route("/memory/search", post(search))
        .route("/memory/{id}", delete(remove))
        .route("/memory/{id}/index", post(index))
}

type Error = (StatusCode, Json<Value>);
type Reply = Result<Json<Value>, Error>;
fn error(status: StatusCode, detail: &str) -> Error {
    (status, Json(json!({"detail":detail})))
}
fn storage(_: rusqlite::Error) -> Error {
    error(StatusCode::INTERNAL_SERVER_ERROR, "Could not access research memory. Check the library database and available storage.")
}
fn unavailable() -> Error {
    error(StatusCode::SERVICE_UNAVAILABLE, "Research memory is unavailable. Check the library location.")
}
fn missing() -> Error {
    error(StatusCode::NOT_FOUND, "This memory no longer exists.")
}
fn embedding_error() -> Error {
    error(StatusCode::SERVICE_UNAVAILABLE, "Embedding failed. Check the configured model or use keyword search.")
}
fn writable(cfg: &Config) -> Result<(), Error> {
    if cfg.allow_writes { Ok(()) } else { Err(error(StatusCode::CONFLICT, "This library is read-only.")) }
}
fn path(cfg: &Config) -> PathBuf { cfg.rag_data_dir().join("memory.db") }
fn has(c: &Connection, name: &str) -> Result<bool, Error> {
    c.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?)",
        [name], |r| r.get(0)).map_err(storage)
}
fn read(cfg: &Config) -> Result<Option<Connection>, Error> {
    if !path(cfg).try_exists().map_err(|_| unavailable())? { return Ok(None); }
    let c = db::open_readonly(&path(cfg)).map_err(|_| unavailable())?;
    c.execute_batch("BEGIN").map_err(storage)?;
    Ok(has(&c, "memories")?.then_some(c))
}

fn has_source_session(c: &Connection) -> Result<bool, Error> {
    c.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('memories') WHERE name='source_session')",
        [], |r| r.get(0)).map_err(storage)
}

fn columns(c: &Connection) -> Result<String, Error> {
    let source = if has_source_session(c)? { "m.source_session" } else { "NULL" };
    let indexed = if has(c,"memories_vec")? {
        "m.memory_id IN (SELECT memory_id FROM memories_vec)"
    } else { "0" };
    Ok(format!("m.memory_id,m.content,m.memory_type,m.importance,m.created_at,m.source_query,
        m.access_count,{source} AS source_session,{indexed} AS indexed"))
}

async fn list(State(state): State<Arc<AppState>>) -> Reply {
    let Some(c) = read(&state.config)? else { return Ok(Json(json!([]))); };
    let mut stmt = c.prepare(&format!("SELECT {} FROM memories m ORDER BY created_at DESC, memory_id LIMIT 200",
        columns(&c)?)).map_err(storage)?;
    let rows = stmt.query_map([], labui_lab::row_to_json).map_err(storage)?
        .collect::<Result<Vec<_>,_>>().map_err(storage)?;
    Ok(Json(Value::Array(rows)))
}

#[derive(Deserialize)]
struct NewMemory {
    content: String,
    memory_type: String,
    source_session: Option<String>,
    source_query: Option<String>,
}

async fn create(State(state): State<Arc<AppState>>, Json(body): Json<NewMemory>) -> Reply {
    writable(&state.config)?;
    let content = body.content.trim();
    if content.is_empty() || content.len() > 512_000 || content.contains('\0')
        || !matches!(body.memory_type.as_str(), "finding"|"hypothesis"|"insight"|"question"|"note") {
        return Err(error(StatusCode::UNPROCESSABLE_ENTITY, "Enter a memory up to 512 KB with a valid type."));
    }
    let mut c = db::open_rw(&path(&state.config)).map_err(|_| unavailable())?;
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate).map_err(storage)?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS memories(
        memory_id TEXT PRIMARY KEY, content TEXT NOT NULL, source_session TEXT, source_query TEXT,
        memory_type TEXT NOT NULL DEFAULT 'finding', importance REAL NOT NULL DEFAULT 0.5,
        created_at REAL NOT NULL, access_count INTEGER NOT NULL DEFAULT 0, last_accessed REAL);").map_err(storage)?;
    if !has(&tx, "memories_fts")? {
        tx.execute_batch("CREATE VIRTUAL TABLE memories_fts USING fts5(content, memory_id UNINDEXED);
            INSERT INTO memories_fts(content,memory_id) SELECT content,memory_id FROM memories;").map_err(storage)?;
    }
    let id = labui_lab::uuid_hex();
    let now = chrono::Utc::now().timestamp_micros() as f64 / 1e6;
    if !has_source_session(&tx)? {
        tx.execute_batch("ALTER TABLE memories ADD COLUMN source_session TEXT").map_err(storage)?;
    }
    tx.execute("INSERT INTO memories(memory_id,content,memory_type,created_at,importance,access_count,source_session,source_query)
        VALUES (?,?,?,?,0.5,0,?,?)", params![id,content,body.memory_type,now,body.source_session,body.source_query]).map_err(storage)?;
    tx.execute("INSERT INTO memories_fts(content,memory_id) VALUES (?,?)", params![content,id]).map_err(storage)?;
    tx.commit().map_err(storage)?;
    Ok(Json(json!({"memory_id":id})))
}

async fn remove(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Reply {
    let cfg = &state.config;
    writable(cfg)?;
    if read(cfg)?.is_none() { return Err(missing()); }
    let mut c = db::open_rw(&path(cfg)).map_err(|_| unavailable())?;
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate).map_err(storage)?;
    if tx.execute("DELETE FROM memories WHERE memory_id=?", [&id]).map_err(storage)? != 1 {
        return Err(missing());
    }
    for table in ["memories_fts","memories_vec"] {
        if has(&tx, table)? {
            tx.execute(&format!("DELETE FROM {table} WHERE memory_id=?"), [&id]).map_err(storage)?;
        }
    }
    tx.commit().map_err(storage)?;
    Ok(Json(json!({"ok":true})))
}

fn vector_bytes(vector: &[f32]) -> Vec<u8> {
    vector.iter().flat_map(|n| n.to_le_bytes()).collect()
}

// A same-size model change also invalidates the vector space. Older Python
// indexes carry no model identity, so only their dimension can be verified.
fn vector_ready(c: &Connection, cfg: &Config) -> Result<bool, Error> {
    if !has(c,"memories_vec")? { return Ok(false); }
    let size: Option<usize> = c.query_row("SELECT vec_length(embedding) FROM memories_vec LIMIT 1",
        [], |r| r.get(0)).optional().map_err(storage)?;
    // An empty desktop index is safe to reinitialise on the next explicit write.
    if size.is_none() { return Ok(false); }
    let different: bool = has(c,"desktop_memory_model")? && c.query_row(
        "SELECT EXISTS(SELECT 1 FROM desktop_memory_model WHERE model<>? OR dimensions<>?)",
        params![cfg.embed_model,cfg.embed_dim], |r| r.get(0)).map_err(storage)?;
    if different || size.is_some_and(|d| d != cfg.embed_dim) {
        return Err(error(StatusCode::CONFLICT, "The embedding model differs from the memory index. Use keyword search or restore the original model."));
    }
    Ok(size.is_some())
}

fn content_for_index(c: &Connection, cfg: &Config, id: &str) -> Result<String, Error> {
    let content = c.query_row("SELECT content FROM memories WHERE memory_id=?", [id], |r| r.get(0))
        .optional().map_err(storage)?.ok_or_else(missing)?;
    if vector_ready(c,cfg)? && c.query_row("SELECT EXISTS(SELECT 1 FROM memories_vec WHERE memory_id=?)",
        [id], |r| r.get::<_,bool>(0)).map_err(storage)? {
        return Err(error(StatusCode::CONFLICT, "Already indexed. Refresh research memory."));
    }
    Ok(content)
}

pub(super) fn store_vector(cfg: &Config, id: &str, original: &str, vector: &[f32]) -> Reply {
    writable(cfg)?;
    let mut c = db::open_rw(&path(cfg)).map_err(|_| unavailable())?;
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate).map_err(storage)?;
    if content_for_index(&tx,cfg,id)? != original {
        return Err(error(StatusCode::CONFLICT, "The memory changed during indexing. Refresh and try again."));
    }
    // Keep populated or unmarked legacy tables intact, even if incompatible.
    if has(&tx,"desktop_memory_model")? && !vector_ready(&tx,cfg)? {
        tx.execute_batch("DROP TABLE IF EXISTS memories_vec; DELETE FROM desktop_memory_model;").map_err(storage)?;
    }
    tx.execute_batch(&format!("CREATE VIRTUAL TABLE IF NOT EXISTS memories_vec USING vec0(memory_id TEXT,embedding FLOAT[{}]);",
        cfg.embed_dim)).map_err(storage)?;
    tx.execute("INSERT INTO memories_vec(memory_id,embedding) VALUES (?,?)", params![id,vector_bytes(vector)]).map_err(storage)?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS desktop_memory_model(model TEXT PRIMARY KEY, dimensions INTEGER NOT NULL)").map_err(storage)?;
    tx.execute("INSERT OR IGNORE INTO desktop_memory_model VALUES (?,?)",params![cfg.embed_model,cfg.embed_dim]).map_err(storage)?;
    tx.commit().map_err(storage)?;
    Ok(Json(json!({"ok":true})))
}

async fn index(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Reply {
    let cfg = &state.config;
    writable(cfg)?;
    let text = content_for_index(&read(cfg)?.ok_or_else(missing)?,cfg,&id)?;
    let vectors = state.encoder.encode(std::slice::from_ref(&text)).await.map_err(|_| embedding_error())?;
    store_vector(cfg,&id,&text,&vectors[0])
}

#[derive(Deserialize)]
struct Search { query: String, #[serde(default)] keyword_only: bool }

async fn search(State(state): State<Arc<AppState>>, Json(body): Json<Search>) -> Reply {
    let query = body.query.trim();
    if query.is_empty() || query.chars().count() > 1024 {
        return Err(error(StatusCode::BAD_REQUEST,"Enter a search up to 1,024 characters."));
    }
    let cfg = &state.config;
    if !body.keyword_only {
        let ready = read(cfg)?.map(|c| vector_ready(&c,cfg)).transpose()?.unwrap_or(false);
        if !ready {
            return Err(error(StatusCode::CONFLICT,"Index a memory first, or use keyword search."));
        }
    }
    let vector = if body.keyword_only { None } else {
        Some(state.encoder.encode_query(query).await.map_err(|_| embedding_error())?)
    };
    ranked(cfg,query,vector.as_deref())
}

pub(super) fn ranked(cfg: &Config, query: &str, vector: Option<&[f32]>) -> Reply {
    let Some(c) = read(cfg)? else { return Ok(Json(json!([]))); };
    let mut dense = Vec::new();
    if let Some(v) = vector {
        if vector_ready(&c,cfg)? {
            let mut stmt = c.prepare("SELECT memory_id FROM memories_vec WHERE embedding MATCH ? AND k=30 ORDER BY distance").map_err(storage)?;
            dense = stmt.query_map([vector_bytes(v)], |r| r.get(0)).map_err(storage)?
                .collect::<Result<Vec<String>,_>>().map_err(storage)?;
        }
    }
    let mut words = Vec::new();
    let tokens = sanitize_fts(query);
    if tokens != "\"\"" {
        if has(&c,"memories_fts")? {
            let mut stmt = c.prepare("SELECT memory_id FROM memories_fts WHERE memories_fts MATCH ? ORDER BY rank LIMIT 30").map_err(storage)?;
            words = stmt.query_map([tokens], |r| r.get(0)).map_err(storage)?
                .collect::<Result<Vec<String>,_>>().map_err(storage)?;
        } else {
            // Read old, unindexed libraries without creating tables on search.
            let mut stmt = c.prepare("SELECT memory_id,content FROM memories ORDER BY created_at DESC").map_err(storage)?;
            let mut rows = stmt.query([]).map_err(storage)?;
            let terms: Vec<_> = tokens.split(" OR ").map(|t| t.trim_matches('"').to_lowercase()).collect();
            while let Some(row) = rows.next().map_err(storage)? {
                let text = row.get::<_,String>(1).map_err(storage)?.to_lowercase();
                if terms.iter().any(|t| text.contains(t)) { words.push(row.get(0).map_err(storage)?); }
                if words.len() == 30 { break; }
            }
        }
    }
    let mut stmt = c.prepare(&format!("SELECT {} FROM memories m WHERE memory_id=?", columns(&c)?)).map_err(storage)?;
    let mut rows = Vec::new();
    for id in rrf(&[dense,words]) {
        if let Some(row) = stmt.query_row([id],labui_lab::row_to_json).optional().map_err(storage)? {
            rows.push(row);
            if rows.len() == 10 { break; }
        }
    }
    Ok(Json(Value::Array(rows)))
}
