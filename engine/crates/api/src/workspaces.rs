//! Read-only workspace overviews from web/workspace_routes.py.
mod search;
use std::{path::PathBuf, sync::Arc};

use anyhow::Result;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use labui_core::Config;
use labui_lab::{equipment, planner::rows, tracker};
use rusqlite::Connection;
use serde_json::{json, Value};

use crate::AppState;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/workspaces/search", get(search::read))
        .route("/workspaces/{space}", get(read))
}

async fn read(State(state): State<Arc<AppState>>, Path(space): Path<String>) -> Response {
    let snapshot = match space.as_str() {
        "lab" => lab,
        "research" => research,
        "writing" => writing,
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let cfg = state.config.clone();
    match tokio::task::spawn_blocking(move || snapshot(&cfg)).await {
        Ok(Ok(data)) => Json(data).into_response(),
        result => {
            tracing::warn!(%space, ?result, "workspace overview unavailable");
            (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"detail":"Workspace overview could not be loaded."}))).into_response()
        }
    }
}

// Hold a consistent snapshot for the counts and lists from each store. Missing
// stores are normal on first launch. Never create one during navigation.
fn store(path: PathBuf) -> Result<Option<Connection>> {
    if !path.try_exists()? {
        return Ok(None);
    }
    let c = labui_core::db::open_readonly(&path)?;
    c.execute_batch("BEGIN")?;
    Ok(Some(c))
}

fn has(c: &Connection, table: &str) -> Result<bool> {
    Ok(c.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?)",
        [table], |r| r.get(0))?)
}

fn count(c: &Connection, sql: &str) -> Result<i64> {
    Ok(c.query_row(sql, [], |r| r.get(0))?)
}

