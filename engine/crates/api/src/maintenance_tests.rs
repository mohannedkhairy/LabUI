use super::*;
use labui_core::db;
use tokio::sync::Notify;

async fn mock(cfg: &mut Config, server: Router) -> tokio::task::JoinHandle<()> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    cfg.lm_studio_url = format!("http://{}/v1", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, server).await.unwrap();
    })
}

async fn finished(app: &Router, path: &str) -> Value {
    for _ in 0..250 {
        let status = json(app, "GET", path, Value::Null).await;
        if status["running"] == false {
            return status;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("job timed out: {path}")
}

#[tokio::test]
async fn maintenance_reads_need_no_migration_and_writes_are_gated() {
    let (_dir, cfg) = fixture(false);
    seed(&cfg);
    let app = router(cfg.clone());
    let status = json(&app, "GET", "/api/rag/summaries/build/status", Value::Null).await;
    assert_eq!(status["pending"], 2);
    for url in [
        "ingest/run?force=true",
        "ingest/stop",
        "reprocess-garbled",
        "summaries/build",
        "summaries/build/stop",
        "paper/summarize?id=paper_a",
    ] {
        assert_eq!(
            request(&app, "POST", &format!("/api/rag/{url}"), json!({}))
                .await
                .status(),
            StatusCode::CONFLICT
        );
    }
    let conn = db::open_readonly(&cfg.rag_db_path()).unwrap();
    assert!(!conn.table_exists(None, "paper_summary_attempts").unwrap());
    assert!(!conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('papers') WHERE name='summary')",
            [],
            |r| r.get::<_, bool>(0)
        )
        .unwrap());
}

