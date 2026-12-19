//! Cloud-generation settings. API keys enter via authenticated POST/PUT only;
//! neither settings snapshots nor errors return credentials.
use std::sync::Arc;
use axum::{extract::{rejection::JsonRejection, DefaultBodyLimit, State}, http::{header,StatusCode},
    response::{IntoResponse,Response}, routing::{get,post}, Json,Router};
use labui_chat::{generation::GenerationClient,generation_settings::GenerationUpdate};
use serde::Deserialize;
use serde_json::json;
use crate::AppState;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new().route("/settings/generation",get(read).put(save))
        .route("/settings/generation/models",post(models))
        .route("/settings/generation/test",post(test))
        .layer(DefaultBodyLimit::max(64*1024))
}
fn response(value: serde_json::Value) -> Response {
    let mut r=Json(value).into_response();
    r.headers_mut().insert(header::CACHE_CONTROL,"no-store".parse().unwrap()); r
}
fn error(code: StatusCode, msg: impl ToString) -> Response {
    let mut r=(code,Json(json!({"detail":msg.to_string()}))).into_response();
    r.headers_mut().insert(header::CACHE_CONTROL,"no-store".parse().unwrap()); r
}
fn editable(state: &AppState) -> Option<Response> {
    (!(state.config.standalone&&state.config.allow_writes)).then(||error(StatusCode::CONFLICT,
        "Generation credentials can be configured only in a writable independent library; the web installation is unchanged."))
}
async fn read(State(state):State<Arc<AppState>>) -> Response {
    response(state.generation.read().unwrap().public(&state.config))
}
async fn save(State(state):State<Arc<AppState>>, body:Result<Json<GenerationUpdate>,JsonRejection>) -> Response {
    if let Some(r)=editable(&state) {return r;}
    let update=match body {Ok(Json(v))=>v,Err(_)=>return error(StatusCode::UNPROCESSABLE_ENTITY,"Invalid generation settings body")};
    let mut store=state.generation.write().unwrap();
    let next=match store.updated(&state.config,update) {
        Ok(v)=>v,Err(e)=>return error(StatusCode::UNPROCESSABLE_ENTITY,e),
    };
    if next.persist(&state.config).is_err() {
        return error(StatusCode::INTERNAL_SERVER_ERROR,"Could not save private generation settings; the running provider was not changed.");
    }
    *store=next;
    crate::knowledge::stop_findings(&state);
    let mut value=store.public(&state.config);
    value["applied"]=json!(true); value["restart_required"]=json!(false);
    response(value)
}
fn draft_client(state: &AppState, mut update: GenerationUpdate) -> anyhow::Result<GenerationClient> {
    let provider=update.profile.provider;
    update.activate=false; // discovery/test must never switch the live provider.
    let store=state.generation.read().unwrap().updated(&state.config,update)?;
    Ok(GenerationClient::for_provider(&state.config,&store,provider))
}
async fn models(State(state):State<Arc<AppState>>, body:Result<Json<GenerationUpdate>,JsonRejection>) -> Response {
    if let Some(r)=editable(&state) {return r;}
    let update=match body {Ok(Json(v))=>v,Err(_)=>return error(StatusCode::UNPROCESSABLE_ENTITY,"Invalid generation settings body")};
    let client=match draft_client(&state,update) {Ok(c)=>c,Err(e)=>return error(StatusCode::UNPROCESSABLE_ENTITY,e)};
    match client.list_model_ids().await {
        Ok(models)=>response(json!({"models":models,"provider":client.profile.provider,
            "note":"Catalogue access does not prove generation/model permissions. You may enter an exact model ID manually."})),
        Err(e)=>error(StatusCode::BAD_GATEWAY,e),
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Probe { settings:GenerationUpdate, confirmed:bool }
async fn test(State(state):State<Arc<AppState>>, body:Result<Json<Probe>,JsonRejection>) -> Response {
    if let Some(r)=editable(&state) {return r;}
    let probe=match body {Ok(Json(v))=>v,Err(_)=>return error(StatusCode::UNPROCESSABLE_ENTITY,"Invalid generation test body")};
    if !probe.confirmed {return error(StatusCode::UNPROCESSABLE_ENTITY,"Confirm this small provider request; it may incur an API charge.");}
    let client=match draft_client(&state,probe.settings) {Ok(c)=>c,Err(e)=>return error(StatusCode::UNPROCESSABLE_ENTITY,e)};
    match client.probe().await {
        Ok(())=>response(json!({"ok":true,"provider":client.profile.provider,"model":client.profile.model,
            "message":"The provider returned text for the fixed test prompt. No library passages were sent. This does not validate embeddings, reranking or structured extraction."})),
        Err(e)=>error(StatusCode::BAD_GATEWAY,e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::{to_bytes,Body},http::Request};
    use labui_core::Config;
    use tower::ServiceExt;

    async fn call(app:Router, method:&str, path:&str, body:serde_json::Value, auth:bool) -> (StatusCode,serde_json::Value) {
        let mut req=Request::builder().method(method).uri(path).header("content-type","application/json");
        if auth {req=req.header("authorization","Bearer fixture-launch-token");}
        let response=app.oneshot(req.body(Body::from(body.to_string())).unwrap()).await.unwrap();
        let status=response.status();
        let value=serde_json::from_slice(&to_bytes(response.into_body(),1024*1024).await.unwrap()).unwrap();
        (status,value)
    }
    #[tokio::test]
    async fn credentials_require_auth_are_redacted_and_session_keys_never_reach_disk() {
        let root=tempfile::tempdir().unwrap();
        let mut cfg=Config::standalone(root.path().join("library"));
        cfg.allow_writes=true;cfg.token=Some("fixture-launch-token".into());
        let (app,state)=crate::router_with_state(cfg.clone());
        for (method,path) in [("GET","/api/settings/generation"),("PUT","/api/settings/generation"),
            ("POST","/api/settings/generation/models"),("POST","/api/settings/generation/test"),
            ("PUT","/api/scout/settings")] {
            assert_eq!(call(app.clone(),method,path,json!({}),false).await.0,StatusCode::UNAUTHORIZED);
        }
        let (code,settings)=call(app.clone(),"GET","/api/settings/generation",json!({}),true).await;
        assert_eq!(code,StatusCode::OK);
        let mut profile=settings["profiles"].as_array().unwrap().iter()
            .find(|p|p["profile"]["provider"]=="openai").unwrap()["profile"].clone();
        profile["base_url"]=json!("http://127.0.0.1:9/v1");profile["model"]=json!("fixture-model");
        profile["allow_cloud_context"]=json!(true);
        let update=json!({"profile":profile,"api_key":"fixture-private-cloud-secret","remember_key":false});
        let (code,saved)=call(app.clone(),"PUT","/api/settings/generation",update.clone(),true).await;
        assert_eq!(code,StatusCode::OK);
        assert_eq!(saved["active_provider"],"openai");
        assert!(!saved.to_string().contains("fixture-private-cloud-secret"));
        let response=app.clone().oneshot(Request::get("/api/settings/generation").header("authorization","Bearer fixture-launch-token")
            .body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(response.headers()[header::CACHE_CONTROL],"no-store");
        assert!(!std::fs::read_to_string(labui_chat::generation_settings::GenerationStore::path(&cfg)).unwrap().contains("fixture-private-cloud-secret"));
        assert_eq!(call(app.clone(),"POST","/api/settings/generation/test",
            json!({"settings":update,"confirmed":false}),true).await.0,StatusCode::UNPROCESSABLE_ENTITY);
        let (_,status)=call(app.clone(),"GET","/api/settings/generation",json!({}),true).await;
        assert_eq!(status["active_provider"],"openai","Saving/testing must never fall back to local generation");
        labui_knowledge::map::connect(&cfg,true).unwrap();
        let extract="/api/rag/knowledge/extract";
        let scope=state.generator().selection_scope();
        let request=json!({"gen_scope":scope,"gen_model":"fixture-model"});
        let (code,detail)=call(app.clone(),"POST",extract,request.clone(),true).await;
        assert_eq!(code,StatusCode::CONFLICT);
        assert!(detail["detail"].as_str().unwrap().contains("Cloud findings extraction is disabled"));
        let mut permitted=json!({"profile":profile});
        permitted["profile"]["allow_background"]=json!(true);
        assert_eq!(call(app.clone(),"PUT","/api/settings/generation",permitted.clone(),true).await.0,StatusCode::OK);
        for stale in [json!({}),json!({"gen_scope":"lmstudio"}),json!({"gen_scope":scope,"gen_model":"other"})] {
            assert_eq!(call(app.clone(),"POST",extract,stale,true).await.0,StatusCode::CONFLICT);
        }
        {
            let mut job=state.knowledge_state.lock().unwrap();
            job.running=true;
            job.kind=Some("findings".to_string());
        }
        permitted["profile"]["allow_background"]=json!(false);
        assert_eq!(call(app.clone(),"PUT","/api/settings/generation",permitted,true).await.0,StatusCode::OK);
        assert!(state.knowledge_cancel.load(std::sync::atomic::Ordering::SeqCst));
        let response=app.oneshot(Request::get("/.credentials/generation.json").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(response.status(),StatusCode::NOT_FOUND,"Credentials are not static web resources");
    }
    #[tokio::test]
    async fn read_only_settings_and_paid_probes_are_write_gated() {
        let root=tempfile::tempdir().unwrap();
        let cfg=Config::standalone(root.path().join("library"));
        let app=crate::router(cfg.clone());
        for (method,path) in [("PUT","/api/settings/generation"),("POST","/api/settings/generation/models"),
            ("POST","/api/settings/generation/test"),("PUT","/api/scout/settings")] {
            assert_eq!(call(app.clone(),method,path,json!({}),false).await.0,StatusCode::CONFLICT,"{path}");
        }
        assert!(!labui_chat::generation_settings::GenerationStore::path(&cfg).exists());
        let (_,settings)=call(app,"GET","/api/scout/settings",json!({}),false).await;
        assert_eq!(settings["editable"],false);
    }
}
