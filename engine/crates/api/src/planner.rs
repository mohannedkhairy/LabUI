use std::sync::Arc;
use axum::{extract::{Path,Query,State},http::StatusCode,response::{IntoResponse,Response},routing::{get,patch},Json,Router};
use serde::Deserialize;
use serde_json::{json,Value};
use labui_lab::{planner as p,Paths};
use crate::{AppState,lab::{gate,lerr}};

mod drafts;
pub fn routes()->Router<Arc<AppState>>{
    Router::new().merge(drafts::routes()).route("/tasks",get(tasks).post(task_create))
        .route("/tasks/{id}",get(task_get).put(task_update).delete(task_delete))
        .route("/tasks/{id}/status",patch(task_status))
        .route("/experiments",get(experiments).post(experiment_create))
        .route("/experiments/upcoming",get(upcoming))
        .route("/experiments/{id}",get(experiment_get).put(experiment_update).delete(experiment_delete))
        .route("/plan/items",get(items)).route("/plan/{kind}/{id}",patch(move_item))
        .route("/mentions/search",get(mentions))
}
fn result(r:labui_lab::LResult<Value>)->Response{
    match r {
        Ok(v)=>Json(v).into_response(),
        Err(e) if e.msg==p::STALE=>(StatusCode::CONFLICT,Json(json!({"detail":e.msg}))).into_response(),
        Err(e)=>lerr(e),
    }
}
fn list_result(r:labui_lab::LResult<Vec<Value>>)->Response{result(r.map(|v|json!(v)))}
fn paths(s:&AppState)->Paths{Paths::from_config(&s.config)}
#[derive(Deserialize,Default)]
struct Filter{
    #[serde(default)] status:String,
    #[serde(default)] manuscript_id:String,
    #[serde(default)] experiment_id:String,
}
async fn tasks(State(s):State<Arc<AppState>>,Query(f):Query<Filter>)->Response{
    list_result(p::list(&paths(&s),false,&f.manuscript_id,&f.status,&f.experiment_id,false))
}
async fn experiments(State(s):State<Arc<AppState>>,Query(f):Query<Filter>)->Response{
    list_result(p::list(&paths(&s),true,&f.manuscript_id,&f.status,"",false))
}
async fn upcoming(State(s):State<Arc<AppState>>)->Response{list_result(p::list(&paths(&s),true,"","","",true))}
async fn task_get(State(s):State<Arc<AppState>>,Path(id):Path<String>)->Response{result(p::snapshot(&paths(&s),&id,false))}
async fn experiment_get(State(s):State<Arc<AppState>>,Path(id):Path<String>)->Response{result(p::snapshot(&paths(&s),&id,true))}
async fn task_create(State(s):State<Arc<AppState>>,Json(v):Json<p::TaskBody>)->Response{
    if let Some(r)=gate(&s){return r;}
    match p::save_task(&paths(&s),None,&v){Ok(v)=>(StatusCode::CREATED,Json(v)).into_response(),Err(e)=>lerr(e)}
}
async fn task_update(State(s):State<Arc<AppState>>,Path(id):Path<String>,Json(v):Json<p::TaskBody>)->Response{
    if let Some(r)=gate(&s){return r;}
    if v.base_revision.is_none() {
        return (StatusCode::PRECONDITION_REQUIRED,Json(json!({"detail":"Reopen the updated planner before editing."}))).into_response();
    }
    result(p::save_task(&paths(&s),Some(&id),&v).map(|_|json!({"ok":true})))
}
#[derive(Deserialize)]
struct TaskStatus{status:String}
async fn task_status(State(s):State<Arc<AppState>>,Path(id):Path<String>,Json(v):Json<TaskStatus>)->Response{
    if let Some(r)=gate(&s){return r;}
    result(p::task_status(&paths(&s),&id,&v.status).map(|_|json!({"ok":true})))
}
async fn task_delete(State(s):State<Arc<AppState>>,Path(id):Path<String>)->Response{
    if let Some(r)=gate(&s){return r;}
    result(p::delete(&paths(&s),&s.config.notes_dir(),&id,false).map(|_|json!({"ok":true})))
}
async fn experiment_create(State(s):State<Arc<AppState>>,Json(v):Json<p::ExperimentBody>)->Response{
    if let Some(r)=gate(&s){return r;}
    match p::save_experiment(&paths(&s),&s.config.notes_dir(),None,&v){
        Ok(v)=>(StatusCode::CREATED,Json(v)).into_response(),Err(e)=>lerr(e)}
}
async fn experiment_update(State(s):State<Arc<AppState>>,Path(id):Path<String>,Json(v):Json<p::ExperimentBody>)->Response{
    if let Some(r)=gate(&s){return r;}
    if v.base_revision.is_none() {
        return (StatusCode::PRECONDITION_REQUIRED,Json(json!({"detail":"Reopen the updated planner before editing."}))).into_response();
    }
    result(p::save_experiment(&paths(&s),&s.config.notes_dir(),Some(&id),&v))
}
async fn experiment_delete(State(s):State<Arc<AppState>>,Path(id):Path<String>)->Response{
    if let Some(r)=gate(&s){return r;}
    result(p::delete(&paths(&s),&s.config.notes_dir(),&id,true).map(|_|json!({"ok":true})))
}
async fn items(State(s):State<Arc<AppState>>)->Response{result(p::items(&paths(&s)))}
async fn move_item(State(s):State<Arc<AppState>>,Path((kind,id)):Path<(String,String)>,Json(v):Json<Value>)->Response{
    if let Some(r)=gate(&s){return r;}
    result(p::move_item(&paths(&s),&kind,&id,&v))
}

