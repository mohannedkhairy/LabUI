//! /api/rag/knowledge/* — port of knowledge_routes.py (status, map, node,
//! build/extract jobs with cancel, export json/csv).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use axum::extract::{Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::AppState;

#[derive(Default, Clone, serde::Serialize)]
pub struct JobState {
    pub running: bool,
    pub kind: Option<String>,
    pub done: usize,
    pub total: usize,
    pub message: String,
    pub error: Option<String>,
    pub result: Option<Value>,
}

pub struct Jobs {
    pub state: Arc<Mutex<JobState>>,
    pub cancel: Arc<AtomicBool>,
}

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/knowledge/status", get(status))
        .route("/knowledge", get(map))
        .route("/knowledge/node", get(node))
        .route("/knowledge/build", post(build))
        .route("/knowledge/extract", post(extract))
        .route("/knowledge/cancel", post(cancel))
        .route("/knowledge/export", get(export))
}

fn jobs(state: &AppState) -> Jobs {
    Jobs { state: state.knowledge_state.clone(), cancel: state.knowledge_cancel.clone() }
}

async fn status(State(state): State<Arc<AppState>>) -> Response {
    match labui_knowledge::map::status(&state.config) {
        Ok(mut s) => {
            s["job"] = json!(jobs(&state).state.lock().unwrap().clone());
            s["categories"] = json!(labui_knowledge::category_colors()
                .into_iter()
                .filter(|(c, _)| *c != "Paper")
                .map(|(c, _)| c)
                .collect::<Vec<_>>());
            Json(s).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"detail": e.to_string()}))).into_response(),
    }
}

#[derive(Deserialize, Default)]
struct MapQuery {
    #[serde(default)]
    q: String,
    #[serde(default)]
    focus: String,
    #[serde(default)]
    category: String,
    year_from: Option<i64>,
    year_to: Option<i64>,
    #[serde(default = "two")]
    min_papers: usize,
    #[serde(default = "thirtysix")]
    limit: usize,
}

fn two() -> usize {
    2
}
fn thirtysix() -> usize {
    36
}

fn validate_scope(category: &str, year_from: Option<i64>, year_to: Option<i64>) -> Result<(), Response> {
    if [year_from, year_to].into_iter().flatten().any(|year| !(1600..=2200).contains(&year)) {
        return Err((StatusCode::UNPROCESSABLE_ENTITY, Json(json!({"detail": "Years must be between 1600 and 2200."}))).into_response());
    }
    if !category.is_empty()
        && !labui_knowledge::category_colors().iter().any(|(c, _)| *c == category)
    {
        return Err((StatusCode::UNPROCESSABLE_ENTITY, Json(json!({"detail": "Unknown topic category."}))).into_response());
    }
    if let (Some(a), Some(b)) = (year_from, year_to) {
        if a > b {
            return Err((StatusCode::UNPROCESSABLE_ENTITY, Json(json!({"detail": "The first year must be before the last year."}))).into_response());
        }
    }
    Ok(())
}

async fn map(State(state): State<Arc<AppState>>, Query(q): Query<MapQuery>) -> Response {
    if let Err(r) = validate_scope(&q.category, q.year_from, q.year_to) {
        return r;
    }
    match labui_knowledge::map::research_map(
        &state.config,
        &q.q,
        &q.focus,
        &q.category,
        q.year_from,
        q.year_to,
        q.min_papers.clamp(1, 100),
        q.limit.clamp(8, 80),
    ) {
        Ok(v) => Json(v).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"detail": e.to_string()}))).into_response(),
    }
}

#[derive(Deserialize)]
struct NodeQuery {
    id: String,
    #[serde(default)]
    q: String,
    year_from: Option<i64>,
    year_to: Option<i64>,
    #[serde(default)]
    paper_offset: usize,
}

