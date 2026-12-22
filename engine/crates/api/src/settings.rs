//! Desktop-only connection/model preferences, applied at the next engine start.
use std::sync::Arc;
use axum::{extract::State, http::StatusCode, response::{IntoResponse, Response}, routing::{get,post}, Json, Router};
use labui_core::model_settings::ModelSettings;
use serde_json::json;
use crate::AppState;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new().route("/settings/models", get(read).put(save))
        .route("/settings/models/test",post(probe))
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Probe {target:String,confirmed:bool}
async fn probe(State(state):State<Arc<AppState>>,Json(body):Json<Probe>)->Response {
    if !state.config.standalone || !state.config.allow_writes {
        return error(StatusCode::CONFLICT,"Inference probes require a writable independent workspace");
    }
    if !body.confirmed {return error(StatusCode::UNPROCESSABLE_ENTITY,"Confirm this fixed-text inference request first");}
    let result=match body.target.as_str() {
        "embeddings"=>match tokio::time::timeout(std::time::Duration::from_secs(30),
            state.encoder.encode(&["Acceptance probe: a short scientific passage.".into()])).await {
            Ok(Ok(v))=>Ok(format!("Embedding inference passed: {} dimensions, finite normalized vector. No library text was sent.",v[0].len())),
            _=>Err("Embedding inference failed or timed out. Check the running endpoint, model and output dimensions; no index data was changed."),
        },
        "reranker"=> {
            let Some(ranker)=&state.reranker else {return error(StatusCode::CONFLICT,"The running configuration has no active LM Studio reranker");};
            match tokio::time::timeout(std::time::Duration::from_secs(30),ranker.score_pair("nanobubble stability","Nanobubbles can remain stable in water.")).await {
                Ok(Ok(_))=>Ok("Reranker inference passed for one fixed-text relevance decision. This does not verify parallel request capacity. No library text was sent.".to_string()),
                _=>Err("Reranker inference failed or timed out. Check the running model/server. Try serial reranking if your server rejects simultaneous requests."),
            }
        },
        _=>return error(StatusCode::UNPROCESSABLE_ENTITY,"Choose embeddings or reranker"),
    };
    match result {Ok(message)=>Json(json!({"ok":true,"target":body.target,"message":message})).into_response(),
        Err(message)=>error(StatusCode::BAD_GATEWAY,message)}
}

fn error(status: StatusCode, detail: impl ToString) -> Response {
    (status, Json(json!({"detail": detail.to_string()}))).into_response()
}

fn embedding_locked(state: &AppState) -> anyhow::Result<bool> {
    if !state.config.rag_db_path().exists() { return Ok(false); }
    let conn = labui_core::db::open_readonly(&state.config.rag_db_path())?;
    // Even an empty initialized vec table has a fixed dimension/identity.
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name IN ('embedding_identity','chunks_vec'))",
        [], |r| r.get(0))?)
}

async fn read(State(state): State<Arc<AppState>>) -> Response {
    let running = ModelSettings::from_config(&state.config);
    let saved = if state.config.standalone {
        match ModelSettings::read(&state.config.data_dir) {
            Ok(saved) => saved.unwrap_or_else(|| running.clone()),
            Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, e),
        }
    } else { running.clone() };
    let locked = match embedding_locked(&state) {
        Ok(v) => v, Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    Json(json!({
        "editable": state.config.standalone && state.config.allow_writes && std::env::var_os("LABUI_SUBSCRIBER_WORKER").is_none(),
        "running": running, "saved": saved, "restart_required": running != saved,
        "embedding_locked": locked,
        "journal_embedding": {"model": "allenai/specter2", "dimensions": 768, "provider": "native ONNX"},
    })).into_response()
}