fn lab(cfg: &Config) -> Result<Value> {
    let mut data = json!({"space":"lab", "open_tasks":0, "overdue":0, "planned":0, "running":0,
        "equipment_count":0, "equipment_attention":0, "tasks":[], "preparation":[], "results":[]});
    let Some(c) = store(cfg.jfr_db_path())? else { return Ok(data) };
    let today = chrono::Local::now().date_naive().to_string();
    let inventory = equipment::summary(&c)?;
    data["equipment_count"] = inventory["active"].clone();
    data["equipment_attention"] = inventory["attention"].clone();
    data["open_tasks"] = count(&c, "SELECT count(*) FROM task WHERE status!='done'")?.into();
    data["overdue"] = c.query_row(
        "SELECT count(*) FROM task WHERE status!='done' AND due_date!='' AND due_date<?",
        [&today], |r| r.get::<_, i64>(0))?.into();
    data["planned"] = count(&c, "SELECT count(*) FROM experiment WHERE status='planned'")?.into();
    data["running"] = count(&c, "SELECT count(*) FROM experiment WHERE status='in_progress'")?.into();
    data["tasks"] = rows(&c,
        "SELECT t.id,t.title,t.due_date,t.priority,m.title AS manuscript_title,
            coalesce(t.due_date!='' AND t.due_date<?,0) AS overdue
         FROM task t LEFT JOIN manuscript m ON m.id=t.manuscript_id WHERE t.status!='done'
         ORDER BY (t.due_date IS NULL OR t.due_date=''),t.due_date,
            CASE t.priority WHEN 'high' THEN 0 WHEN 'normal' THEN 1 ELSE 2 END,t.position,t.id LIMIT 5",
        [today])?.into();
    data["preparation"] = rows(&c,
        "SELECT e.id,e.name,e.scheduled_for,e.equipment,e.status,m.title AS manuscript_title
         FROM experiment e LEFT JOIN manuscript m ON m.id=e.manuscript_id
         WHERE e.status IN ('planned','in_progress')
         ORDER BY (e.scheduled_for IS NULL OR e.scheduled_for=''),e.scheduled_for,e.created_at DESC,e.id LIMIT 5",
        [])?.into();
    data["results"] = rows(&c,
        "SELECT e.id,e.name,e.ran_on,coalesce(e.results_md,'')!='' AS has_results,m.title AS manuscript_title
         FROM experiment e LEFT JOIN manuscript m ON m.id=e.manuscript_id
         WHERE e.status='done' ORDER BY coalesce(e.ran_on,e.updated_at) DESC,e.id LIMIT 3", [])?.into();
    Ok(data)
}

fn research(cfg: &Config) -> Result<Value> {
    let agents = labui_chat::agents::all_agents();
    let shortcuts = ["gaps", "evidence", "matrix"].map(|id| {
        let agent = &agents[id];
        json!({"id":id, "name":agent.name, "description":agent.description})
    });
    let mut data = json!({"space":"research", "paper_count":0, "session_count":0, "memory_count":0,
        "sessions":[], "findings":[], "agents":shortcuts});
    if let Some(c) = store(cfg.rag_db_path())? {
        if has(&c, "papers")? {
            data["paper_count"] = count(&c, "SELECT count(*) FROM papers")?.into();
        }
    }
    if let Some(c) = store(cfg.rag_data_dir().join("memory.db"))? {
        // Sessions and memories are initialized independently.
        if has(&c, "sessions")? {
            data["session_count"] = count(&c, "SELECT count(*) FROM sessions")?.into();
            data["sessions"] = rows(&c,
                "SELECT session_id,title,agent_id,turn_count FROM sessions ORDER BY updated_at DESC,session_id LIMIT 4",
                [])?.into();
        }
        if has(&c, "memories")? {
            data["memory_count"] = count(&c, "SELECT count(*) FROM memories")?.into();
            data["findings"] = rows(&c,
                "SELECT substr(content,1,480) AS content,memory_type FROM memories ORDER BY created_at DESC LIMIT 3",
                [])?.into();
        }
    }
    Ok(data)
}

fn writing(cfg: &Config) -> Result<Value> {
    let mut data = json!({"space":"writing", "project_count":0, "manuscript_count":0, "active_count":0,
        "published_count":0, "in_progress_count":0, "projects":[], "manuscripts":[], "submissions":[]});
    if let Some(c) = store(cfg.manuscripts_db_path())? {
        if has(&c, "writing_projects")? {
            data["project_count"] = count(&c, "SELECT count(*) FROM writing_projects")?.into();
            data["projects"] = rows(&c,
                "SELECT p.id,p.title,(SELECT count(*) FROM writing_files f WHERE f.project_id=p.id) AS section_count
                 FROM writing_projects p ORDER BY p.updated_at DESC,p.id LIMIT 5", [])?.into();
        }
    }
    if let Some(c) = store(cfg.jfr_db_path())? {
        let (total, published): (i64, i64) = c.query_row(
            &format!("SELECT count(*), coalesce(sum({}), 0) FROM manuscript m", tracker::IS_PUBLISHED),
            [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        data["manuscript_count"] = total.into();
        data["published_count"] = published.into();
        data["in_progress_count"] = (total - published).into();
        data["manuscripts"] = rows(&c, &format!(
            "SELECT m.id,m.title,{} AS is_published FROM manuscript m ORDER BY m.updated_at DESC,m.id LIMIT 3",
            tracker::IS_PUBLISHED), [])?.into();
        data["active_count"] = c.query_row(
            "SELECT count(*) FROM submission WHERE current_state NOT IN (?,?,?,?)",
            tracker::TERMINAL_STATES, |r| r.get::<_, i64>(0))?.into();
        let mut submissions = rows(&c,
            "SELECT s.id,s.current_state,m.title,j.name AS journal_name FROM submission s
             JOIN manuscript m ON m.id=s.manuscript_id JOIN journal j ON j.id=s.journal_id
             WHERE s.current_state NOT IN (?,?,?,?) ORDER BY s.updated_at DESC,s.id LIMIT 4",
            tracker::TERMINAL_STATES)?;
        for item in &mut submissions {
            item["state_label"] = tracker::state_label(item["current_state"].as_str().unwrap_or_default()).into();
        }
        data["submissions"] = submissions.into();
    }
    Ok(data)
}
