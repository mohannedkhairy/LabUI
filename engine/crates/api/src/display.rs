//! Read-only display aggregate. Each source degrades independently, including
//! older/fresh libraries with no tasks or findings tables.
use std::sync::Arc;
use axum::{extract::State, routing::get, Json, Router};
use serde_json::{json, Value};
use rusqlite::{Connection, OpenFlags};
use labui_core::Config;
use crate::AppState;

pub fn routes() -> Router<Arc<AppState>> { Router::new().route("/display",get(data)) }
fn rows(c: &Connection, sql: &str) -> anyhow::Result<Vec<Value>> {
    let mut stmt = c.prepare(sql)?;
    let v = stmt.query_map([],labui_lab::row_to_json)?.collect::<Result<Vec<_>,_>>()?;
    Ok(v)
}
fn read(path: &std::path::Path) -> Option<Connection> {
    path.exists().then(|| Connection::open_with_flags(path,OpenFlags::SQLITE_OPEN_READ_ONLY).ok()).flatten()
}
fn lab(cfg: &Config) -> Value {
    let Some(c) = read(&cfg.jfr_db_path()) else {
        return json!({"open_tasks":0,"overdue":0,"planned":0,"running":0,"equipment_count":0,"equipment_attention":0,"tasks":[],"preparation":[]});
    };
    let count = |sql:&str| c.query_row(sql,[],|r|r.get::<_,i64>(0)).unwrap_or(0);
    let mut tasks = rows(&c,"SELECT t.*,m.title AS manuscript_title FROM task t LEFT JOIN manuscript m ON m.id=t.manuscript_id
        WHERE t.status!='done' ORDER BY (t.due_date IS NULL OR t.due_date=''),t.due_date,
        CASE t.priority WHEN 'high' THEN 0 WHEN 'normal' THEN 1 ELSE 2 END,t.position LIMIT 3").unwrap_or_default();
    let today = labui_lab::today_iso();
    for t in &mut tasks {
        t["overdue"]=json!(t["due_date"].as_str().is_some_and(|d| !d.is_empty()&&d<today.as_str()));
        t["href"]=json!(format!("/plan?open=task:{}",t["id"].as_str().unwrap_or("")));
    }
    let mut prep = rows(&c,"SELECT e.*,m.title AS manuscript_title FROM experiment e LEFT JOIN manuscript m ON m.id=e.manuscript_id
        WHERE e.status IN ('planned','in_progress') ORDER BY (e.scheduled_for IS NULL OR e.scheduled_for=''),e.scheduled_for,e.created_at DESC LIMIT 2").unwrap_or_default();
    for e in &mut prep { e["href"]=json!(format!("/plan?open=experiment:{}",e["id"].as_str().unwrap_or(""))); }
    let inventory = labui_lab::equipment::summary(&c).unwrap_or(json!({}));
    json!({"open_tasks":count("SELECT count(*) FROM task WHERE status!='done'"),
        "overdue":c.query_row("SELECT count(*) FROM task WHERE status!='done' AND COALESCE(due_date,'')!='' AND due_date<?",[today],|r|r.get::<_,i64>(0)).unwrap_or(0),
        "planned":count("SELECT count(*) FROM experiment WHERE status='planned'"),
        "running":count("SELECT count(*) FROM experiment WHERE status='in_progress'"),
        "equipment_count":inventory["active"].as_i64().unwrap_or(0),
        "equipment_attention":inventory["attention"].as_i64().unwrap_or(0),"tasks":tasks,"preparation":prep})
}
pub fn payload(state: &AppState) -> Value {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs_f64();
    let cfg=&state.config;
    let stats=labui_knowledge::map::status(cfg).unwrap_or(json!({}));
    let conn=read(&cfg.knowledge_db_path());
    let recent=conn.as_ref().and_then(|c| rows(c,"SELECT c.source,c.target,c.relation,c.conditions,c.quote,c.section_name,p.title,p.year,c.created_at
        FROM kg_claims c JOIN kg_papers p USING(paper_id) ORDER BY c.created_at DESC LIMIT 24").ok()).unwrap_or_default()
        .into_iter().map(|mut v| {v["quote"]=json!(v["quote"].as_str().unwrap_or("").chars().take(500).collect::<String>());v}).collect::<Vec<_>>();
    // The legacy sweep driver is external; do not start or modify it.
    let sweep_dir=cfg.data_dir.parent().unwrap_or(&cfg.data_dir).join("findings-sweep");
    let driver=std::fs::read_to_string(sweep_dir.join("sweep-state.json")).ok().and_then(|s|serde_json::from_str::<Value>(&s).ok());
    let log_remaining=std::fs::File::open(sweep_dir.join("sweep.log")).ok().and_then(|mut f| {
        use std::io::{Read,Seek,SeekFrom};
        let size=f.metadata().ok()?.len();
        f.seek(SeekFrom::Start(size.saturating_sub(8192))).ok()?;
        let mut bytes=Vec::new();f.read_to_end(&mut bytes).ok()?;
        String::from_utf8_lossy(&bytes).split("remaining ").skip(1).filter_map(|s|
            s.chars().take_while(char::is_ascii_digit).collect::<String>().parse::<i64>().ok()).last()
    });
    let remaining=log_remaining.unwrap_or_else(||(stats["passages"].as_i64().unwrap_or(0)-stats["checked_chunks"].as_i64().unwrap_or(0)).max(0));
    let rate=conn.as_ref().and_then(|c|c.query_row("SELECT count(*) FROM kg_attempts WHERE status='ok' AND checked_at>=?",[now-3600.0],|r|r.get::<_,i64>(0)).ok()).unwrap_or(0);
    let eta=if rate>0&&remaining>0 {Some(remaining as f64/rate as f64*3600.0)}else{None};
    json!({"now":now,"knowledge":stats,"job":state.knowledge_state.lock().unwrap().clone(),
        "sweep":{"remaining":remaining,"rate_per_hour":rate,"eta_seconds":eta,"driver":driver},"recent":recent,"lab":lab(cfg)})
}
async fn data(State(s): State<Arc<AppState>>) -> Json<Value> { Json(payload(&s)) }