async fn node(State(state): State<Arc<AppState>>, Query(q): Query<NodeQuery>) -> Response {
    if let Err(r) = validate_scope("", q.year_from, q.year_to) {
        return r;
    }
    if !state.config.knowledge_db_path().exists() {
        return (StatusCode::NOT_FOUND, Json(json!({"detail": "Refresh the map to index the library first."}))).into_response();
    }
    match labui_knowledge::map::inspect_node(&state.config, &q.id, &q.q, q.year_from, q.year_to, q.paper_offset, 20) {
        Ok(v) => Json(v).into_response(),
        Err(e) => (StatusCode::NOT_FOUND, Json(json!({"detail": e.to_string()}))).into_response(),
    }
}

fn start_job(state: &Arc<AppState>, kind: &str) -> Result<(), Response> {
    let j = jobs(state);
    let mut s = j.state.lock().unwrap();
    if s.running {
        return Err((StatusCode::CONFLICT, Json(json!({"detail": "A research-map update is already running."}))).into_response());
    }
    j.cancel.store(false, Ordering::SeqCst);
    *s = JobState {
        running: true,
        kind: Some(kind.to_string()),
        message: "Starting…".into(),
        ..Default::default()
    };
    Ok(())
}

async fn build(State(state): State<Arc<AppState>>) -> Response {
    if !state.config.rag_db_path().exists() {
        return (StatusCode::CONFLICT, Json(json!({"detail": "Add papers to the library before refreshing the map."}))).into_response();
    }
    if !state.config.allow_writes {
        return (StatusCode::CONFLICT, Json(json!({"detail": "writes disabled: adopt the library in the setup wizard first"}))).into_response();
    }
    if let Err(r) = start_job(&state, "index") {
        return r;
    }
    let cfg = state.config.clone();
    let st = state.knowledge_state();
    let st2 = st.clone();
    tokio::spawn(async move {
        let result = tokio::task::spawn_blocking(move || {
            labui_knowledge::map::build_index(&cfg, None, &|done, total| {
                let mut s = st2.lock().unwrap();
                s.done = done;
                s.total = total;
                s.message = format!("Mapping paper {done} of {total}");
            })
        })
        .await;
        let mut s = st.lock().unwrap();
        s.running = false;
        match result {
            Ok(Ok(stats)) => {
                s.message = format!(
                    "Map updated: {} papers connected through {} topics.",
                    stats["mapped_papers"], stats["topics"]
                );
                s.result = Some(stats);
            }
            Ok(Err(e)) => {
                s.error = Some(e.to_string());
                s.message = "Update stopped. Saved work is retained; retry to continue.".into();
            }
            Err(e) => {
                s.error = Some(e.to_string());
                s.message = "Update stopped. Saved work is retained; retry to continue.".into();
            }
        }
    });
    (StatusCode::ACCEPTED, Json(json!({"status": "started", "job": jobs(&state).state.lock().unwrap().clone()}))).into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExtractBody {
    #[serde(default)]
    paper_ids: Option<Vec<String>>,
    #[serde(default)]
    topic_id: Option<String>,
    #[serde(default = "twelve")]
    max_chunks: usize,
    gen_scope: Option<String>,
    gen_model: Option<String>,
    #[serde(default)]
    q: String,
    year_from: Option<i64>,
    year_to: Option<i64>,
}

fn twelve() -> usize {
    12
}

async fn extract(State(state): State<Arc<AppState>>, Json(body): Json<ExtractBody>) -> Response {
    if !(1..=60).contains(&body.max_chunks) || body.paper_ids.as_ref().is_some_and(|ids| ids.len() > 2000) {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({"detail":"Select at most 2,000 papers and 1–60 passages."}))).into_response();
    }
    if !state.config.knowledge_db_path().exists() {
        return (StatusCode::CONFLICT, Json(json!({"detail": "Refresh the map before extracting findings."}))).into_response();
    }
    if !state.config.allow_writes {
        return (StatusCode::CONFLICT, Json(json!({"detail": "writes disabled: adopt the library in the setup wizard first"}))).into_response();
    }
    if let Some(tid) = &body.topic_id {
        if !labui_knowledge::topic_by_id().contains_key(tid) {
            return (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({"detail": "Unknown topic."}))).into_response();
        }
    }
    if let Err(r) = validate_scope("", body.year_from, body.year_to) { return r; }
    let mut paper_ids = body.paper_ids;
    if !body.q.trim().is_empty() || body.year_from.is_some() || body.year_to.is_some() {
        let scope = labui_knowledge::map::connect(&state.config, false).and_then(|conn| {
            conn.execute_batch("BEGIN")?;
            labui_knowledge::map::scope(&conn, &body.q, body.year_from, body.year_to)
        });
        let Ok((papers, _)) = scope else {
            return (StatusCode::CONFLICT, Json(json!({"detail":"Cannot resolve the filtered paper selection."}))).into_response();
        };
        paper_ids = Some(match paper_ids {
            Some(ids) => ids.into_iter().filter(|id| papers.contains_key(id)).collect(),
            None => papers.into_keys().collect(),
        });
    }
    let generator=state.generator();
    if let Err(e)=generator.ensure_background() {
        return (StatusCode::CONFLICT,Json(json!({"detail":e.to_string()}))).into_response();
    }
    if body.gen_scope.as_ref().is_some_and(|scope| *scope != generator.selection_scope())
        || (generator.profile.provider.cloud() &&
            (body.gen_scope.is_none() || body.gen_model.as_ref() != Some(&generator.profile.model))) {
        return (StatusCode::CONFLICT,Json(json!({"detail":"Refresh the generation provider and model before extracting findings."}))).into_response();
    }
    let model=match generator.resolve_default().await {
        Ok(m) if !m.is_empty()=>m,
        Ok(_)=>return (StatusCode::SERVICE_UNAVAILABLE,Json(json!({"detail":"Choose a generation model before extracting findings."}))).into_response(),
        Err(e)=>return (StatusCode::SERVICE_UNAVAILABLE,Json(json!({"detail":e.to_string()}))).into_response(),
    };
    {
        // A settings save can happen while resolving the default model. Hold
        // this lock until cancellation is armed for the new batch.
        let store = state.generation.read().unwrap();
        if !generator.matches_active(&store, &state.config) {
            return (StatusCode::CONFLICT,Json(json!({"detail":"Generation settings changed. Start extraction again."}))).into_response();
        }
        if let Err(r) = start_job(&state, "findings") { return r; }
    }
    let cfg = state.config.clone();
    let st = state.knowledge_state();
    let cancel = state.knowledge_cancel();
    tokio::spawn(async move {
        let progress_st = st.clone();
        let stats = labui_knowledge::findings::extract_findings_with_client(
            &cfg,
            &generator,
            &model,
            paper_ids.as_deref(),
            body.topic_id.as_deref(),
            body.max_chunks,
            &|s| {
                let mut j = progress_st.lock().unwrap();
                j.done = s.checked;
                j.total = s.total;
                j.message = format!(
                    "Checked {}/{} passages · {} findings · {} rejected{}",
                    s.checked,
                    s.total,
                    s.accepted,
                    s.rejected,
                    if s.errors > 0 { format!(" · {} errors", s.errors) } else { String::new() }
                );
            },
            &cancel,
        )
        .await;
        let mut j = st.lock().unwrap();
        j.running = false;
        match stats {
            Ok(s) => {
                let prefix = if s.cancelled { "Stopped after" } else { "Finished:" };
                let mut msg = format!(
                    "{prefix} {} passages, {} source-checked findings; {} passages remain.",
                    s.checked, s.accepted, s.remaining
                );
                if s.errors > 0 {
                    msg += &format!(" {} passages errored (retryable; see kg_attempts status='error').", s.errors);
                }
                j.message = msg;
                j.result = Some(json!(s));
            }
            Err(e) => {
                j.error = Some(e.to_string());
                j.message = "Update stopped. Saved work is retained; retry to continue.".into();
            }
        }
    });
    (StatusCode::ACCEPTED, Json(json!({"status": "started", "job": jobs(&state).state.lock().unwrap().clone()}))).into_response()
}

