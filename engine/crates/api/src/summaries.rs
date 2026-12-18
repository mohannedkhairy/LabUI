//! User-requested paper summaries. Never start paid generation on upload,
//! watcher ticks, status reads, or retries of unrelated index operations.
use crate::{reader::resolve_pdf, AppState};
use anyhow::{ensure, Context, Result};
use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use labui_chat::generation::GenerationClient;
use labui_core::{db, Config};
use labui_ingest::garbled;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/paper/summarize", post(single))
        .route("/summaries/build", post(batch))
        .route("/summaries/build/status", get(status))
        .route("/summaries/build/stop", post(stop))
}

#[derive(Default, Serialize)]
pub(crate) struct Progress {
    pub running: bool,
    stopping: bool,
    message: String,
    total: usize,
    done: usize,
    generated: usize,
    skipped: usize,
    failed: usize,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Options {
    id: String,
    force: bool,
    scope: String,
    model: String,
    retry_failed: bool,
}

fn error(code: StatusCode, e: impl ToString) -> Response {
    (code, Json(json!({"detail":e.to_string()}))).into_response()
}

fn has_column(c: &Connection, col: &str) -> Result<bool> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('papers') WHERE name=?)",
        [col],
        |r| r.get(0),
    )?)
}

fn catalog(cfg: &Config) -> Result<Vec<Value>> {
    if !cfg.rag_db_path().exists() {
        return Ok(vec![]);
    }
    let c = db::open_readonly(&cfg.rag_db_path())?;
    if !c.table_exists(None, "papers")? {
        return Ok(vec![]);
    }
    let available = if has_column(&c, "summary")? {
        "trim(coalesce(p.summary,''))!=''"
    } else {
        "0"
    };
    let (join, attempt) = if c.table_exists(None, "paper_summary_attempts")? {
        (
            "LEFT JOIN paper_summary_attempts a ON p.paper_id=a.paper_id",
            "coalesce(a.status,'pending'),coalesce(a.error,'')",
        )
    } else {
        ("", "'pending',''")
    };
    let mut q=c.prepare(&format!("SELECT p.paper_id,COALESCE(p.title,p.paper_id),{available},{attempt} FROM papers p {join} ORDER BY p.title,p.paper_id"))?;
    let rows = q
        .query_map([], |r| {
            Ok(
                json!({"paper_id":r.get::<_,String>(0)?,"title":r.get::<_,String>(1)?,
        "ready":r.get::<_,bool>(2)?,"status":r.get::<_,String>(3)?,"reason":r.get::<_,String>(4)?}),
            )
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

async fn status(State(state): State<Arc<AppState>>) -> Response {
    let rows = match catalog(&state.config) {
        Ok(v) => v,
        Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let mut data = json!(&*state.summaries.lock().unwrap());
    let g = state.generator();
    data["provider"] = json!(g.profile.provider.label());
    data["cloud"] = json!(g.profile.provider.cloud());
    data["scope"] = json!(g.selection_scope());
    data["model"] = json!(g.profile.model);
    let pending = rows.iter().filter(|v| v["ready"] == false).count();
    data["available"] = json!(rows.len() - pending);
    data["library_total"] = json!(rows.len());
    data["pending"] = json!(pending);
    data["retryable"] = json!(rows.iter().filter(|v| v["status"] == "failed").count());
    data["missing"] = json!(rows
        .iter()
        .filter(|v| v["ready"] == false || v["status"] == "failed")
        .take(100)
        .collect::<Vec<_>>());
    Json(data).into_response()
}

struct Job(Arc<AppState>);
impl Drop for Job {
    fn drop(&mut self) {
        self.0.summaries.lock().unwrap().running = false;
    }
}
fn reserve(
    state: Arc<AppState>,
    options: &Options,
    batch: bool,
) -> Result<(Job, GenerationClient)> {
    ensure!(state.config.allow_writes, "This library is read-only");
    let g = state.generator();
    ensure!(
        (!g.profile.provider.cloud() && options.scope.is_empty())
            || options.scope == g.selection_scope(),
        "Confirm the active cloud provider before sending paper excerpts"
    );
    if batch {
        ensure!(
            !g.profile.provider.cloud() || g.profile.allow_background,
            "Allow background generation in Settings before sending excerpts in bulk."
        );
        g.ensure_background()?;
    } else {
        g.ensure_ready()?;
    }
    {
        let mut s = state.summaries.lock().unwrap();
        ensure!(!s.running, "Summary generation is already running");
        ensure!(
            !state.ingest.lock().unwrap().running,
            "Wait for indexing to finish"
        );
        *s = Progress {
            running: true,
            message: "Preparing paper summaries…".into(),
            ..Default::default()
        };
    }
    Ok((Job(state), g))
}

async fn stop(State(state): State<Arc<AppState>>) -> Response {
    let mut s = state.summaries.lock().unwrap();
    if !state.config.allow_writes || !s.running {
        return error(StatusCode::CONFLICT, "No active summary job");
    }
    s.stopping = true;
    Json(json!({"status":"stopping"})).into_response()
}

#[derive(PartialEq)]
struct Paper {
    title: String,
    source: String,
    summary: String,
    text: String,
}

fn load(conn: &Connection, id: &str) -> Result<Paper> {
    let row = conn
        .query_row(
            "SELECT * FROM papers WHERE paper_id=?",
            [id],
            labui_lab::row_to_json,
        )
        .optional()?
        .context("Paper not found")?;
    // Never send saved reader annotations as paper text.
    let mut q=conn.prepare("SELECT COALESCE(section_name,''),substr(text,1,8000) FROM chunks
        WHERE paper_id=? AND chunk_id NOT GLOB 'clip_*' AND COALESCE(position,0)<1000000
        ORDER BY CASE WHEN lower(section_name) LIKE 'abstract%' THEN 0 WHEN lower(section_name) LIKE 'summary%' THEN 1
        WHEN lower(section_name) LIKE 'introduction%' THEN 2 WHEN lower(section_name) LIKE 'conclusion%' THEN 3
        WHEN lower(section_name) LIKE 'discussion%' THEN 4 WHEN lower(section_name) LIKE 'results%' THEN 5 ELSE 6 END,position,chunk_id")?;
    let mut text = row["abstract"]
        .as_str()
        .unwrap_or("")
        .trim()
        .chars()
        .take(8000)
        .collect::<String>();
    let mut rows = q.query([id])?;
    while text.chars().count() < 8000 {
        let Some(r) = rows.next()? else {
            break;
        };
        let passage = r.get::<_, Option<String>>(1)?.unwrap_or_default();
        if passage.trim().is_empty() || text.contains(passage.trim()) {
            continue;
        }
        text.push_str(&format!("\n{}\n{}", r.get::<_, String>(0)?, passage));
    }
    Ok(Paper {
        title: row["title"].as_str().unwrap_or(id).to_owned(),
        source: row["source_pdf"].as_str().unwrap_or("").to_owned(),
        summary: row["summary"].as_str().unwrap_or("").trim().to_owned(),
        text: text.trim().chars().take(8000).collect(),
    })
}

fn save(cfg: &Config, id: &str, before: &Paper, status: &str, message: &str) -> Result<()> {
    let mut c = db::open_rw(&cfg.rag_db_path())?;
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
    ensure!(
        load(&tx, id)? == *before,
        "The paper changed during generation. Refresh it and try again."
    );
    tx.execute_batch("CREATE TABLE IF NOT EXISTS paper_summary_attempts(paper_id TEXT PRIMARY KEY,
        status TEXT NOT NULL,error TEXT NOT NULL DEFAULT '',updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP)")?;
    if status == "generated" {
        if !has_column(&tx, "summary")? {
            tx.execute_batch("ALTER TABLE papers ADD COLUMN summary TEXT")?;
        }
        tx.execute(
            "UPDATE papers SET summary=? WHERE paper_id=?",
            params![message, id],
        )?;
    }
    tx.execute("INSERT INTO paper_summary_attempts(paper_id,status,error) VALUES(?,?,?)
        ON CONFLICT(paper_id) DO UPDATE SET status=excluded.status,error=excluded.error,updated_at=CURRENT_TIMESTAMP",
        params![id,status,if status=="generated"{""}else{message}])?;
    tx.commit()?;
    Ok(())
}

async fn process(
    state: &AppState,
    g: &GenerationClient,
    model: &mut String,
    id: &str,
    force: bool,
) -> Result<Value> {
    let cfg = &state.config;
    let paper = load(&db::open_readonly(&cfg.rag_db_path())?, id)?;
    let mut text = paper.text.clone();
    if !paper.summary.is_empty() && !force {
        return Ok(
            json!({"paper_id":id,"title":paper.title,"summary":paper.summary,"status":"cached"}),
        );
    }
    if text.chars().count() < 200 {
        if let Some(path) = resolve_pdf(cfg, &paper.source) {
            let fallback = tokio::task::spawn_blocking(move || -> Result<String> {
                ensure!(path.metadata()?.len() <= 200 * 1024 * 1024, "PDF too large");
                labui_ingest::pdf::attachment_text(&std::fs::read(path)?, 8000)
            })
            .await?;
            if let Ok(fallback) = fallback {
                if fallback.trim().chars().count() > text.chars().count() {
                    text = fallback;
                }
            }
        }
    }
    let generation = async {
        if text.trim().chars().count() < 200 || garbled::garbage_ratio(&text) >= 0.25 {
            return Ok((
                "skipped",
                "Too little readable paper text. Check the PDF or run Re-OCR.".to_string(),
            ));
        }
        if model.is_empty() {
            *model = g.resolve_default().await?;
        }
        ensure!(
            !model.is_empty(),
            "No generation model available. Check the model server."
        );
        ensure!(
            g.matches_active(&state.generation.read().unwrap(), cfg),
            "Generation settings changed. Start a new run."
        );
        let output = g.summarize(model, &paper.title, &text).await?;
        if output.trim_end_matches('.').trim() == "INSUFFICIENT_TEXT" {
            return Ok((
                "skipped",
                "The model found insufficient evidence.".to_string(),
            ));
        }
        Ok::<_, anyhow::Error>(("generated", output))
    }
    .await;
    let (status, message) = generation.unwrap_or_else(|e| ("failed", e.to_string()));
    save(cfg, id, &paper, status, &message)?;
    Ok(json!({"paper_id":id,"title":paper.title,"status":status,
        "summary":if status=="generated"{&message}else{&paper.summary},
        "reason":if status=="generated"{""}else{&message}}))
}

fn account(state: &AppState, result: &Result<Value>) {
    let mut s = state.summaries.lock().unwrap();
    s.done += 1;
    match result {
        Ok(v) if v["status"] == "generated" => s.generated += 1,
        Ok(v) if v["status"] != "failed" => s.skipped += 1,
        _ => s.failed += 1,
    }
    s.message = format!(
        "{} of {} checked · {} generated · {} skipped · {} failed",
        s.done, s.total, s.generated, s.skipped, s.failed
    );
}

async fn single(State(state): State<Arc<AppState>>, Query(q): Query<Options>) -> Response {
    if !state.config.allow_writes {
        return error(StatusCode::CONFLICT, "This library is read-only");
    }
    if !state.config.rag_db_path().exists() {
        return error(StatusCode::NOT_FOUND, "No paper index yet");
    }
    match crate::reader::paper_detail(&state.config, &q.id) {
        Ok(Some(v)) if !q.force && v["summary_ready"] == true => {
            return Json(json!({
                "paper_id":q.id,"title":v["title"],"summary":v["summary"],"status":"cached"
            }))
            .into_response()
        }
        Ok(Some(_)) => {}
        Ok(None) => return error(StatusCode::NOT_FOUND, "Paper not found"),
        Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    let (_job, g) = match reserve(state.clone(), &q, false) {
        Ok(v) => v,
        Err(e) => return error(StatusCode::CONFLICT, e),
    };
    state.summaries.lock().unwrap().total = 1;
    let result = process(&state, &g, &mut q.model.clone(), &q.id, q.force).await;
    account(&state, &result);
    match result {
        Ok(v) if v["status"] == "failed" => {
            error(StatusCode::BAD_GATEWAY, v["reason"].as_str().unwrap())
        }
        Ok(v) if v["status"] == "skipped" => error(
            StatusCode::UNPROCESSABLE_ENTITY,
            v["reason"].as_str().unwrap(),
        ),
        Ok(v) => Json(v).into_response(),
        Err(e) => error(StatusCode::CONFLICT, e),
    }
}

async fn batch(State(state): State<Arc<AppState>>, Query(q): Query<Options>) -> Response {
    let (job, g) = match reserve(state.clone(), &q, true) {
        Ok(v) => v,
        Err(e) => return error(StatusCode::CONFLICT, e),
    };
    let papers = match catalog(&state.config) {
        Ok(v) => v,
        Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let targets = papers
        .into_iter()
        .filter(|p| {
            if q.retry_failed {
                p["status"] == "failed"
            } else {
                q.force || p["ready"] == false
            }
        })
        .collect::<Vec<_>>();
    let count = targets.len();
    {
        let mut s = state.summaries.lock().unwrap();
        s.total = count;
        if count == 0 {
            s.message = "No summaries to generate.".into();
        }
    }
    tokio::spawn(async move {
        let mut model = q.model;
        for paper in targets {
            if state.summaries.lock().unwrap().stopping
                || !g.matches_active(&state.generation.read().unwrap(), &state.config)
            {
                state.summaries.lock().unwrap().message =
                    "Stopped. Completed summaries were saved.".into();
                break;
            }
            let result = process(
                &state,
                &g,
                &mut model,
                paper["paper_id"].as_str().unwrap(),
                q.force || q.retry_failed,
            )
            .await;
            account(&state, &result);
            if let Err(e) = result {
                state.summaries.lock().unwrap().message = e.to_string();
                break;
            }
            if let Ok(v) = result {
                if v["status"] == "failed" {
                    state.summaries.lock().unwrap().message = format!(
                        "Stopped after a generation failure. {}",
                        v["reason"].as_str().unwrap_or_default()
                    );
                    break;
                }
            }
        }
        drop(job);
    });
    Json(json!({"status":"started","total":count})).into_response()
}
