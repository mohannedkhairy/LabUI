use std::sync::Arc;
use axum::{extract::{Path,Query,State},http::StatusCode,response::{IntoResponse,Response},routing::{get,post},Json,Router};
use serde::Deserialize;
use serde_json::json;
use crate::{AppState,lab::gate};
pub fn routes()->Router<Arc<AppState>>{
    Router::new().route("/recommend/{id}",get(recommend))
        .route("/corpus/refresh/status",get(status)).route("/corpus/refresh/run",post(refresh))
        .route("/corpus/models/status",get(models))
}
#[derive(Deserialize)]
struct Top{top:Option<usize>}
async fn recommend(State(s):State<Arc<AppState>>,Path(id):Path<String>,Query(q):Query<Top>)->Response{
    let top=q.top.unwrap_or(10);
    if !(1..=30).contains(&top){return StatusCode::UNPROCESSABLE_ENTITY.into_response();}
    let p=labui_lab::Paths::from_config(&s.config);
    match labui_lab::tracker::get_manuscript(&p,&id){
        Err(e) if e.not_found=>return (StatusCode::NOT_FOUND,Json(json!({"detail":format!("Manuscript '{id}' not found")}))).into_response(),
        Err(e)=>return crate::lab::lerr(e),_=>{}
    }
    let service=s.journals.clone();
    match tokio::task::spawn_blocking(move||service.recommend(&id,top)).await{
        Ok(Ok(v))=>Json(v).into_response(),
        Ok(Err(e))=>(StatusCode::INTERNAL_SERVER_ERROR,Json(json!({"detail":e.to_string()}))).into_response(),
        Err(e)=>(StatusCode::INTERNAL_SERVER_ERROR,Json(json!({"detail":e.to_string()}))).into_response(),
    }
}
async fn status(State(s):State<Arc<AppState>>)->Json<serde_json::Value>{Json(s.journals.status())}
async fn models(State(s):State<Arc<AppState>>)->Json<serde_json::Value>{Json(s.journals.model_status())}
#[derive(Deserialize)]
struct Refresh{journal_id:Option<String>}
async fn refresh(State(s):State<Arc<AppState>>,Query(q):Query<Refresh>)->Response{
    if let Some(r)=gate(&s){return r;}
    match s.journals.trigger(q.journal_id){
        Ok(started)=>Json(json!({"started":started,"message":if started{"Corpus refresh started."}else{"A refresh is already running."},"status":s.journals.status()})).into_response(),
        Err(e)=>(StatusCode::INTERNAL_SERVER_ERROR,Json(json!({"detail":e.to_string()}))).into_response(),
    }
}