pub(crate) fn stop_findings(state: &AppState) -> JobState {
    let mut job = state.knowledge_state.lock().unwrap();
    if job.running && job.kind.as_deref() == Some("findings") {
        state.knowledge_cancel.store(true, Ordering::SeqCst);
        job.message = "Stopping after the current passage; saved findings will remain.".into();
    }
    job.clone()
}

async fn cancel(State(state): State<Arc<AppState>>) -> Json<Value> {
    Json(json!({"job": stop_findings(&state)}))
}

#[derive(Deserialize)]
struct ExportQuery {
    #[serde(default = "json_fmt")]
    format: String,
    #[serde(default)]
    q: String,
    #[serde(default)]
    focus: String,
    year_from: Option<i64>,
    year_to: Option<i64>,
}

fn json_fmt() -> String {
    "json".into()
}

async fn export(State(state): State<Arc<AppState>>, Query(q): Query<ExportQuery>) -> Response {
    if !matches!(q.format.as_str(), "json" | "csv") || q.q.chars().count() > 200 {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({"detail":"Use JSON or CSV and at most 200 search characters."}))).into_response();
    }
    if let Err(r) = validate_scope("", q.year_from, q.year_to) {
        return r;
    }
    if !state.config.knowledge_db_path().exists() {
        return (StatusCode::NOT_FOUND, Json(json!({"detail": "Refresh the map first."}))).into_response();
    }
    match export_snapshot(&state.config, &q) {
        Ok(response) => response,
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"detail":"Could not read the complete research evidence. No file was exported."}))).into_response(),
    }
}