#[tokio::test]
async fn maintenance_skips_sparse_papers_and_ignores_clips() {
    let (_dir, cfg) = fixture(true);
    seed(&cfg);
    let app = router(cfg.clone());
    let connection = db::open_rw(&cfg.rag_db_path()).unwrap();
    connection
        .execute(
            "INSERT INTO chunks VALUES('clip_1','paper_b','Saved highlight',2,2,1000000,?)",
            ["private clip ".repeat(50)],
        )
        .unwrap();
    let summary = "/api/rag/paper/summarize?id=paper_b";
    assert_eq!(
        request(&app, "POST", summary, json!({})).await.status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        request(
            &app,
            "POST",
            "/api/rag/paper/summarize?id=missing",
            json!({})
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        json(&app, "GET", "/api/rag/summaries/build/status", Value::Null).await["missing"][1]
            ["status"],
        "skipped"
    );
    assert_eq!(
        request(
            &app,
            "POST",
            "/api/rag/ingest/run",
            json!({"retry_failed":true})
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    json(&app, "POST", "/api/rag/reprocess-garbled", json!({})).await;
    let status = finished(&app, "/api/rag/reprocess-garbled/status").await;
    assert_eq!(status["found"], 0);
    assert_eq!(status["repaired"], 0);
}

#[tokio::test]
async fn maintenance_cloud_requires_scope_and_background_consent() {
    use labui_chat::generation_settings::{Profile, Provider};
    let (_dir, cfg) = fixture(true);
    seed(&cfg);
    let mut profile = Profile::default_for(Provider::OpenaiCompatible, &cfg);
    profile.model = "fixture".into();
    profile.allow_cloud_context = true;
    profile.base_url = "http://127.0.0.1:9/v1".into();
    let app = router(cfg);
    json(
        &app,
        "PUT",
        "/api/settings/generation",
        json!({"profile":profile,"api_key":"fixture-only"}),
    )
    .await;
    let status = json(&app, "GET", "/api/rag/summaries/build/status", Value::Null).await;
    assert_eq!(status["cloud"], true);
    for path in [
        "/api/rag/paper/summarize?id=paper_a&scope=lmstudio".to_string(),
        format!(
            "/api/rag/summaries/build?scope={}",
            status["scope"].as_str().unwrap()
        ),
    ] {
        assert_eq!(
            request(&app, "POST", &path, json!({})).await.status(),
            StatusCode::CONFLICT
        );
    }
    assert!(!status.to_string().contains("fixture-only"));
}

#[tokio::test]
async fn maintenance_summary_stop_keeps_completed_work_and_filters_clips() {
    let (_dir, mut cfg) = fixture(true);
    seed(&cfg);
    let conn = db::open_rw(&cfg.rag_db_path()).unwrap();
    conn.execute(
        "UPDATE chunks SET text=?",
        ["The sample was measured with an independent sensor. ".repeat(200)],
    )
    .unwrap();
    conn.execute("INSERT INTO chunks VALUES('clip_1','paper_a','Saved highlight',1,1,1000000,'private clip')",[]).unwrap();
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let (a, b) = (started.clone(), release.clone());
    let server=Router::new().route("/v1/chat/completions",axum::routing::post(move |Json(v):Json<Value>|async move{
        assert_eq!(v["model"],"selected");
        assert!(!v.to_string().contains("private clip"));
        assert!(v["messages"][1]["content"].as_str().unwrap().chars().count()<8100);
        a.notify_one();b.notified().await;
        Json(json!({"choices":[{"finish_reason":"stop","message":{"content":"<think>hidden</think>Final summary."}}]}))
    }));
    let task = mock(&mut cfg, server).await;
    let app = router(cfg.clone());
    let url = "/api/rag/summaries/build?model=selected&scope=lmstudio";
    assert_eq!(json(&app, "POST", url, json!({})).await["total"], 2);
    tokio::time::timeout(std::time::Duration::from_secs(3), started.notified())
        .await
        .unwrap();
    for other in [
        url,
        "/api/rag/ingest/run?force=true",
        "/api/rag/paper/summarize?id=paper_a",
    ] {
        assert_eq!(
            request(&app, "POST", other, json!({})).await.status(),
            StatusCode::CONFLICT
        );
    }
    json(&app, "POST", "/api/rag/summaries/build/stop", json!({})).await;
    release.notify_one();
    let status = finished(&app, "/api/rag/summaries/build/status").await;
    assert_eq!(status["generated"], 1);
    assert_eq!(status["pending"], 1);
    task.abort();
    let cached = json(
        &app,
        "POST",
        "/api/rag/paper/summarize?id=paper_a",
        json!({}),
    )
    .await;
    assert_eq!(cached["summary"], "Final summary.");
    assert!(cached.get("source_pdf").is_none());
}

#[tokio::test]
async fn maintenance_rebuild_stops_on_concurrent_changes() {
    let (_dir, mut cfg) = fixture(true);
    seed(&cfg);
    let conn = db::open_rw(&cfg.rag_db_path()).unwrap();
    labui_ingest::index::insert_vec(&conn, "source_chunk", &[1., 0., 0., 0.]).unwrap();
    let db_path = cfg.rag_db_path();
    let server = Router::new().route(
        "/v1/embeddings",
        axum::routing::post(move || async move {
            let other = db::open_rw(&db_path).unwrap();
            other
                .execute(
                    "UPDATE papers SET title='Concurrent edit' WHERE paper_id='paper_a'",
                    [],
                )
                .unwrap();
            Json(json!({"data":[{"index":0,"embedding":[0.,1.,0.,0.]}]}))
        }),
    );
    let task = mock(&mut cfg, server).await;
    let app = router(cfg.clone());
    json(&app, "POST", "/api/rag/ingest/run?force=true", json!({})).await;
    let status = finished(&app, "/api/rag/ingest/status").await;
    assert_eq!(status["last_returncode"], 1);
    assert!(
        status["message"].as_str().unwrap().contains("changed"),
        "{status}"
    );
    assert_eq!(
        conn.query_row(
            "SELECT title FROM papers WHERE paper_id='paper_a'",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "Concurrent edit"
    );
    let vector: Vec<u8> = conn
        .query_row(
            "SELECT embedding FROM chunks_vec WHERE chunk_id='source_chunk'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(&vector[..4], &1f32.to_le_bytes());
    task.abort();
}

#[tokio::test]
async fn maintenance_cancel_discards_staged_vectors() {
    let (_dir, mut cfg) = fixture(true);
    seed(&cfg);
    let conn = db::open_rw(&cfg.rag_db_path()).unwrap();
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let (a, b) = (started.clone(), release.clone());
    let server = Router::new().route(
        "/v1/embeddings",
        axum::routing::post(move || async move {
            a.notify_one();
            b.notified().await;
            Json(json!({"data":[{"index":0,"embedding":[0.,1.,0.,0.]}]}))
        }),
    );
    let task = mock(&mut cfg, server).await;
    let app = router(cfg.clone());
    json(&app, "POST", "/api/rag/ingest/run?force=true", json!({})).await;
    tokio::time::timeout(std::time::Duration::from_secs(3), started.notified())
        .await
        .unwrap();
    assert_eq!(
        request(&app, "POST", "/api/rag/reprocess-garbled", json!({}))
            .await
            .status(),
        StatusCode::CONFLICT
    );
    json(&app, "POST", "/api/rag/ingest/stop", json!({})).await;
    release.notify_one();
    let status = finished(&app, "/api/rag/ingest/status").await;
    assert_eq!(status["stage"], "stopped");
    assert_eq!(
        conn.query_row("SELECT COUNT(*) FROM chunks_vec", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        conn.query_row(
            "SELECT COUNT(*) FROM chunks_fts WHERE chunks_fts MATCH 'passage'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
    task.abort();
}

#[tokio::test]
async fn maintenance_no_ocr_models_keeps_existing_garbled_text() {
    let (_dir, mut cfg) = fixture(true);
    cfg.environment.insert(
        "RAG_OCR_MODEL_DIR".into(),
        cfg.data_dir.join("no-ocr").to_string_lossy().into_owned(),
    );
    seed(&cfg);
    let conn = db::open_rw(&cfg.rag_db_path()).unwrap();
    let original = "▼▲●◆ ".repeat(200);
    conn.execute("UPDATE chunks SET text=?", [&original])
        .unwrap();
    let app = router(cfg);
    json(&app, "POST", "/api/rag/reprocess-garbled", json!({})).await;
    let status = finished(&app, "/api/rag/reprocess-garbled/status").await;
    assert_eq!(status["found"], 1);
    assert_eq!(status["failed"], 1);
    assert_eq!(status["repaired"], 0);
    assert!(status["message"].as_str().unwrap().contains("OCR models"));
    assert_eq!(
        conn.query_row("SELECT text FROM chunks", [], |r| r.get::<_, String>(0))
            .unwrap(),
        original
    );
}
