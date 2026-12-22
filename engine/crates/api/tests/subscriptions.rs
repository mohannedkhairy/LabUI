//! Integration test in its own process because the worker role is process-wide.
use axum::{body::{to_bytes, Body}, http::{Request, StatusCode}, Router};
use labui_core::Config;
use serde_json::Value;
use tower::ServiceExt;

async fn call(app: &Router, method: &str, path: &str, user: &str, token: &str) -> (StatusCode, Value) {
    let request = Request::builder().method(method).uri(path)
        .header("authorization", format!("Bearer {token}"))
        .header("x-labui-subject", user)
        .body(Body::empty()).unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1_000_000).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test]
async fn paid_worker_separates_accounts_and_loads_managed_ai() {
    std::env::set_var("LABUI_SUBSCRIBER_WORKER", "1");
    std::env::set_var("LABUI_AI_KEY", "fixture-inference-secret");
    std::env::set_var("LABUI_CHAT_MODEL", "fixture-model");
    let token = "x".repeat(40);
    let root = tempfile::tempdir().unwrap();
    let db = rusqlite::Connection::open(root.path().join(".subscriber.sqlite")).unwrap();
    db.execute_batch("CREATE TABLE owner(id INTEGER PRIMARY KEY, subject TEXT);
        CREATE TABLE reservation(id INTEGER PRIMARY KEY, subject TEXT, until INTEGER)").unwrap();
    let mut cfg = Config::standalone(root.path().into());
    cfg.allow_writes = true;
    cfg.token = Some(token.clone());
    let app = labui_api::router(cfg.clone());
    let assignment = "/api/hosted/assignment";
    assert_eq!(call(&app,"GET",assignment,"user_a","wrong").await.0,StatusCode::UNAUTHORIZED);
    assert_eq!(call(&app,"GET","/api/dashboard","user_a",&token).await.0,StatusCode::FORBIDDEN);
    assert_eq!(call(&app,"POST",assignment,"user_a",&token).await.1["status"],"reserved");
    assert_eq!(call(&app,"PUT",assignment,"user_b",&token).await.1["status"],"occupied");
    assert_eq!(call(&app,"PUT",assignment,"user_a",&token).await.1["status"],"assigned");
    assert_eq!(call(&app,"GET","/api/dashboard","user_a",&token).await.0,StatusCode::OK);
    let (status, settings) = call(&app,"GET","/api/settings/generation","user_a",&token).await;
    assert_eq!(status,StatusCode::OK);
    assert_eq!(settings["active_provider"],"openai_compatible");
    assert!(!settings.to_string().contains("fixture-inference-secret"));
    drop(app);
    let app = labui_api::router(cfg);
    assert_eq!(call(&app,"GET","/api/dashboard","user_b",&token).await.0,StatusCode::FORBIDDEN);
    assert_eq!(call(&app,"GET",assignment,"user_a",&token).await.1["status"],"assigned");
}