fn export_snapshot(cfg: &labui_core::Config, q: &ExportQuery) -> anyhow::Result<Response> {
    let conn = labui_knowledge::map::connect(cfg, false)?;
    conn.execute_batch("BEGIN")?;
    let (papers, memberships) = labui_knowledge::map::focused_scope(&conn, &q.q, &q.focus, q.year_from, q.year_to)?;
    let fields = [
        "paper_id", "citation_key", "title", "source", "relation", "target", "conditions", "quote",
        "section_name", "page_start", "page_end", "chunk_id", "model",
    ];
    let mut claims: Vec<Value> = Vec::new();
    let mut stmt = conn
        .prepare("SELECT c.*,p.citation_key,p.title FROM kg_claims c JOIN kg_papers p USING(paper_id) ORDER BY c.paper_id,c.claim_id")?;
    let cols: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let mut m = serde_json::Map::new();
        for (i, c) in cols.iter().enumerate() {
            m.insert(c.clone(), labui_knowledge::map::sql_val(row, i)?);
        }
        let v = Value::Object(m);
        if papers.contains_key(v["paper_id"].as_str().unwrap_or("")) {
            let filtered: serde_json::Map<String, Value> = fields
                .iter()
                .map(|f| (f.to_string(), v[*f].clone()))
                .collect();
            claims.push(Value::Object(filtered));
        }
    }
    let disposition = format!("attachment; filename=\"research-evidence.{}\"", q.format);
    if q.format == "csv" {
        let mut out = String::new();
        out.push_str(&fields.join(","));
        out.push('\n');
        for c in &claims {
            let cells: Vec<String> = fields
                .iter()
                .map(|f| {
                    let s = match &c[*f] {
                        Value::String(s) => s.clone(),
                        Value::Null => String::new(),
                        other => other.to_string(),
                    };
                    // spreadsheet formula injection guard (Python parity)
                    let s = if s.trim_start().starts_with(['=', '+', '-', '@']) { format!("'{s}") } else { s };
                    format!("\"{}\"", s.replace('"', "\"\""))
                })
                .collect();
            out.push_str(&cells.join(","));
            out.push('\n');
        }
        return Ok((
            StatusCode::OK,
            [(header::CONTENT_DISPOSITION, disposition), (header::CACHE_CONTROL, "private, no-store".into()), (header::CONTENT_TYPE, "text/csv".into())],
            out,
        )
            .into_response());
    }
    let topics = labui_knowledge::topic_by_id();
    let data = json!({
        "meaning": "Topics are explicit mentions. Findings are model interpretations with verified source quotes; compare conditions before drawing conclusions.",
        "papers": papers.values().map(|p| {
            let mut m = p.as_object().unwrap().clone();
            m.remove("fingerprint");
            Value::Object(m)
        }).collect::<Vec<_>>(),
        "topics": memberships.iter().map(|(tid, values)| {
            let mut t = topics[tid].clone();
            let mut ids: Vec<&String> = values.keys().collect();
            ids.sort();
            t["paper_ids"] = json!(ids);
            t
        }).collect::<Vec<_>>(),
        "claims": claims,
    });
    Ok((
        StatusCode::OK,
        [(header::CONTENT_DISPOSITION, disposition), (header::CACHE_CONTROL, "private, no-store".into()), (header::CONTENT_TYPE, "application/json".into())],
        serde_json::to_string_pretty(&data)?,
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use labui_knowledge::{findings, map};
    use labui_core::Config;

    #[tokio::test]
    async fn refresh_and_extraction_roll_back_and_only_invalidate_changed_evidence() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut cfg = Config::standalone(dir.path().to_path_buf());
        std::fs::create_dir_all(cfg.rag_db_path().parent().unwrap())?;
        let source = labui_core::db::open_rw(&cfg.rag_db_path())?;
        source.execute_batch("CREATE TABLE papers(paper_id,title,authors,year,doi,abstract);
            CREATE TABLE chunks(chunk_id,paper_id,section_name,page_start,page_end,position,text);
            INSERT INTO papers VALUES('p','Original','Lee',2024,NULL,'');")?;
        let quote = "Bulk nanobubbles were associated with surface nanobubbles in the independent observations reported in this study.";
        let text = format!("{} {quote}", "研究".repeat(200));
        source.execute("INSERT INTO chunks VALUES('c','p','Results',1,2,0,?)", [&text])?;
        let refresh = || map::build_index(&cfg, None, &|_,_| {});
        refresh()?;
        let dest = map::connect(&cfg, true)?;
        let snippet: String = dest.query_row("SELECT quote FROM kg_mentions LIMIT 1", [], |r| r.get(0))?;
        assert!(snippet.contains("bulk nanobubbles"));
        source.execute_batch("UPDATE papers SET title='Corrected'; UPDATE chunks SET page_start=2")?;
        dest.execute_batch("CREATE TRIGGER fail_mentions BEFORE INSERT ON kg_mentions
            BEGIN SELECT RAISE(ABORT,'simulated storage error'); END;")?;
        assert!(refresh().is_err());
        assert_eq!(dest.query_row("SELECT title FROM kg_papers", [], |r| r.get::<_,String>(0))?, "Original");
        assert_eq!(map::stats(&dest)?["topics"], 2);
        dest.execute_batch("DROP TRIGGER fail_mentions")?;

        let server = Router::new().route("/v1/chat/completions", post(move || async move {
            let answer = json!({"claims":[{"source":"Bulk nanobubbles","target":"surface nanobubbles",
                "quote":quote,"relation":"associated_with","conditions":""}]});
            Json(json!({"choices":[{"finish_reason":"stop","message":{"content":answer.to_string()}}]}))
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        cfg.lm_studio_url = format!("http://{}/v1", listener.local_addr()?);
        let task = tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
        let stop = AtomicBool::new(false);
        let run = |model| findings::extract_findings(&cfg, model, None, None, 1, &|_| {}, &stop);
        assert_eq!(run("original-model").await?.accepted, 1);
        dest.execute_batch("CREATE TRIGGER fail_checkpoint BEFORE INSERT ON kg_attempts
            BEGIN SELECT RAISE(ABORT,'simulated storage error'); END;")?;
        assert!(run("new-model").await.is_err());
        task.abort();
        dest.execute_batch("DROP TRIGGER fail_checkpoint")?;
        source.execute_batch("UPDATE chunks SET page_start=3, page_end=4")?;
        map::build_index(&cfg, None, &|_,_| {})?;
        let saved: (String, i64, String) = dest.query_row(
            "SELECT c.model,c.page_start,a.model FROM kg_claims c JOIN kg_attempts a USING(chunk_id)",
            [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        assert_eq!(saved, ("original-model".into(), 3, "original-model".into()));
        source.execute_batch("UPDATE chunks SET text='Changed source text'")?;
        map::build_index(&cfg, None, &|_,_| {})?;
        assert_eq!(map::stats(&dest)?["findings"], 0);
        assert_eq!(map::stats(&dest)?["checked_chunks"], 0);
        Ok(())
    }
}