#[derive(Deserialize)]
struct MentionQuery{#[serde(default)] q:String,limit:Option<usize>}
async fn mentions(State(s):State<Arc<AppState>>,Query(q):Query<MentionQuery>)->Response{
    let limit=q.limit.unwrap_or(6).clamp(1,20);let query=q.q.trim();let like=format!("%{query}%");
    let mut hits=Vec::new();
    if let Ok(c)=labui_lab::open(&paths(&s)){
        for (table,title,order) in [("manuscript","title","updated_at"),("experiment","name","created_at"),("task","title","created_at")]{
            if let Ok(v)=p::rows(&c,&format!("SELECT id,{title} AS title FROM {table} WHERE {title} LIKE ? ORDER BY {order} DESC LIMIT ?"),
                rusqlite::params![like,limit as i64]){
                hits.extend(v.iter().map(|v|json!({"type":table,"id":v["id"],"title":v["title"]})));
            }
        }
    }
    if s.config.rag_db_path().exists(){
        if let Ok(c)=labui_core::db::open_readonly(&s.config.rag_db_path()){
            if let Ok(v)=p::rows(&c,"SELECT paper_id,title FROM papers WHERE title LIKE ? ORDER BY rowid DESC LIMIT ?",rusqlite::params![like,limit as i64]){
                hits.extend(v.iter().map(|v|json!({"type":"paper","id":v["paper_id"],"title":v["title"].as_str().filter(|s|!s.is_empty()).unwrap_or(v["paper_id"].as_str().unwrap_or(""))})));
            }
        }
    }
    let memory=s.config.rag_data_dir().join("memory.db");
    if memory.exists(){
        if let Ok(c)=labui_core::db::open_readonly(&memory){
            if let Ok(v)=p::rows(&c,"SELECT memory_id,content FROM memories ORDER BY created_at DESC LIMIT 300",[]){
                hits.extend(v.iter().filter(|v|sval(v,"content").to_lowercase().contains(&query.to_lowercase())).take(limit).map(|v|{
                    let content=sval(v,"content");json!({"type":"memory","id":v["memory_id"],"title":format!("{}{}",content.chars().take(80).collect::<String>(),if content.chars().count()>80{"…"}else{""})})
                }));
            }
        }
    }
    if let Ok(notes)=labui_lab::notes::list(&s.config.notes_dir()){
        hits.extend(notes.iter().filter(|v|sval(v,"title").to_lowercase().contains(&query.to_lowercase())).take(limit)
            .map(|v|json!({"type":"note","id":v["id"],"title":v["title"]})));
    }
    hits.truncate(40);Json(json!({"results":hits})).into_response()
}
fn sval<'a>(v:&'a Value,k:&str)->&'a str{v[k].as_str().unwrap_or("")}
