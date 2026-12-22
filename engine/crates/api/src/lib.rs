//! axum API surface. Routes are ported milestone by milestone against the
//! Python contract (docs/DESKTOP_APP_PLAN.md §3); keep paths/payloads identical.

mod hosted;
pub mod ingest;
mod maintenance;
mod summaries;
pub mod lab;
pub mod knowledge;
pub mod library;
pub mod rag;
mod project_context;
mod paper_links;
pub mod memory;
pub mod writing;
pub mod scout;
pub mod display;
pub mod planner;
pub mod notes;
pub mod journals;
pub mod settings;
pub mod dashboard;
pub mod workspaces;
pub mod reader;
pub mod review;
pub mod paper_metadata;
pub mod generation;
#[cfg(test)]
mod library_reader_tests;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::extract::{ConnectInfo, OriginalUri, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use labui_chat::{generation::GenerationClient, generation_settings::GenerationStore};
use labui_chat::sessions::SessionStore;
use labui_core::Config;
use labui_retrieval::embed::RemoteEncoder;
use labui_retrieval::rerank::RemoteReranker;
use serde_json::json;
use tower_http::services::{ServeDir, ServeFile};

pub struct AppState {
    pub config: Config,
    pub access_policy: Option<PathBuf>,
    pub encoder: RemoteEncoder,
    pub reranker: Option<RemoteReranker>,
    pub generation: std::sync::RwLock<GenerationStore>,
    pub sessions: Arc<SessionStore>,
    summaries: Mutex<summaries::Progress>,
    pub ingest: labui_ingest::pipeline::SharedState,
    pub knowledge_state: Arc<Mutex<knowledge::JobState>>,
    pub knowledge_cancel: Arc<std::sync::atomic::AtomicBool>,
    pub scout: Arc<labui_scout::Scout>,
    pub journals: Arc<labui_journals::service::Journals>,
}

impl AppState {
    pub fn generator(&self) -> GenerationClient {
        GenerationClient::from_store(&self.config,&self.generation.read().unwrap())
    }
    pub fn knowledge_state(&self) -> Arc<Mutex<knowledge::JobState>> {
        self.knowledge_state.clone()
    }
    pub fn knowledge_cancel(&self) -> Arc<std::sync::atomic::AtomicBool> {
        self.knowledge_cancel.clone()
    }
}

pub fn router(config: Config) -> Router {
    router_with_state(config).0
}

fn document_response(value: serde_json::Value, revision: String) -> Response {
    let mut response = Json(value).into_response();
    response.headers_mut().insert("x-content-revision", revision.parse().unwrap());
    response
}

pub fn router_with_state(config: Config) -> (Router, Arc<AppState>) {
    let encoder = RemoteEncoder::from_config(&config);
    let reranker = if config.rerank_provider == "lmstudio" {
        Some(RemoteReranker::from_config(&config))
    } else {
        None
    };
    let generation = GenerationStore::load(&config).expect("generation settings could not be loaded");
    let sessions = Arc::new(
        SessionStore::new(config.data_dir.join("rag").join("memory.db"), config.allow_writes)
            .expect("session store"),
    );
    let scout = labui_scout::Scout::with_schedule(
        config.jfr_dir().join("publication_scout.sqlite"), !config.allow_writes,
        !matches!(config.setting("LABUI_SCOUT_ENABLED", if config.standalone { "0" } else { "1" }).to_lowercase().as_str(), "0" | "false" | "no"),
    ).expect("publication scout storage");
    let journals=labui_journals::service::Journals::new(&config);
    let access_policy = if config.standalone {
        None
    } else {
        let value = config.setting("LABUI_ACCESS_POLICY", "");
        (!value.is_empty()).then(|| PathBuf::from(value))
    };
    let state = Arc::new(AppState {
        config,
        access_policy,
        encoder,
        reranker,
        generation: std::sync::RwLock::new(generation),
        sessions,
        summaries: Mutex::default(),
        ingest: labui_ingest::pipeline::new_state(),
        knowledge_state: Arc::new(Mutex::new(knowledge::JobState::default())),
        knowledge_cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        scout,
        journals,
    });

    let mut api = Router::new()
        .route("/ready", get(ready))
        .route("/health", get(health))
        .merge(dashboard::routes())
        .merge(workspaces::routes())
        .merge(settings::routes())
        .merge(generation::routes())
        .nest(
            "/rag",
            rag::routes()
                .merge(project_context::routes())
                .merge(paper_links::routes())
                .merge(memory::routes())
                .merge(library::routes())
                .merge(reader::routes())
                .merge(review::routes())
                .merge(paper_metadata::routes())
                .merge(ingest::routes())
                .merge(summaries::routes())
                .merge(knowledge::routes())
                .merge(writing::routes())
                .merge(notes::routes()),
        )
        .merge(lab::routes())
        .merge(scout::routes())
        .merge(display::routes())
        .merge(planner::routes())
        .merge(journals::routes());
    if std::env::var_os("LABUI_SUBSCRIBER_WORKER").is_some() {
        assert!(state.config.standalone && state.config.token.as_ref().is_some_and(|t| t.len() >= 32));
        api = api.route("/hosted/assignment", get(|| async {}).put(|| async {}).post(|| async {}));
    }
    let api = api.layer(middleware::from_fn_with_state(state.clone(), require_token));

    let mut app = Router::new().nest("/api", api);

    // Serve the built React SPA (desktop + server mode alike).
    if let Some(spa) = &state.config.spa_dir {
        let index = spa.join("index.html");
        let serve = ServeDir::new(spa).fallback(ServeFile::new(index));
        app = app.fallback_service(serve).layer(middleware::map_response(spa_headers));
    }
    if state.access_policy.is_some() {
        app = app.layer(middleware::from_fn_with_state(state.clone(), require_private_access));
    }

    (app.with_state(state.clone()), state)
}

// The main WebView uses the HTTP sidecar, not Tauri's bundled asset protocol.
async fn spa_headers(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.entry(header::CONTENT_SECURITY_POLICY).or_insert(
        "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data: blob:; worker-src 'self' blob:; connect-src 'self' ipc: http://ipc.localhost https://ipc.localhost; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'".parse().unwrap());
    headers.insert(header::REFERRER_POLICY, "no-referrer".parse().unwrap());
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    response
}

async fn require_token(State(state): State<Arc<AppState>>, OriginalUri(uri): OriginalUri, req: Request, next: Next) -> Response {
    let path = uri.path();
    // An unauthed loopback engine must also reject DNS-rebinding Host names.
    // Private reverse proxies can explicitly allow their hostname in config.
    if state.config.token.is_none() {
        if let Some(host) = req.headers().get(header::HOST) {
            let allowed = host.to_str().ok().and_then(|h| reqwest::Url::parse(&format!("http://{h}")).ok())
                .and_then(|u|u.host_str().map(str::to_lowercase)).is_some_and(|h|
                    ["localhost","127.0.0.1","[::1]"].contains(&h.as_str())
                        || h == state.config.host.to_lowercase()
                        || state.config.trusted_hosts.contains(&h));
            if !allowed {
                return (StatusCode::FORBIDDEN, Json(json!({"detail":"untrusted API host"}))).into_response();
            }
        }
    }
    // Browsers must not be able to submit cross-origin forms to an unauthed
    // loopback/headless engine. A native bearer client need not send Origin.
    if let Some(origin) = req.headers().get(header::ORIGIN) {
        let same_origin = origin.to_str().ok().and_then(|s| reqwest::Url::parse(s).ok())
            .is_some_and(|u| {
                matches!(u.scheme(), "http" | "https")
                    && u.host_str().is_some()
                    && req.headers().get(header::HOST).and_then(|h| h.to_str().ok())
                        == Some(u[url::Position::BeforeHost..url::Position::AfterPort].as_ref())
            });
        if !same_origin {
            return (StatusCode::FORBIDDEN, Json(json!({"detail":"cross-origin API requests are not allowed"}))).into_response();
        }
    }
    if let Some(expected) = &state.config.token {
        let provided = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::to_string)
        .or_else(|| {
            // Only file links and <img> requests need URL authentication.
            if !matches!(*req.method(), axum::http::Method::GET | axum::http::Method::HEAD)
                || !matches!(path.split('/').collect::<Vec<_>>().as_slice(),
                    ["", "api", "rag", "pdf"] | ["", "api", "rag", "clips", _, "image"]
                    | ["", "api", "equipment", _, "files", _] | ["", "api", "submissions", _, "publication", "file"]) {
                return None;
            }
            url::form_urlencoded::parse(uri.query()?.as_bytes())
                .find(|(name, _)| name == "token").map(|(_, value)| value.into_owned())
        });
        if provided.as_deref() != Some(expected.as_str()) {
            return (StatusCode::UNAUTHORIZED, Json(json!({"error": "invalid token"}))).into_response();
        }
    }
    if std::env::var_os("LABUI_SUBSCRIBER_WORKER").is_some() {
        let subject = req.headers().get("x-labui-subject").and_then(|s| s.to_str().ok()).unwrap_or("");
        if let Some(response) = hosted::authorize(&state.config.data_dir, subject, req.method(), path) {
            return response;
        }
    }
    let mutation=matches!(*req.method(),axum::http::Method::POST|axum::http::Method::PUT|axum::http::Method::PATCH|axum::http::Method::DELETE);
    if mutation&&!state.config.allow_writes&&["/api/tasks","/api/experiments","/api/plan","/api/rag/notes","/api/corpus/refresh/run"]
        .iter().any(|prefix|path==*prefix||path.strip_prefix(prefix).is_some_and(|rest|rest.starts_with('/'))){
        return (StatusCode::CONFLICT,Json(json!({"detail":"writes disabled: adopt the library in the setup wizard first"}))).into_response();
    }
    let mut response = next.run(req).await;
    let headers = response.headers_mut();
    headers.entry(header::CACHE_CONTROL).or_insert("private, no-store".parse().unwrap());
    headers.insert(header::REFERRER_POLICY, "no-referrer".parse().unwrap());
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    // Uploaded files must not become executable pages on the app origin.
    headers.insert(header::CONTENT_SECURITY_POLICY, "sandbox; default-src 'none'; style-src 'unsafe-inline'; img-src 'self' data:".parse().unwrap());
    response
}

