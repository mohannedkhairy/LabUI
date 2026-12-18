//! Original review routes plus one atomic, revision-checked snapshot endpoint.
use std::sync::Arc;
use axum::{extract::{DefaultBodyLimit,Path,State},http::{header,StatusCode},response::{IntoResponse,Response},routing::{get,put},Json,Router};
use labui_lab::review::{self,Mark,Note};
use serde::Deserialize;
use serde_json::{json,Value};
use crate::AppState;

pub fn routes()->Router<Arc<AppState>> {
    Router::new().route("/review/papers",get(list))
        .route("/review/paper/{id}",get(snapshot))
        .route("/review/paper/{id}/snapshot",put(save_atomic))
        .route("/review/paper/{id}/clear",axum::routing::delete(clear))
        .route("/review/paper/{id}/marks",get(marks).post(create_mark))
        .route("/review/paper/{id}/marks/snapshot",put(save_marks))
        .route("/review/paper/{id}/marks/{item}",axum::routing::patch(patch_mark).delete(delete_mark))
        .route("/review/paper/{id}/notes",get(notes).post(create_note))
        .route("/review/paper/{id}/notes/snapshot",put(save_notes))
        .route("/review/paper/{id}/notes/{item}",axum::routing::patch(patch_note).delete(delete_note))
        .route("/review/paper/{id}/export",get(export))
        .route("/review/paper/{id}/pdf",get(pdf))
        .layer(DefaultBodyLimit::max(4*1024*1024))
}
fn error(e:review::Error)->Response {
    (StatusCode::from_u16(e.code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),Json(json!({"detail":e.message}))).into_response()
}
fn output(r:Result<Value,review::Error>)->Response {
    let mut response=match r {Ok(v)=>Json(v).into_response(),Err(e)=>error(e)};
    response.headers_mut().insert(header::CACHE_CONTROL,"private, no-store".parse().unwrap());
    response
}
fn gate(s:&AppState)->Option<Response> {
    (!s.config.allow_writes).then(||error(review::Error::conflict("Review is read-only; open a writable library first")))
}
async fn list(State(s):State<Arc<AppState>>)->Response {output(review::list(&s.config).map(|v|json!(v)))}
async fn snapshot(State(s):State<Arc<AppState>>,Path(id):Path<String>)->Response {output(review::snapshot(&s.config,&id))}
async fn marks(State(s):State<Arc<AppState>>,Path(id):Path<String>)->Response {output(review::snapshot(&s.config,&id).map(|v|v["marks"].clone()))}
async fn notes(State(s):State<Arc<AppState>>,Path(id):Path<String>)->Response {output(review::snapshot(&s.config,&id).map(|v|v["notes"].clone()))}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Atomic {marks:Vec<Mark>,notes:Vec<Note>,base_revision:u64}
async fn save_atomic(State(s):State<Arc<AppState>>,Path(id):Path<String>,Json(body):Json<Atomic>)->Response {
    if let Some(r)=gate(&s) {return r;}
    output(review::save(&s.config,&id,Some(body.marks),Some(body.notes),Some(body.base_revision)))
}
#[derive(Default,Deserialize)]
struct Snapshot {#[serde(default)] marks:Vec<Mark>,#[serde(default)] notes:Vec<Note>}
async fn save_marks(State(s):State<Arc<AppState>>,Path(id):Path<String>,Json(body):Json<Snapshot>)->Response {
    if let Some(r)=gate(&s) {return r;}
    let count=body.marks.len();
    output(review::save(&s.config,&id,Some(body.marks),None,None).map(|_|json!({"count":count})))
}
async fn save_notes(State(s):State<Arc<AppState>>,Path(id):Path<String>,Json(body):Json<Snapshot>)->Response {
    if let Some(r)=gate(&s) {return r;}
    let count=body.notes.len();
    let notes=body.notes.into_iter().filter(|n|!n.text.trim().is_empty()).collect();
    output(review::save(&s.config,&id,None,Some(notes),None).map(|_|json!({"count":count})))
}
fn mutate(s:&AppState,id:&str,item:Option<&str>,body:Option<Value>,is_mark:bool,remove:bool)->Result<Value,review::Error> {
    let saved=review::snapshot(&s.config,id)?;
    let mut records=saved[if is_mark {"marks"}else{"notes"}].as_array().unwrap().clone();
    let key=item.or_else(||body.as_ref().and_then(|b|b["id"].as_str())).ok_or_else(||review::Error::bad("missing annotation id"))?;
    let pos=records.iter().position(|r|r["id"]==key);
    if item.is_some() && pos.is_none() {return Err(review::Error::missing(if is_mark {"mark not found"}else{"note not found"}));}
    if remove {records.remove(pos.unwrap());}
    else {
        let mut next=pos.map(|p|records[p].clone()).unwrap_or(json!({"id":key}));
        let object=body.as_ref().and_then(Value::as_object).ok_or_else(||review::Error::bad("Invalid annotation body"))?;
        let allowed=if is_mark {&["type","page","rects","color","note"][..]}else{&["page","text"][..]};
        for (k,v) in object {
            if k!="id" && !allowed.contains(&k.as_str()) {return Err(review::Error::bad("Unknown annotation field"));}
            if k!="id" && !v.is_null() {next[k]=v.clone();}
        }
        if let Some(p)=pos {records[p]=next;}else{records.push(next);}
    }
    let records=json!(records);
    let revision=saved["revision"].as_u64().unwrap_or(0);
    if is_mark {
        let values=serde_json::from_value(records).map_err(review::Error::bad)?;
        review::save(&s.config,id,Some(values),None,Some(revision))?;
    } else {
        let values=serde_json::from_value(records).map_err(review::Error::bad)?;
        review::save(&s.config,id,None,Some(values),Some(revision))?;
    }
    Ok(json!({"ok":true}))
}
async fn create_mark(State(s):State<Arc<AppState>>,Path(id):Path<String>,Json(body):Json<Value>)->Response {
    if let Some(r)=gate(&s) {return r;}
    match mutate(&s,&id,None,Some(body.clone()),true,false) {
        Ok(_)=>(StatusCode::CREATED,Json(json!({"ok":true,"id":body["id"]}))).into_response(),Err(e)=>error(e)
    }
}
async fn create_note(State(s):State<Arc<AppState>>,Path(id):Path<String>,Json(body):Json<Value>)->Response {
    if let Some(r)=gate(&s) {return r;}
    match mutate(&s,&id,None,Some(body.clone()),false,false) {
        Ok(_)=>(StatusCode::CREATED,Json(json!({"ok":true,"id":body["id"]}))).into_response(),Err(e)=>error(e)
    }
}
async fn patch_mark(State(s):State<Arc<AppState>>,Path((id,item)):Path<(String,String)>,Json(body):Json<Value>)->Response {
    if let Some(r)=gate(&s) {return r;} output(mutate(&s,&id,Some(&item),Some(body),true,false))
}
async fn patch_note(State(s):State<Arc<AppState>>,Path((id,item)):Path<(String,String)>,Json(body):Json<Value>)->Response {
    if let Some(r)=gate(&s) {return r;} output(mutate(&s,&id,Some(&item),Some(body),false,false))
}
async fn delete_mark(State(s):State<Arc<AppState>>,Path((id,item)):Path<(String,String)>)->Response {
    if let Some(r)=gate(&s) {return r;} output(mutate(&s,&id,Some(&item),None,true,true))
}
async fn delete_note(State(s):State<Arc<AppState>>,Path((id,item)):Path<(String,String)>)->Response {
    if let Some(r)=gate(&s) {return r;} output(mutate(&s,&id,Some(&item),None,false,true))
}
async fn clear(State(s):State<Arc<AppState>>,Path(id):Path<String>)->Response {
    if let Some(r)=gate(&s) {return r;} output(review::clear(&s.config,&id))
}
async fn export(State(s):State<Arc<AppState>>,Path(id):Path<String>)->Response {
    match review::export(&s.config,&id) {
        Ok(text)=>([(header::CONTENT_TYPE,"text/plain; charset=utf-8"),(header::CACHE_CONTROL,"private, no-store")],text).into_response(),
        Err(e)=>error(e),
    }
}
async fn pdf(State(s):State<Arc<AppState>>,Path(id):Path<String>,request:axum::extract::Request)->Response {
    if !review::valid_id(&id) {return error(review::Error::bad("invalid paper_id"));}
    crate::reader::serve_pdf(&s.config,&id,request).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::{to_bytes,Body},http::Request};
    use labui_core::Config;
    use tower::ServiceExt;
    async fn request(app:Router,method:&str,path:&str,value:Value)->(StatusCode,Value) {
        let response=app.oneshot(Request::builder().method(method).uri(path).header("content-type","application/json")
            .body(Body::from(value.to_string())).unwrap()).await.unwrap();
        let code=response.status();
        let value=serde_json::from_slice(&to_bytes(response.into_body(),1024*1024).await.unwrap()).unwrap();
        (code,value)
    }
    #[tokio::test]
    async fn original_annotation_routes_and_atomic_snapshot_are_durable_and_scoped() {
        let root=tempfile::tempdir().unwrap();
        let mut cfg=Config::standalone(root.path().join("library"));cfg.allow_writes=true;
        let app=crate::router(cfg);
        let base="/api/rag/review/paper/paper_a";
        let (status,first)=request(app.clone(),"GET",base,json!({})).await;
        assert_eq!(status,StatusCode::OK);assert_eq!(first["revision"],0);
        let mark=json!({"id":"mark_one","type":"rectangle","page":2,"rects":[{"x":0.1,"y":0.2,"width":0.3,"height":0.2}],"color":"#4dabf7","note":"Figure caption: A trend."});
        assert_eq!(request(app.clone(),"POST",&format!("{base}/marks"),mark).await.0,StatusCode::CREATED);
        assert_eq!(request(app.clone(),"POST",&format!("{base}/notes"),json!({"id":"note_one","page":1,"text":"Observation: Evidence."})).await.0,StatusCode::CREATED);
        assert_eq!(request(app.clone(),"PATCH",&format!("{base}/notes/note_one"),json!({"text":"Question: Is it reproducible?"})).await.0,StatusCode::OK);
        let (_,saved)=request(app.clone(),"GET",base,json!({})).await;
        assert_eq!(saved["notes"][0]["text"],"Question: Is it reproducible?");
        let (code,_)=request(app.clone(),"PUT",&format!("{base}/snapshot"),json!({"base_revision":0,"marks":[],"notes":[]})).await;
        assert_eq!(code,StatusCode::CONFLICT);
        let (_,again)=request(app.clone(),"GET",base,json!({})).await;
        assert_eq!(again["notes"],saved["notes"]);assert_eq!(again["marks"],saved["marks"]);
        assert_eq!(request(app.clone(),"DELETE","/api/rag/review/paper/other/marks/mark_one",json!({})).await.0,StatusCode::NOT_FOUND);
        assert_eq!(request(app.clone(),"PUT",&format!("{base}/snapshot"),json!({"base_revision":saved["revision"],"marks":saved["marks"],"notes":[]})).await.0,StatusCode::OK);
        let (_,list)=request(app,"GET","/api/rag/review/papers",json!({})).await;
        assert_eq!(list.as_array().unwrap().iter().find(|r|r["paper_id"]=="paper_a").unwrap()["notes_count"],0);
    }
    #[tokio::test]
    async fn review_read_only_gates_every_mutation_without_creating_a_database() {
        let root=tempfile::tempdir().unwrap();
        let cfg=Config::standalone(root.path().join("library"));
        let app=crate::router(cfg.clone());
        let (_,snapshot)=request(app.clone(),"GET","/api/rag/review/paper/paper_a",json!({})).await;
        assert!(snapshot["marks"].as_array().unwrap().is_empty());
        for (method,suffix,body) in [
            ("PUT","snapshot",json!({"base_revision":0,"marks":[],"notes":[]})),
            ("PUT","marks/snapshot",json!({"marks":[]})),
            ("PUT","notes/snapshot",json!({"notes":[]})),
            ("POST","marks",json!({})),("POST","notes",json!({})),
            ("PATCH","marks/id",json!({})),("PATCH","notes/id",json!({})),
            ("DELETE","marks/id",json!({})),("DELETE","notes/id",json!({})),("DELETE","clear",json!({})),
        ] {
            assert_eq!(request(app.clone(),method,&format!("/api/rag/review/paper/paper_a/{suffix}"),body).await.0,StatusCode::CONFLICT,"{suffix}");
        }
        assert!(!cfg.jfr_db_path().exists());
    }
}