async fn save(State(state): State<Arc<AppState>>, Json(settings): Json<ModelSettings>) -> Response {
    if !state.config.standalone || !state.config.allow_writes {
        return error(StatusCode::CONFLICT, "Model configuration is editable only in a writable independent workspace. Existing-library settings remain in its original configuration.");
    }
    if std::env::var_os("LABUI_SUBSCRIBER_WORKER").is_some() {
        return error(StatusCode::CONFLICT, "Hosted retrieval is managed by your subscription.");
    }
    if let Err(e) = settings.validate() { return error(StatusCode::UNPROCESSABLE_ENTITY, e); }
    // No credentials/query/fragment in a URL exposed back to the settings UI.
    let valid_url = reqwest::Url::parse(&settings.lm_studio_url).ok().is_some_and(|u|
        matches!(u.scheme(), "http" | "https") && u.host_str().is_some()
        && u.username().is_empty() && u.password().is_none()
        && u.query().is_none() && u.fragment().is_none());
    if !valid_url { return error(StatusCode::UNPROCESSABLE_ENTITY, "Use an HTTP(S) model server URL without credentials, query or fragment"); }
    let running = ModelSettings::from_config(&state.config);
    let changed_embedding = settings.embed_model != running.embed_model
        || settings.embed_dim != running.embed_dim
        || settings.embed_instruction != running.embed_instruction;
    match embedding_locked(&state) {
        Ok(true) if changed_embedding => return error(StatusCode::CONFLICT,
            "This index has a fixed embedding identity. Changing model, dimensions or query instruction requires a separate index/rebuild; existing vectors have not been changed."),
        Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, e),
        _ => (),
    }
    if let Err(e) = settings.save(&state.config.data_dir) { return error(StatusCode::INTERNAL_SERVER_ERROR, e); }
    Json(json!({"saved": settings, "restart_required": running != settings})).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::{Body, to_bytes}, extract::Request};
    use labui_core::Config;
    use tower::ServiceExt;

    #[tokio::test]
    async fn independent_settings_validate_persist_and_report_pending_restart() {
        let root = std::env::temp_dir().join(format!("labui-models-{}", labui_lab::uuid_hex()));
        let mut cfg = Config::standalone(root.clone());
        cfg.allow_writes = true;
        cfg.token = Some("settings-test".into());
        let (app, state) = crate::router_with_state(cfg);
        let mut settings = ModelSettings::from_config(&state.config);
        settings.gen_model = "fixture-chat".into();
        let request = |settings: &ModelSettings, token: bool| {
            let mut req = Request::put("/api/settings/models").header("Content-Type", "application/json");
            if token { req = req.header("Authorization", "Bearer settings-test"); }
            req.body(Body::from(serde_json::to_vec(settings).unwrap())).unwrap()
        };
        assert_eq!(app.clone().oneshot(request(&settings, false)).await.unwrap().status(), StatusCode::UNAUTHORIZED);
        settings.lm_studio_url = "file:///etc/passwd".into();
        assert_eq!(app.clone().oneshot(request(&settings, true)).await.unwrap().status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(!root.join(labui_core::model_settings::FILE_NAME).exists());
        settings.lm_studio_url = "http://127.0.0.1:1234/v1".into();
        assert_eq!(app.clone().oneshot(request(&settings, true)).await.unwrap().status(), StatusCode::OK);
        let response = app.clone().oneshot(Request::get("/api/settings/models")
            .header("Authorization", "Bearer settings-test").body(Body::empty()).unwrap()).await.unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
        assert_eq!(payload["restart_required"], true);
        assert_eq!(payload["saved"]["gen_model"], "fixture-chat");
        assert_eq!(payload["running"]["gen_model"], "");
        assert_eq!(Config::try_standalone(root.clone()).unwrap().setting("LM_STUDIO_MODEL", ""), "fixture-chat");
        let db = state.config.rag_db_path();
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        let conn = labui_core::db::open_rw(&db).unwrap();
        conn.execute_batch("CREATE TABLE embedding_identity(id INTEGER PRIMARY KEY, profile_json TEXT)").unwrap();
        settings.embed_dim += 1;
        assert_eq!(app.oneshot(request(&settings, true)).await.unwrap().status(), StatusCode::CONFLICT);
        assert_eq!(ModelSettings::read(&root).unwrap().unwrap().embed_dim, state.config.embed_dim);
        drop(conn);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn read_only_and_legacy_model_settings_cannot_be_written() {
        for standalone in [true, false] {
            let root = std::env::temp_dir().join(format!("labui-models-ro-{}", labui_lab::uuid_hex()));
            let mut cfg = Config::standalone(root.clone());
            cfg.standalone = standalone;
            cfg.allow_writes = !standalone;
            let settings = ModelSettings::from_config(&cfg);
            let app = crate::router(cfg);
            let response = app.oneshot(Request::put("/api/settings/models").header("Content-Type", "application/json")
                .body(Body::from(serde_json::to_vec(&settings).unwrap())).unwrap()).await.unwrap();
            assert_eq!(response.status(), StatusCode::CONFLICT);
            assert!(!root.join(labui_core::model_settings::FILE_NAME).exists());
            if root.exists() { std::fs::remove_dir_all(root).unwrap(); }
        }
    }
    #[tokio::test]
    async fn explicit_embedding_probe_uses_fixed_text_and_reports_dimension_failures_without_mutating_index() {
        use axum::routing::post;
        let root=tempfile::tempdir().unwrap();
        let seen=Arc::new(std::sync::Mutex::new(Vec::<serde_json::Value>::new()));
        let capture=seen.clone();
        let fake=Router::new().route("/v1/embeddings",post(move |Json(body):Json<serde_json::Value>| {
            let capture=capture.clone();async move {
                capture.lock().unwrap().push(body);
                Json(json!({"data":[{"index":0,"embedding":[1.0,0.0]}]}))
            }
        }));
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut cfg=Config::standalone(root.path().join("library"));cfg.allow_writes=true;cfg.embed_dim=2;
        cfg.lm_studio_url=format!("http://{}/v1",listener.local_addr().unwrap());
        let task=tokio::spawn(async move {axum::serve(listener,fake).await.unwrap();});
        let make=|confirmed|Request::post("/api/settings/models/test").header("content-type","application/json")
            .body(Body::from(json!({"target":"embeddings","confirmed":confirmed}).to_string())).unwrap();
        let app=crate::router(cfg.clone());
        assert_eq!(app.clone().oneshot(make(false)).await.unwrap().status(),StatusCode::UNPROCESSABLE_ENTITY);
        assert!(seen.lock().unwrap().is_empty());
        assert_eq!(app.oneshot(make(true)).await.unwrap().status(),StatusCode::OK);
        assert_eq!(seen.lock().unwrap()[0]["input"],json!(["Acceptance probe: a short scientific passage."]));
        cfg.embed_dim=3;
        assert_eq!(crate::router(cfg.clone()).oneshot(make(true)).await.unwrap().status(),StatusCode::BAD_GATEWAY);
        assert!(!cfg.rag_db_path().exists());
        task.abort();
    }
}