const PRIVATE_ACCESS_MESSAGE: &str =
    "Open LabUI through Tailscale using the account that owns this PC.";

async fn require_private_access(
    State(state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Response {
    let Some(policy_path) = &state.access_policy else {
        return next.run(req).await;
    };
    let login = req
        .headers()
        .get("tailscale-user-login")
        .map(|value| value.to_str().unwrap_or("\u{FFFD}").to_lowercase())
        .unwrap_or_default();
    let mut allowed = false;
    if !login.is_empty() {
        if let Ok(text) = std::fs::read_to_string(policy_path) {
            if let Ok(policy) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Some(owner) = policy.get("owner_login").and_then(|value| value.as_str()) {
                    let owner = owner.to_lowercase();
                    allowed = !owner.is_empty() && login == owner;
                }
            }
        }
    } else if !req.headers().contains_key("x-forwarded-for") {
        allowed = req.extensions().get::<ConnectInfo<SocketAddr>>()
            .is_some_and(|ConnectInfo(address)| address.ip().is_loopback());
    }
    if allowed {
        return next.run(req).await;
    }
    (StatusCode::FORBIDDEN, Json(json!({"detail": PRIVATE_ACCESS_MESSAGE}))).into_response()
}

async fn ready(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    let cfg = &state.config;
    let rag_db = cfg.rag_db_path();
    let rag_ok = rag_db.exists();
    let mut body = json!({
        "status": "ok",
        "engine": "rust",
        "version": env!("CARGO_PKG_VERSION"),
        "data_dir": cfg.data_dir,
        "allow_writes": cfg.allow_writes,
        "standalone": cfg.standalone,
        "subscription": std::env::var_os("LABUI_SUBSCRIBER_WORKER").is_some(),
        "rag": rag_ok,
        "rag_db": rag_db,
        "embed": { "model": cfg.embed_model, "dim": cfg.embed_dim, "provider": "lmstudio" },
    });
    if rag_ok {
        match labui_core::db::open_readonly(&rag_db) {
            Ok(conn) => {
                let papers: i64 = conn
                    .query_row("SELECT count(*) FROM papers", [], |r| r.get(0))
                    .unwrap_or(-1);
                let vec = labui_core::db::vec_version(&conn).unwrap_or_default();
                body["papers"] = json!(papers);
                body["sqlite_vec"] = json!(vec);
            }
            Err(e) => {
                body["status"] = json!("degraded");
                body["error"] = json!(e.to_string());
            }
        }
    }
    Json(body)
}

async fn health() -> Json<serde_json::Value> {
    Json(json!({"status": "ok"}))
}

/// Resolve the SPA dir: explicit flag > LABUI_SPA_DIR > ../frontend/dist
/// relative to the engine binary (dev layout).
pub fn default_spa_dir() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("LABUI_SPA_DIR") {
        return Some(PathBuf::from(dir));
    }
    let exe = std::env::current_exe().ok()?;
    // target/{debug,release}/labui-engine -> repo root is 3 levels up
    let root = exe.parent()?.parent()?.parent()?.parent()?;
    let dist = root.join("frontend").join("dist");
    dist.exists().then_some(dist)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn independent_library_starts_empty_and_supports_its_own_writes() {
        let root=std::env::temp_dir().join(format!("labui-clean-api-{}",labui_lab::uuid_hex()));
        let mut cfg=Config::standalone(root.clone());
        cfg.allow_writes=true;
        let app=router(cfg);
        for path in ["/api/equipment","/api/manuscripts","/api/submissions",
            "/api/tasks","/api/experiments","/api/rag/notes","/api/rag/projects"] {
            let response=app.clone().oneshot(Request::get(path).body(axum::body::Body::empty()).unwrap()).await.unwrap();
            assert_eq!(response.status(),StatusCode::OK,"{path}");
            let body=axum::body::to_bytes(response.into_body(),1024*1024).await.unwrap();
            let value:serde_json::Value=serde_json::from_slice(&body).unwrap();
            if path == "/api/equipment" {
                assert_eq!(value["items"],json!([]));
                assert_eq!(value["total"],0);
            } else {
                assert_eq!(value,json!([]),"{path}");
            }
        }
        let response=app.clone().oneshot(Request::get("/api/scout/status").body(axum::body::Body::empty()).unwrap()).await.unwrap();
        let body=axum::body::to_bytes(response.into_body(),1024*1024).await.unwrap();
        let status:serde_json::Value=serde_json::from_slice(&body).unwrap();
        assert_eq!(status["scheduled"],false);
        assert_eq!(status["total"],0);
        let request=Request::post("/api/tasks").header(header::CONTENT_TYPE,"application/json")
            .body(axum::body::Body::from(r#"{"title":"Independent test task"}"#)).unwrap();
        let response=app.oneshot(request).await.unwrap();
        assert!(response.status().is_success());
        assert!(root.join("jfr/db.sqlite").is_file());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn ready_without_token_and_with_token() {
        let mut cfg = Config::load(None);
        cfg.token = None;
        let app = router(cfg.clone());
        let resp = app
            .clone()
            .oneshot(Request::get("/api/ready").body(axum::body::Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        cfg.token = Some("secret".into());
        let app = router(cfg);
        for request in [Request::get("/api/ready?token=secret"), Request::post("/api/tasks?token=secret")] {
            let response = app.clone().oneshot(request.body(axum::body::Body::empty()).unwrap()).await.unwrap();
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        }
        let resp = app
            .clone()
            .oneshot(Request::get("/api/ready").body(axum::body::Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
        let resp = app
            .oneshot(
                Request::get("/api/ready")
                    .header(header::AUTHORIZATION, "Bearer secret")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn lab_and_scout_read_only_gates_and_fresh_display() {
        let mut cfg = Config::load(None);
        cfg.data_dir = std::env::temp_dir().join(format!("labui-api-ro-{}", labui_lab::uuid_hex()));
        cfg.token = None;
        cfg.allow_writes = false;
        let app = router(cfg.clone());
        for path in ["/api/equipment", "/api/journals", "/api/trash/journals", "/api/manuscripts", "/api/submissions",
            "/api/scout/status", "/api/scout/reports", "/api/scout/papers", "/api/display"] {
            let resp = app.clone().oneshot(Request::get(path).body(axum::body::Body::empty()).unwrap()).await.unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "{path}");
        }
        for (method,path) in [
            ("POST","/api/equipment"),("PATCH","/api/equipment/test"),
            ("POST","/api/equipment/test/records/maintenance"),
            ("DELETE","/api/equipment/test/files/test"),("POST","/api/journals"),
            ("DELETE","/api/journals/test"),("POST","/api/trash/journals/test/restore"),
            ("POST","/api/manuscripts"),("POST","/api/submissions"),
            ("POST","/api/submissions/test/transition"),("PATCH","/api/submissions/test/timeline"),
            ("POST","/api/submissions/test/publication"),("POST","/api/submissions/test/comments"),
            ("PATCH","/api/submissions/test/comments/1"),("POST","/api/scout/run"),
        ] {
            let req=Request::builder().method(method).uri(path).header(header::CONTENT_TYPE,"application/json")
                .body(axum::body::Body::from("{}")).unwrap();
            let resp=app.clone().oneshot(req).await.unwrap();
            assert_eq!(resp.status(),StatusCode::CONFLICT,"{method} {path}");
        }
        assert!(!cfg.jfr_dir().exists(), "read-only API must not initialize lab/scout databases");
    }

    #[tokio::test]
    async fn cross_origin_api_requests_are_rejected() {
        let mut cfg=Config::load(None);cfg.token=None;
        let app=router(cfg);
        let request=|origin:&str| Request::get("/api/ready").header(header::HOST,"127.0.0.1:8771")
            .header(header::ORIGIN,origin).body(axum::body::Body::empty()).unwrap();
        assert_eq!(app.clone().oneshot(request("https://attacker.example")).await.unwrap().status(),StatusCode::FORBIDDEN);
        assert_eq!(app.oneshot(request("http://127.0.0.1:8771")).await.unwrap().status(),StatusCode::OK);
    }

    #[tokio::test]
    async fn unauthenticated_hosts_are_explicitly_trusted() {
        let mut cfg=Config::load(None);cfg.token=None;
        cfg.trusted_hosts=vec!["owner.example.ts.net".into()];
        let app=router(cfg);
        for (host,expected) in [("attacker.example:8771",StatusCode::FORBIDDEN),
            ("owner.example.ts.net",StatusCode::OK),("127.0.0.1:8771",StatusCode::OK)] {
            let req=Request::get("/api/ready").header(header::HOST,host).body(axum::body::Body::empty()).unwrap();
            assert_eq!(app.clone().oneshot(req).await.unwrap().status(),expected);
        }
    }

    #[tokio::test]
    async fn publication_upload_validates_and_private_download_blocks_traversal() {
        let mut cfg=Config::load(None);
        cfg.data_dir=std::env::temp_dir().join(format!("labui-pub-api-{}",labui_lab::uuid_hex()));
        cfg.token=None;cfg.allow_writes=true;
        let p=labui_lab::Paths::from_config(&cfg);
        let j=labui_lab::tracker::add_journal(&p,&json!({"name":"Test Journal"})).unwrap();
        let m=labui_lab::tracker::create_manuscript(&p,&json!({"title":"Test","abstract":"A","principal_claim":"B"})).unwrap();
        let s=labui_lab::tracker::create_submission(&p,&json!({"journal_id":j["id"],"manuscript_id":m["id"],"initial_state":"accepted"})).unwrap();
        let url=format!("/api/submissions/{}/publication/file",s["id"].as_str().unwrap());
        let app=router(cfg.clone());
        let multipart=|pdf:&str,date:&str| Request::post(&url).header(header::CONTENT_TYPE,"multipart/form-data; boundary=testboundary")
            .body(axum::body::Body::from(format!(
                "--testboundary\r\nContent-Disposition: form-data; name=\"publication_date\"\r\n\r\n{date}\r\n\
                 --testboundary\r\nContent-Disposition: form-data; name=\"pdf\"; filename=\"../final.pdf\"\r\nContent-Type: application/pdf\r\n\r\n{pdf}\r\n--testboundary--\r\n"
            ))).unwrap();
        let bad=app.clone().oneshot(multipart("not a PDF","2026-12-01")).await.unwrap();
        assert_eq!(bad.status(),StatusCode::UNPROCESSABLE_ENTITY);
        assert!(!p.attachments.join("publications").exists());
        let pdf="%PDF-1.4\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n2 0 obj <</Type/Pages/Kids[3 0 R]/Count 1>> endobj\n3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]>> endobj\ntrailer <</Root 1 0 R>>\n%%EOF";
        let invalid=app.clone().oneshot(multipart(pdf,"not a date")).await.unwrap();
        assert_eq!(invalid.status(),StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(std::fs::read_dir(p.attachments.join("publications")).unwrap().count(),0);
        let ok=app.clone().oneshot(multipart(pdf,"2026-12-01")).await.unwrap();
        assert_eq!(ok.status(),StatusCode::OK);
        let sub=labui_lab::tracker::get_submission(&p,s["id"].as_str().unwrap()).unwrap();
        assert_eq!(sub["current_state"],"published");assert_eq!(sub["publication_pdf_name"],"final.pdf");
        let download=app.clone().oneshot(Request::get(&url).body(axum::body::Body::empty()).unwrap()).await.unwrap();
        assert_eq!(download.status(),StatusCode::OK);
        assert_eq!(download.headers()[header::CONTENT_TYPE],"application/pdf");
        labui_lab::open(&p).unwrap().execute("UPDATE submission SET publication_pdf='/etc/passwd' WHERE id=?",
            [s["id"].as_str().unwrap()]).unwrap();
        let traversal=app.oneshot(Request::get(&url).body(axum::body::Body::empty()).unwrap()).await.unwrap();
        assert_eq!(traversal.status(),StatusCode::NOT_FOUND);
        std::fs::remove_dir_all(cfg.data_dir).unwrap();
    }

    #[tokio::test]
    async fn private_access_policy_matches_python_owner_rules() {
        let root = std::env::temp_dir().join(format!("labui-access-{}", labui_lab::uuid_hex()));
        let spa = root.join("spa");
        std::fs::create_dir_all(&spa).unwrap();
        std::fs::write(spa.join("index.html"), "<html>fixture</html>").unwrap();
        let policy = root.join("access.json");
        std::fs::write(&policy, r#"{"owner_login":"Owner@Example.com"}"#).unwrap();

        let mut cfg = Config::standalone(root.clone());
        cfg.standalone = false;
        cfg.token = None;
        cfg.spa_dir = Some(spa);
        cfg.environment.clear();
        cfg.environment.insert("LABUI_ACCESS_POLICY".into(), policy.to_string_lossy().into_owned());
        let app = router(cfg);

        let loopback = SocketAddr::from(([127, 0, 0, 1], 12345));
        let loopback_v6 = SocketAddr::new(std::net::IpAddr::V6(std::net::Ipv6Addr::LOCALHOST), 12345);
        let remote = SocketAddr::from(([100, 64, 1, 2], 12345));
        let request = |path: &str, addr: Option<SocketAddr>, login: Option<&str>, forwarded: bool| {
            let mut builder = Request::get(path);
            if let Some(login) = login { builder = builder.header("tailscale-user-login", login); }
            if forwarded { builder = builder.header("x-forwarded-for", "100.64.1.2"); }
            let mut req = builder.body(axum::body::Body::empty()).unwrap();
            if let Some(addr) = addr { req.extensions_mut().insert(ConnectInfo(addr)); }
            req
        };
        let status = |req: Request<axum::body::Body>| {
            let app = app.clone();
            async move { app.oneshot(req).await.unwrap().status() }
        };

        assert_eq!(status(request("/api/ready", Some(loopback), None, false)).await, StatusCode::OK);
        assert_eq!(status(request("/api/ready", Some(loopback_v6), None, false)).await, StatusCode::OK);
        assert_eq!(status(request("/api/ready", Some(remote), None, false)).await, StatusCode::FORBIDDEN);
        assert_eq!(status(request("/api/ready", Some(remote), Some("OWNER@example.com"), true)).await, StatusCode::OK);
        assert_eq!(status(request("/api/ready", Some(remote), Some("other@example.com"), false)).await, StatusCode::FORBIDDEN);
        assert_eq!(status(request("/api/ready", Some(loopback), Some("other@example.com"), false)).await, StatusCode::FORBIDDEN);
        assert_eq!(status(request("/api/ready", Some(loopback), None, true)).await, StatusCode::FORBIDDEN);
        assert_eq!(status(request("/api/ready", None, None, false)).await, StatusCode::FORBIDDEN);
        assert_eq!(status(request("/", Some(remote), None, false)).await, StatusCode::FORBIDDEN);
        assert_eq!(status(request("/", Some(loopback), None, false)).await, StatusCode::OK);
        assert_eq!(status(request("/", Some(remote), Some("owner@example.com"), false)).await, StatusCode::OK);

        let denied = app.clone().oneshot(request("/api/ready", Some(remote), None, false)).await.unwrap();
        let body = axum::body::to_bytes(denied.into_body(), 4096).await.unwrap();
        assert!(std::str::from_utf8(&body).unwrap().contains(PRIVATE_ACCESS_MESSAGE));

        std::fs::remove_file(&policy).unwrap();
        assert_eq!(status(request("/api/ready", Some(remote), Some("owner@example.com"), false)).await, StatusCode::FORBIDDEN);
        assert_eq!(status(request("/api/ready", Some(loopback), None, false)).await, StatusCode::OK);
        std::fs::write(&policy, "invalid json").unwrap();
        assert_eq!(status(request("/api/ready", Some(remote), Some("owner@example.com"), false)).await, StatusCode::FORBIDDEN);
        drop(app);
        let _ = std::fs::remove_dir_all(&root);
    }

    use tower::ServiceExt;
}
