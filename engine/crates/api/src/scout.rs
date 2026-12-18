//! /api/scout: keep the Python response contract, including the 202/200 lease
//! distinction. Trigger is explicitly write-gated even when scheduling is off.
use std::sync::Arc;
use axum::{extract::{rejection::JsonRejection, DefaultBodyLimit, Query, State}, http::StatusCode, response::{IntoResponse, Response}, routing::{get,post}, Json, Router};
use serde::Deserialize;
use serde_json::json;
use crate::AppState;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new().route("/scout/status",get(status)).route("/scout/reports",get(reports))
        .route("/scout/papers",get(papers)).route("/scout/run",post(run))
        .route("/scout/settings",get(settings).put(save_settings))
        .layer(DefaultBodyLimit::max(16*1024))
}
fn error(e: anyhow::Error) -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR,Json(json!({"detail":e.to_string()}))).into_response()
}
async fn status(State(s): State<Arc<AppState>>) -> Response {
    match s.scout.status() { Ok(v)=>Json(v).into_response(),Err(e)=>error(e) }
}
async fn settings(State(s): State<Arc<AppState>>) -> Response {
    match s.scout.settings() { Ok(v)=>Json(v).into_response(),Err(e)=>error(e) }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchSettings { search_terms: Vec<String> }
async fn save_settings(State(s): State<Arc<AppState>>, body: Result<Json<SearchSettings>,JsonRejection>) -> Response {
    if !s.config.allow_writes {
        return (StatusCode::CONFLICT,Json(json!({"detail":"Scout settings are read-only"}))).into_response();
    }
    let body=match body {Ok(Json(v))=>v,Err(_)=>return (StatusCode::UNPROCESSABLE_ENTITY,Json(json!({"detail":"Invalid scout search settings"}))).into_response()};
    match s.scout.set_terms(body.search_terms) {
        Ok(v)=>Json(v).into_response(),
        Err(e)=>(StatusCode::UNPROCESSABLE_ENTITY,Json(json!({"detail":e.to_string()}))).into_response(),
    }
}
#[derive(Deserialize)]
struct Paging { limit: Option<usize>, offset: Option<usize>, run_id: Option<i64> }
async fn reports(State(s): State<Arc<AppState>>, Query(q): Query<Paging>) -> Response {
    if q.limit.is_some_and(|l| !(1..=100).contains(&l)) { return StatusCode::UNPROCESSABLE_ENTITY.into_response(); }
    match s.scout.reports(q.limit.unwrap_or(30)) { Ok(v)=>Json(json!({"items":v})).into_response(),Err(e)=>error(e) }
}
async fn papers(State(s): State<Arc<AppState>>, Query(q): Query<Paging>) -> Response {
    if q.limit.is_some_and(|l| !(1..=100).contains(&l)) || q.run_id.is_some_and(|id| id<1) {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    }
    match s.scout.papers(q.run_id,q.limit.unwrap_or(50),q.offset.unwrap_or(0)) { Ok(v)=>Json(v).into_response(),Err(e)=>error(e) }
}
async fn run(State(s): State<Arc<AppState>>) -> Response {
    if !s.config.allow_writes {
        return (StatusCode::CONFLICT,Json(json!({"detail":"writes disabled: adopt the library in the setup wizard first"}))).into_response();
    }
    match s.scout.trigger(false) {
        Ok(Some(id)) => (StatusCode::ACCEPTED, Json(json!({"started":true,"run_id":id,"running":true}))).into_response(),
        Ok(None) => match s.scout.status() {
            Ok(state) => Json(json!({"started":false,"run_id":null,"running":state["running"]})).into_response(),
            Err(e) => error(e),
        },
        Err(e)=>error(e),
    }
}
