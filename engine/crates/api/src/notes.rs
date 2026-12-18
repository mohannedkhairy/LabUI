use std::sync::Arc;
use axum::{extract::{Path,State},http::StatusCode,response::{IntoResponse,Response},routing::get,Json,Router};
use serde::Deserialize;
use serde_json::{json,Value};
use labui_lab::{notes as n,Paths,LabError};
use crate::{AppState,lab::{gate,lerr}};
pub fn routes()->Router<Arc<AppState>>{
    Router::new().route("/notes",get(list).post(create))
        .route("/notes/folders",get(folders).post(folder_create))
        .route("/notes/folders/{id}",axum::routing::put(folder_update).delete(folder_delete))
        .route("/notes/{id}",get(get_note).put(update).delete(delete))
        .route("/notes/{id}/folder",axum::routing::patch(move_folder))
}
fn error(e:LabError)->Response{if e.msg=="invalid id"{(StatusCode::BAD_REQUEST,Json(json!({"detail":e.msg}))).into_response()}else{lerr(e)}}
fn result(r:labui_lab::LResult<Value>)->Response{match r{Ok(v)=>Json(v).into_response(),Err(e)=>error(e)}}
async fn list(State(s):State<Arc<AppState>>)->Response{result(n::list(&s.config.notes_dir()).map(|v|json!(v)))}
async fn folders(State(s):State<Arc<AppState>>)->Response{result(n::folders(&s.config.notes_dir()).map(|v|json!(v)))}
#[derive(Deserialize,Default)]
struct Note{
    base_revision:Option<String>,
    title:Option<String>,#[serde(default)] content:String,#[serde(default)] agent:String,folder:Option<String>,
}
async fn create(State(s):State<Arc<AppState>>,Json(v):Json<Note>)->Response{
    if let Some(r)=gate(&s){return r;}
    result(n::create(&s.config.notes_dir(),v.title.as_deref().unwrap_or("Untitled Note"),&v.content,&v.agent,v.folder.as_deref()))
}
async fn get_note(State(s):State<Arc<AppState>>,Path(id):Path<String>)->Response{
    match n::get(&s.config.notes_dir(),&id) {
        Ok(note)=>{
            let revision=n::revision(note["content"].as_str().unwrap());
            crate::document_response(note,revision)
        },
        Err(e)=>error(e),
    }
}
async fn update(State(s):State<Arc<AppState>>,Path(id):Path<String>,Json(v):Json<Note>)->Response{
    if let Some(r)=gate(&s){return r;}
    match n::update_checked(&Paths::from_config(&s.config),&s.config.notes_dir(),&id,v.title.as_deref().unwrap_or(""),&v.content,v.base_revision.as_deref()){
        Ok(Some((value,revision)))=>crate::document_response(value,revision),
        Ok(None)=>(StatusCode::CONFLICT,Json(json!({"detail":"This note changed elsewhere. Keep a copy before reloading."}))).into_response(),
        Err(e)=>error(e),
    }
}
async fn delete(State(s):State<Arc<AppState>>,Path(id):Path<String>)->Response{
    if let Some(r)=gate(&s){return r;}result(n::delete(&s.config.notes_dir(),&id).map(|_|json!({"ok":true})))
}
#[derive(Deserialize)]
struct Folder{name:String}
async fn folder_create(State(s):State<Arc<AppState>>,Json(v):Json<Folder>)->Response{
    if let Some(r)=gate(&s){return r;}
    match n::save_folder(&s.config.notes_dir(),None,&v.name){Ok(v)=>(StatusCode::CREATED,Json(v)).into_response(),Err(e)=>error(e)}
}
async fn folder_update(State(s):State<Arc<AppState>>,Path(id):Path<String>,Json(v):Json<Folder>)->Response{
    if let Some(r)=gate(&s){return r;}result(n::save_folder(&s.config.notes_dir(),Some(&id),&v.name))
}
async fn folder_delete(State(s):State<Arc<AppState>>,Path(id):Path<String>)->Response{
    if let Some(r)=gate(&s){return r;}result(n::delete_folder(&s.config.notes_dir(),&id).map(|_|json!({"ok":true})))
}
#[derive(Deserialize)]
struct Move{folder:Option<String>}
async fn move_folder(State(s):State<Arc<AppState>>,Path(id):Path<String>,Json(v):Json<Move>)->Response{
    if let Some(r)=gate(&s){return r;}result(n::move_folder(&s.config.notes_dir(),&id,v.folder.as_deref()).map(|_|json!({"ok":true})))
}
