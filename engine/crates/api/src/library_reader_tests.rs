//! Isolated API contracts; never use legacy configuration or real inference.
use super::*;
use axum::body::{to_bytes, Body};
use base64::{engine::general_purpose::STANDARD, Engine};
use tower::ServiceExt;
use serde_json::Value;

fn fixture(writes: bool) -> (tempfile::TempDir, Config) {
    let dir=tempfile::Builder::new().prefix("library-reader-").tempdir().unwrap();
    let mut cfg=Config::standalone(dir.path().join("library"));
    cfg.allow_writes=writes; cfg.token=Some("fixture-token".into());
    cfg.embed_dim=4; cfg.lm_studio_url="http://127.0.0.1:9/v1".into();
    (dir,cfg)
}
fn seed(cfg: &Config) {
    std::fs::create_dir_all(cfg.rag_data_dir()).unwrap();
    let conn=labui_core::db::open_rw(&cfg.rag_db_path()).unwrap();
    labui_ingest::index::init_db(&conn,cfg).unwrap();
    conn.execute("INSERT INTO papers(paper_id,title,authors,year,doi,journal,source_pdf) VALUES('paper_a','A Straße paper','A. Scientist',2024,'10.1/test','Test journal','C:\\old\\relocated.pdf')",[]).unwrap();
    conn.execute("INSERT INTO papers(paper_id,title,year) VALUES('paper_b','B paper',2025)",[]).unwrap();
    conn.execute("INSERT INTO chunks VALUES('source_chunk','paper_a','Results',1,2,0,'Fixture source passage')",[]).unwrap();
    labui_ingest::index::rebuild_fts(&conn).unwrap();
    std::fs::create_dir_all(cfg.data_dir.join("papers/nested")).unwrap();
    std::fs::write(cfg.data_dir.join("papers/nested/relocated.pdf"),b"%PDF-1.4\nfixture bytes for authenticated range serving\n%%EOF").unwrap();
}
async fn request(app: &Router, method: &str, path: &str, body: Value) -> Response {
    app.clone().oneshot(Request::builder().method(method).uri(path)
        .header(header::AUTHORIZATION,"Bearer fixture-token")
        .header(header::CONTENT_TYPE,"application/json")
        .body(Body::from(body.to_string())).unwrap()).await.unwrap()
}
async fn json_body(response: Response, expected: StatusCode) -> Value {
    assert_eq!(response.status(),expected);
    serde_json::from_slice(&to_bytes(response.into_body(),16*1024*1024).await.unwrap()).unwrap()
}
async fn json(app: &Router, method: &str, path: &str, body: Value) -> Value {
    json_body(request(app,method,path,body).await,StatusCode::OK).await
}
#[tokio::test]
async fn generator_status_labels_configured_cloud_models_without_inference() {
    use labui_chat::generation_settings::{Profile, Provider};
    let (_dir, cfg) = fixture(true);
    let mut profile = Profile::default_for(Provider::Anthropic, &cfg);
    profile.base_url = "http://127.0.0.1:9/v1".into();
    profile.allow_cloud_context = true;
    profile.model = "fixture-model".into();
    let app = router(cfg);
    json(&app, "PUT", "/api/settings/generation", json!({
        "profile": profile, "api_key": "fixture-only-key"
    })).await;
    let status = json(&app, "GET", "/api/rag/status", json!(null)).await;
    assert_eq!(status["generator_provider_id"], "anthropic");
    assert_eq!(status["generator_provider"], "Anthropic Claude");
    assert_eq!(status["gen_model_name"], "fixture-model");
    assert_eq!(status["generator_configured"], true);
    assert_eq!(status["generator_connection_verified"], false);
    assert_eq!(status["ollama"], true);
    assert_eq!(status["gen_model"], true);
    assert!(!status.to_string().contains("fixture-only-key"));
}

#[tokio::test]
async fn generator_status_identifies_the_provider_even_when_discovery_is_offline() {
    let (_dir, cfg) = fixture(false);
    let app = router(cfg.clone());
    let status = json(&app, "GET", "/api/rag/status", json!(null)).await;
    assert_eq!(status["generator_provider_id"], "lmstudio");
    assert_eq!(status["generator_provider"], "LM Studio");
    assert_eq!(status["generator_configured"], false);
    assert_eq!(status["generator_connection_verified"], false);
    assert_eq!(status["ollama"], false);
    assert_eq!(status["gen_model"], false);
    assert!(!cfg.data_dir.exists());
}

#[tokio::test]
async fn fresh_read_paths_do_not_initialize_library_storage() {
    let (_dir,cfg)=fixture(false);
    let app=router(cfg.clone());
    assert_eq!(json(&app,"GET","/api/rag/library",json!(null)).await["total_all"],0);
    assert_eq!(json(&app,"GET","/api/rag/clips",json!(null)).await,json!([]));
    assert_eq!(request(&app,"GET","/api/rag/pdf?id=missing",json!(null)).await.status(),StatusCode::NOT_FOUND);
    assert!(!cfg.data_dir.exists(),"No persistent DBs on read-only first use");
}
#[tokio::test]
async fn folders_membership_errors_and_delete_preserve_papers() {
    let (_dir,cfg)=fixture(true); seed(&cfg);
    let app=router(cfg.clone());
    let folder=json_body(request(&app,"POST","/api/rag/library/folders",json!({"name":" Brine "})).await,StatusCode::CREATED).await;
    assert_eq!(folder["name"],"Brine");
    assert_eq!(folder["id"].as_str().unwrap().len(),36);
    assert_eq!(request(&app,"POST","/api/rag/library/folders",json!({"name":"brine"})).await.status(),StatusCode::CONFLICT);
    assert_eq!(request(&app,"POST","/api/rag/library/folders",json!({"name":" "})).await.status(),StatusCode::UNPROCESSABLE_ENTITY);
    let assign=|ids: Value, fid: Value|json!({"paper_ids":ids,"folder_id":fid});
    assert_eq!(request(&app,"PUT","/api/rag/library/membership",assign(json!(["paper_a","missing"]),folder["id"].clone())).await.status(),StatusCode::NOT_FOUND);
    assert_eq!(json(&app,"GET","/api/rag/library",json!(null)).await["unfiled"],2);
    assert_eq!(request(&app,"PUT","/api/rag/library/membership",assign(json!(["paper_a"]),json!("missing"))).await.status(),StatusCode::NOT_FOUND);
    json(&app,"PUT","/api/rag/library/membership",assign(json!(["paper_a","paper_b"]),folder["id"].clone())).await;
    let library=json(&app,"GET","/api/rag/library",json!(null)).await;
    assert_eq!(library["unfiled"],0); assert_eq!(library["folders"][0]["count"],2);
    assert_eq!(library["papers"][0]["year"],2024);
    json(&app,"PUT","/api/rag/library/membership",assign(json!(["paper_b"]),Value::Null)).await;
    assert_eq!(json(&app,"GET","/api/rag/library?folder=unfiled",json!(null)).await["papers"][0]["paper_id"],"paper_b");
    json(&app,"DELETE",&format!("/api/rag/library/folders/{}",folder["id"].as_str().unwrap()),json!(null)).await;
    let library=json(&app,"GET","/api/rag/library",json!(null)).await;
    assert_eq!(library["unfiled"],2); assert_eq!(library["total_all"],2); assert_eq!(library["folders"],json!([]));
    let conn=labui_core::db::open_readonly(&cfg.rag_db_path()).unwrap();
    assert_eq!(conn.query_row("SELECT COUNT(*) FROM chunks",[],|r|r.get::<_,i64>(0)).unwrap(),1);
}
#[tokio::test]
async fn list_casefold_pagination_and_optional_jfr_metadata() {
    let (_dir,cfg)=fixture(true); seed(&cfg); let app=router(cfg.clone());
    assert_eq!(json(&app,"GET","/api/rag/library?q=STRASSE",json!(null)).await["total"],1);
    assert_eq!(json(&app,"GET","/api/rag/library?q=2024",json!(null)).await["total"],1);
    assert_eq!(json(&app,"GET","/api/rag/library?page=2&page_size=1",json!(null)).await["papers"][0]["paper_id"],"paper_b");
    assert_eq!(json(&app,"GET","/api/rag/library?page=18446744073709551615",json!(null)).await["papers"],json!([]));
    for path in ["/api/rag/library?page=0","/api/rag/library?page_size=101"] {
        assert_eq!(request(&app,"GET",path,json!(null)).await.status(),StatusCode::UNPROCESSABLE_ENTITY);
    }
    // JFR exists but does not yet have organiser/review tables: still readable.
    assert_eq!(json(&app,"GET","/api/rag/library",json!(null)).await["total_all"],2);
}
#[tokio::test]
async fn organiser_and_clip_mutations_fail_closed_in_read_only_mode() {
    let (_dir,cfg)=fixture(false); let app=router(cfg.clone());
    for (method,path,body) in [
        ("POST","/api/rag/library/folders",json!({"name":"Test"})),
        ("DELETE","/api/rag/library/folders/any",json!(null)),
        ("PUT","/api/rag/library/membership",json!({"paper_ids":["any"],"folder_id":null})),
        ("POST","/api/rag/clips",json!({"paper_id":"any","text":"Test"})),
        ("PATCH","/api/rag/clips/any",json!({"manuscript_id":"Test"})),
        ("DELETE","/api/rag/clips/any",json!(null)),
    ] { assert_eq!(request(&app,method,path,body).await.status(),StatusCode::CONFLICT,"{path}"); }
    assert!(!cfg.data_dir.exists());
}
#[tokio::test]
async fn fresh_paper_metadata_and_relocated_pdf_are_authenticated_and_range_served() {
    let (_dir,cfg)=fixture(true); seed(&cfg); let app=router(cfg.clone());
    let detail=json(&app,"GET","/api/rag/paper?id=paper_a",json!(null)).await;
    assert_eq!(detail["pdf_available"],true);
    assert_eq!(detail["summary"],""); assert_eq!(detail["citation_key"],Value::Null);
    assert_eq!(detail["sections"],json!([{"name":"Results","page_start":1,"page_end":2}]));
    let unauthed=app.clone().oneshot(Request::get("/api/rag/pdf?id=paper_a").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(unauthed.status(),StatusCode::UNAUTHORIZED);
    let range=app.oneshot(Request::get("/api/rag/pdf?id=paper_a&token=fixture-token")
        .header(header::RANGE,"bytes=0-7").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(range.status(),StatusCode::PARTIAL_CONTENT);
    assert_eq!(range.headers()[header::CACHE_CONTROL],"private, no-store");
    assert_eq!(range.headers()[header::CONTENT_TYPE],"application/pdf");
    assert_eq!(&to_bytes(range.into_body(),100).await.unwrap()[..],b"%PDF-1.4");
    let conn=labui_core::db::open_readonly(&cfg.rag_db_path()).unwrap();
    assert!(conn.prepare("SELECT summary FROM papers").is_err(),"Reading must not add summary columns");
}
#[tokio::test]
async fn standalone_pdf_resolver_refuses_external_paths_and_symlinks() {
    let (dir,cfg)=fixture(true); seed(&cfg);
    let external=dir.path().join("private.pdf"); std::fs::write(&external,"private").unwrap();
    assert!(crate::reader::resolve_pdf(&cfg,external.to_str().unwrap()).is_none());
    #[cfg(unix)] {
        std::os::unix::fs::symlink(&external,cfg.data_dir.join("papers/escape.pdf")).unwrap();
        assert!(crate::reader::resolve_pdf(&cfg,cfg.data_dir.join("papers/escape.pdf").to_str().unwrap()).is_none());
    }
    assert!(crate::reader::resolve_pdf(&cfg,"C:\\old\\relocated.pdf").is_some());
    assert!(crate::reader::resolve_pdf(&cfg,"/etc/passwd").is_none());
}
#[tokio::test]
async fn cached_and_legacy_summaries_are_available_without_generating() {
    let (_dir,cfg)=fixture(true); seed(&cfg);
    let conn=labui_core::db::open_rw(&cfg.rag_db_path()).unwrap();
    conn.execute_batch("ALTER TABLE papers ADD COLUMN summary TEXT; UPDATE papers SET summary='Cached finding' WHERE paper_id='paper_a'").unwrap();
    std::fs::create_dir_all(cfg.rag_data_dir().join("summaries")).unwrap();
    std::fs::write(cfg.rag_data_dir().join("summaries/paper_b.md"),"Legacy finding").unwrap();
    let app=router(cfg);
    assert_eq!(json(&app,"GET","/api/rag/paper?id=paper_a",json!(null)).await["summary"],"Cached finding");
    assert_eq!(json(&app,"GET","/api/rag/paper?id=paper_b",json!(null)).await["summary"],"Legacy finding");
}
#[tokio::test]
async fn highlight_lifecycle_works_offline_and_rejects_bad_input() {
    let (_dir,cfg)=fixture(true); seed(&cfg); let app=router(cfg);
    for body in [json!({"paper_id":"../bad","text":"x"}), json!({"paper_id":"paper_a","text":" "}),
        json!({"paper_id":"paper_a","text":"x","page":0})] {
        assert_eq!(request(&app,"POST","/api/rag/clips",body).await.status(),StatusCode::BAD_REQUEST);
    }
    let saved=json(&app,"POST","/api/rag/clips",json!({"paper_id":"paper_a","text":" A saved passage ","note":" Note ","page":2,"rect":[1,2,3,4]})).await;
    assert_eq!(saved["indexed"],false);
    let id=saved["clip_id"].as_str().unwrap();
    let rows=json(&app,"GET","/api/rag/clips?paper_id=paper_a",json!(null)).await;
    assert_eq!(rows[0]["text"],"A saved passage"); assert_eq!(rows[0]["note"],"Note");
    assert_eq!(rows[0]["rect"],"[1, 2, 3, 4]");
    json(&app,"PATCH",&format!("/api/rag/clips/{id}"),json!({"manuscript_id":" fixture "})).await;
    assert_eq!(json(&app,"GET","/api/rag/clips?manuscript_id=fixture",json!(null)).await[0]["clip_id"],id);
    json(&app,"DELETE",&format!("/api/rag/clips/{id}"),json!(null)).await;
    assert_eq!(json(&app,"GET","/api/rag/clips",json!(null)).await,json!([]));
    assert_eq!(request(&app,"DELETE",&format!("/api/rag/clips/{id}"),json!(null)).await.status(),StatusCode::NOT_FOUND);
}
#[tokio::test]
async fn figure_validation_storage_and_image_containment() {
    let (dir,cfg)=fixture(true); seed(&cfg); let app=router(cfg.clone());
    for value in ["bad base64","data:image/png;base64,aGVsbG8="] {
        assert_eq!(request(&app,"POST","/api/rag/clips",json!({"paper_id":"paper_a","type":"figure","image_b64":value})).await.status(),StatusCode::BAD_REQUEST);
    }
    assert!(!cfg.rag_data_dir().join("clips").exists());
    let mut bytes=std::io::Cursor::new(vec![]);
    ::image::DynamicImage::new_rgb8(20,20).write_to(&mut bytes,::image::ImageFormat::Png).unwrap();
    let raw=bytes.into_inner();
    let saved=json(&app,"POST","/api/rag/clips",json!({"paper_id":"paper_a","type":"figure","image_b64":STANDARD.encode(&raw)})).await;
    let id=saved["clip_id"].as_str().unwrap();
    let response=request(&app,"GET",&format!("/api/rag/clips/{id}/image"),Value::Null).await;
    assert_eq!(response.status(),StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE],"image/png");
    assert_eq!(&to_bytes(response.into_body(),10000).await.unwrap()[..],raw);
    let outside=dir.path().join("private.png"); std::fs::write(&outside,&raw).unwrap();
    let conn=labui_core::db::open_rw(&cfg.rag_data_dir().join("clips.db")).unwrap();
    conn.execute("UPDATE clips SET image_path=? WHERE clip_id=?",rusqlite::params![outside.to_str().unwrap(),id]).unwrap();
    assert_eq!(request(&app,"GET",&format!("/api/rag/clips/{id}/image"),Value::Null).await.status(),StatusCode::NOT_FOUND);
    json(&app,"DELETE",&format!("/api/rag/clips/{id}"),json!(null)).await;
    assert!(outside.exists(),"Deletion must not follow a tampered storage path");
}
#[tokio::test]
async fn saved_highlights_are_searchable_and_delete_removes_vectors_and_fts() {
    let (_dir,mut cfg)=fixture(true); seed(&cfg);
    let server=axum::Router::new().route("/v1/embeddings",axum::routing::post(||async {
        Json(json!({"data":[{"index":0,"embedding":[1.0,0.0,0.0,0.0]}]}))
    }));
    let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    cfg.lm_studio_url=format!("http://{}/v1",listener.local_addr().unwrap());
    let task=tokio::spawn(async move { axum::serve(listener,server).await.unwrap(); });
    let app=router(cfg.clone());
    let saved=json(&app,"POST","/api/rag/clips",json!({"paper_id":"paper_a","text":"Uniquehighlight evidence","page":3})).await;
    assert_eq!(saved["indexed"],true);
    let id=saved["clip_id"].as_str().unwrap();
    let conn=labui_core::db::open_readonly(&cfg.rag_db_path()).unwrap();
    let cid=format!("clip_{id}");
    assert_eq!(conn.query_row("SELECT page_start FROM chunks WHERE chunk_id=?",[&cid],|r|r.get::<_,i64>(0)).unwrap(),3);
    assert_eq!(conn.query_row("SELECT COUNT(*) FROM chunks_vec WHERE chunk_id=?",[&cid],|r|r.get::<_,i64>(0)).unwrap(),1);
    assert_eq!(conn.query_row("SELECT COUNT(*) FROM chunks_fts WHERE chunks_fts MATCH 'Uniquehighlight'",[],|r|r.get::<_,i64>(0)).unwrap(),1);
    json(&app,"DELETE",&format!("/api/rag/clips/{id}"),json!(null)).await;
    for table in ["chunks","chunks_vec"] {
        assert_eq!(conn.query_row(&format!("SELECT COUNT(*) FROM {table} WHERE chunk_id=?"),[&cid],|r|r.get::<_,i64>(0)).unwrap(),0);
    }
    assert_eq!(conn.query_row("SELECT COUNT(*) FROM chunks_fts WHERE chunks_fts MATCH 'Uniquehighlight'",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    task.abort();
}

#[tokio::test]
async fn citations_and_reordered_manuscript_survive_restart() {
    let (_dir, cfg) = fixture(true);
    seed(&cfg);
    let app = router(cfg.clone());
    let picks = json(&app,"GET","/api/rag/citations/autocomplete?q=a",json!(null)).await;
    assert_eq!(picks["citations"].as_array().unwrap().len(), 2);
    let sync = "/api/rag/citations/sync";
    assert_eq!(json(&app,"POST",sync,json!({})).await["synced"], 2);
    assert_eq!(json(&app,"POST",sync,json!({})).await["synced"], 0);
    let project = json_body(request(&app,"POST","/api/rag/projects",json!({"title":"Test"})).await,StatusCode::CREATED).await;
    let path = format!("/api/rag/projects/{}", project["id"].as_str().unwrap());
    for (title, content) in [("Intro","A @scientist2024 and @paper_a."),("Results","B @paper_b.")] {
        json_body(request(&app,"POST",&format!("{path}/files"),json!({"title":title,"content":content})).await,StatusCode::CREATED).await;
    }
    let intro = format!("{path}/files/intro");
    let rev = request(&app,"GET",&intro,json!(null)).await.headers()["x-content-revision"].clone();
    let draft = json!({"content":"See @scientist2024 and @paper_a.","base_revision":rev.to_str().unwrap()});
    json(&app,"PUT",&intro,draft.clone()).await;
    assert_eq!(request(&app,"PUT",&intro,draft).await.status(),StatusCode::CONFLICT);
    json(&app,"PUT",&format!("{path}/files/order"),json!({"slugs":["results","intro"]})).await;
    drop(app);
    let app = router(Config {allow_writes:false, ..cfg});
    assert_eq!(request(&app,"POST",sync,json!({})).await.status(),StatusCode::CONFLICT);
    let refs = json(&app,"GET",&format!("{path}/citations"),json!(null)).await;
    assert_eq!(refs["citations"].as_array().unwrap().len(), 2);
    assert_eq!(refs["citations"][0]["paper_id"], "paper_b");
    for (format, expected) in [("md","See [2] and [2]."),("html","See [2] and [2]."),("bibtex","@article{scientist2024,")] {
        let resp = request(&app,"GET",&format!("{path}/export?format={format}"),json!(null)).await;
        assert_eq!(resp.status(),StatusCode::OK);
        let text = String::from_utf8(to_bytes(resp.into_body(),1_000_000).await.unwrap().to_vec()).unwrap();
        assert_eq!(text.matches(expected).count(),1);
    }
}

// Opt-in offline replay. Only copy a closed acceptance fixture into a fresh
// temporary directory. Never open the original database through SQLite.
#[tokio::test]
#[ignore = "requires a private, successful three-paper acceptance capture"]
async fn replay_saved_evidence_offline() -> anyhow::Result<()> {
    use labui_retrieval::search::{bm25_search, dense_search, fetch_chunks};
    use std::path::Path;
    let capture = PathBuf::from(std::env::var("LABUI_ACCEPTANCE_SSE")?).canonicalize()?;
    let root = capture.parent().unwrap();
    assert_eq!(root.parent(), Some(Path::new("/tmp/opencode")));
    assert!(root.file_name().unwrap().to_string_lossy().starts_with("labui-acceptance."));
    let (_dir, mut cfg) = fixture(true);
    let source = root.join("library/rag");
    std::fs::create_dir_all(cfg.rag_data_dir())?;
    for name in ["rag.db", "memory.db"] {
        let wal = source.join(format!("{name}-wal"));
        assert!(!wal.try_exists()? || wal.metadata()?.len() == 0);
        std::fs::copy(source.join(name), cfg.rag_data_dir().join(name))?;
    }
    let conn = labui_core::db::open_readonly(&cfg.rag_db_path())?;
    let (id, bytes): (String, Vec<u8>) = conn.query_row(
        "SELECT chunk_id, embedding FROM chunks_vec ORDER BY chunk_id LIMIT 1", [], |r| Ok((r.get(0)?,r.get(1)?)))?;
    let vector: Vec<f32> = bytes.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
    assert!(vector.iter().all(|x| x.is_finite()) && vector.iter().any(|x| *x != 0.0));
    cfg.embed_dim = vector.len() as _;
    let neighbors = dense_search(&conn, &vector, 3, None)?;
    assert!(neighbors.contains(&id));
    let terms = bm25_search(&conn, "nanobubble stability", 3, None)?;
    assert!(!fetch_chunks(&conn, &terms)?.is_empty());
    drop(conn);
    let events = std::fs::read_to_string(capture)?;
    let frame = |name: &str| -> anyhow::Result<Value> {
        let tag = format!("event: {name}\ndata: ");
        let data = events.split("\n\n").find_map(|x| x.trim().strip_prefix(&tag)).ok_or_else(||anyhow::anyhow!("Missing event"))?;
        Ok(serde_json::from_str(data)?)
    };
    let app = router(cfg.clone());
    let session = frame("session")?;
    let sid = session["session_id"].as_str().unwrap();
    let chat = json(&app,"GET",&format!("/api/rag/sessions/{sid}"),json!(null)).await;
    let last = chat["turns"].as_array().unwrap().last().unwrap();
    let done = frame("done")?;
    assert!(done["citations_ok"] == true && last["content"] == done["answer"]);
    let sources = frame("papers")?;
    assert!(last["sources"] == sources["papers"]);
    let papers = sources["papers"].as_array().unwrap();
    assert!(last["papers"].as_array().unwrap().iter().eq(papers.iter().map(|p| &p["paper_id"])));
    let answer = done["answer"].as_str().unwrap();
    let body = answer.split("\n## References").next().unwrap();
    let cited = labui_chat::citations::extract_cited_numbers(body, papers.len());
    assert!(!cited.is_empty());
    let note = json(&app,"POST","/api/rag/notes",json!({"title":"Replay","content":answer})).await;
    let catalog = "/api/rag/citations/sync";
    json(&app,"POST",catalog,json!({})).await;
    let rows = json(&app,"GET","/api/rag/citations/autocomplete?q=",json!(null)).await;
    let candidates = rows["citations"].as_array().unwrap();
    assert_eq!(candidates.len(),3);
    let project = json_body(request(&app,"POST","/api/rag/projects",json!({"title":"Replay"})).await,StatusCode::CREATED).await;
    let path = format!("/api/rag/projects/{}",project["id"].as_str().unwrap());
    let mut draft = String::new();
    let mut ids = vec![];
    for n in cited {
        let paper = papers.iter().find(|p| p["n"] == n).unwrap();
        let row = candidates.iter().find(|p| p["paper_id"] == paper["paper_id"]).unwrap();
        ids.push(row["paper_id"].clone());
        draft.push_str(&format!("@{} @{}\n", row["citation_key"].as_str().unwrap(), row["paper_id"].as_str().unwrap()));
    }
    json_body(request(&app,"POST",&format!("{path}/files"),json!({"title":"Evidence","content":draft})).await,StatusCode::CREATED).await;
    drop(app);
    let app = router(cfg);
    let note_id = note["id"].as_str().unwrap();
    let reopened = json(&app,"GET",&format!("/api/rag/notes/{note_id}"),json!(null)).await;
    assert!(reopened["content"].as_str().unwrap().contains(answer.trim()));
    let refs = json(&app,"GET",&format!("{path}/citations"),json!(null)).await;
    let rows = refs["citations"].as_array().unwrap();
    assert!(rows.iter().map(|r| &r["paper_id"]).eq(ids.iter()));
    for fmt in ["md","html","bibtex"] {
        let resp = request(&app,"GET",&format!("{path}/export?format={fmt}"),json!(null)).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let text = String::from_utf8(to_bytes(resp.into_body(),1_000_000).await?.to_vec())?;
        if fmt == "bibtex" { assert_eq!(text.matches("@article{").count(),ids.len()); }
        else { assert!(text.contains("[1] [1]") && text.contains("References")); }
    }
    println!("Replayed {} linked sources with {}-dimensional stored vectors", ids.len(),vector.len());
    Ok(())
}

#[tokio::test]
async fn tracker_push_rolls_back_links_and_preserves_other_manuscripts() {
    let (_dir, cfg) = fixture(true);
    let app = router(cfg.clone());
    let project = json_body(request(&app,"POST","/api/rag/projects",json!({"title":"Round trip"})).await,StatusCode::CREATED).await;
    let path = format!("/api/rag/projects/{}",project["id"].as_str().unwrap());
    let push = format!("{path}/push-jfr");
    let empty = json_body(request(&app,"POST",&push,json!({})).await,StatusCode::BAD_REQUEST).await;
    assert_eq!(empty["detail"], "Add text to the abstract or first section before saving the manuscript.");
    json_body(request(&app,"POST",&format!("{path}/files"),json!({"title":"Abstract","content":"Original abstract."})).await,StatusCode::CREATED).await;
    let db = labui_lab::open(&labui_lab::Paths::from_config(&cfg)).unwrap();
    db.execute_batch("CREATE TRIGGER reject_insert BEFORE INSERT ON manuscript BEGIN SELECT RAISE(ABORT,'simulated'); END;").unwrap();
    assert_eq!(request(&app,"POST",&push,json!({})).await.status(), StatusCode::BAD_REQUEST);
    assert!(json(&app,"GET",&path,json!(null)).await["jfr_manuscript_id"].is_null());
    db.execute_batch("DROP TRIGGER reject_insert").unwrap();
    assert_eq!(json(&app,"POST",&push,json!({})).await["created"],true);
    let id = json(&app,"GET",&path,json!(null)).await["jfr_manuscript_id"].clone();
    let record = format!("/api/manuscripts/{}", id.as_str().unwrap());
    let original = json(&app,"GET",&record,json!(null)).await;
    let base = json!({"base_revision":original["revision"]});
    assert_eq!(json(&app,"POST",&push,base).await["created"],false);
    let before = json(&app,"GET",&record,json!(null)).await;
    let edit = json!({"base_revision":before["revision"],"title":"Round trip","abstract":"Edited",
        "principal_claim":"Preserve this", "techniques":["microscopy"], "bibtex_key":"study"});
    json(&app,"PUT",&record,edit).await;
    assert_eq!(request(&app,"POST",&push,json!({"base_revision":before["revision"]})).await.status(), StatusCode::CONFLICT);
    assert_eq!(json(&app,"GET",&record,json!(null)).await["abstract"],"Edited");
    json(&app,"PUT",&path,json!({"jfr_manuscript_id":"","title":"Unrelated"})).await;
    assert_eq!(request(&app,"POST",&push,json!({})).await.status(),StatusCode::CONFLICT);
    let rows = json(&app,"GET","/api/manuscripts",json!(null)).await;
    assert_eq!(rows.as_array().unwrap().len(),1);
    assert_eq!(rows[0]["title"],"Round trip");
}

#[tokio::test]
async fn manuscript_registry_rejects_stale_edits_and_preserves_metadata() {
    let (_dir, mut cfg) = fixture(true);
    let app = router(cfg.clone());
    let path = "/api/manuscripts/study.1";
    let new = json!({"ms_id":"study.1","title":"Original","principal_claim":"One","abstract":"Text",
        "abstract_format":"structured_hmf","figures":["A"],"techniques":["x"],"bibtex_key":"key"});
    let create = |body| request(&app,"POST","/api/manuscripts",body);
    assert_eq!(create(new.clone()).await.status(),StatusCode::CREATED);
    assert_eq!(create(new).await.status(),StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(create(json!({"ms_id":"../other","title":"Bad"})).await.status(),StatusCode::UNPROCESSABLE_ENTITY);
    let original = json(&app,"GET",path,json!(null)).await;
    let edit = json!({"base_revision":original["revision"],"title":"Updated","principal_claim":"Two",
        "abstract":"Revised","techniques":["a","b"],"bibtex_key":null});
    let saved = json(&app,"PUT",path,edit.clone()).await;
    assert_ne!(saved["revision"],original["revision"]);
    for field in ["id","created_at","abstract_format","figures_json"] {
        assert_eq!(saved[field],original[field]);
    }
    assert_eq!(saved["title"],"Updated");
    assert!(saved["bibtex_key"].is_null());
    assert_eq!(request(&app,"PUT",path,edit.clone()).await.status(),StatusCode::CONFLICT);
    assert_eq!(request(&app,"PUT",path,json!({"title":"Partial"})).await.status(),StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(request(&app,"GET","/api/manuscripts/gone",json!(null)).await.status(),StatusCode::NOT_FOUND);
    cfg.allow_writes = false;
    let reader = router(cfg);
    assert_eq!(request(&reader,"PUT",path,edit).await.status(),StatusCode::CONFLICT);
    assert_eq!(json(&reader,"GET",path,json!(null)).await,saved);
}

#[tokio::test]
async fn research_memory_search_delete_and_restart() {
    let (_dir,mut cfg)=fixture(true);
    let app=router(cfg.clone());
    let url="/api/rag/memory";
    let search="/api/rag/memory/search";
    assert_eq!(json(&app,"GET",url,json!(null)).await,json!([]));
    assert_eq!(request(&app,"POST",url,json!({"content":" ", "memory_type":"note"})).await.status(),StatusCode::UNPROCESSABLE_ENTITY);
    let saved=json(&app,"POST",url,json!({"content":"Bubble stability","memory_type":"finding","source_session":"chat-1"})).await;
    let id=saved["memory_id"].as_str().unwrap();
    let endpoint=format!("{url}/{id}");
    let other=json(&app,"POST",url,json!({"content":"Surface tension","memory_type":"hypothesis"})).await;
    let other_id=other["memory_id"].as_str().unwrap();
    let keywords=json!({"query":"Bubble? OR \"stability\"","keyword_only":true});
    let hits=json(&app,"POST",search,keywords.clone()).await;
    assert_eq!(hits.as_array().unwrap().len(),1);
    assert_eq!(hits[0]["source_session"],"chat-1");
    assert_eq!(hits[0]["indexed"],0);
    assert_eq!(request(&app,"POST",search,json!({"query":"bubble"})).await.status(),StatusCode::CONFLICT);
    assert_eq!(memory::store_vector(&cfg,id,"Stale",&[0.,1.,0.,0.]).unwrap_err().0,StatusCode::CONFLICT);
    let _=memory::store_vector(&cfg,id,"Bubble stability",&[0.,1.,0.,0.]).unwrap();
    let _=memory::store_vector(&cfg,other_id,"Surface tension",&[1.,0.,0.,0.]).unwrap();
    assert_eq!(request(&app,"POST",&format!("{endpoint}/index"),json!({})).await.status(),StatusCode::CONFLICT);
    let rows=memory::ranked(&cfg,"bubble",Some(&[1.,0.,0.,0.])).unwrap().0;
    assert_eq!(rows[0]["memory_id"],id,"keyword plus dense outranks dense only");
    assert_eq!(rows[0]["indexed"],1);
    assert_eq!(rows[1]["memory_id"],other_id);
    let mut mismatch=cfg.clone();
    mismatch.embed_model="different".to_string();
    assert_eq!(request(&router(mismatch),"POST",search,json!({"query":"x"})).await.status(),StatusCode::CONFLICT);
    cfg.allow_writes=false;
    let readonly=router(cfg.clone());
    assert_eq!(json(&readonly,"GET",url,json!(null)).await.as_array().unwrap().len(),2);
    for (method, route, payload) in [("DELETE",endpoint.clone(),json!(null)),("POST",format!("{endpoint}/index"),json!({})),
        ("POST",url.to_string(),json!({"content":"blocked","memory_type":"finding"}))] {
        assert_eq!(request(&readonly,method,&route,payload).await.status(),StatusCode::CONFLICT);
    }
    json(&app,"DELETE",&endpoint,json!(null)).await;
    assert_eq!(request(&app,"DELETE",&endpoint,json!(null)).await.status(),StatusCode::NOT_FOUND);
    let reopened=router(cfg.clone());
    assert_eq!(json(&reopened,"POST",search,keywords).await,json!([]));
    assert_eq!(json(&reopened,"GET",url,json!(null)).await[0]["memory_id"],other_id);
    let c=labui_core::db::open_readonly(&cfg.rag_data_dir().join("memory.db")).unwrap();
    for table in ["memories","memories_fts","memories_vec"] {
        assert_eq!(c.query_row(&format!("SELECT memory_id FROM {table}"),[],|r| r.get::<_,String>(0)).unwrap(),other_id);
        assert_eq!(c.query_row(&format!("SELECT count(*) FROM {table}"),[],|r| r.get::<_,usize>(0)).unwrap(),1);
    }
    drop(c);
    json(&app,"DELETE",&format!("{url}/{other_id}"),json!(null)).await;
    cfg.allow_writes=true;
    cfg.embed_dim=2;
    cfg.embed_model="replacement".into();
    let next=json(&app,"POST",url,json!({"memory_type":"note","content":"New index"})).await;
    let _=memory::store_vector(&cfg,next["memory_id"].as_str().unwrap(),"New index",&[0.,1.]).unwrap();
    assert_eq!(memory::ranked(&cfg,"x",Some(&[0.,1.])).unwrap().0[0]["content"],"New index");
}

#[tokio::test]
async fn research_memory_legacy_and_index_failure_preserve_data() {
    let (_dir,mut cfg)=fixture(false);
    let url="/api/rag/memory";
    let app=router(cfg.clone());
    assert_eq!(json(&app,"GET",url,json!(null)).await,json!([]));
    assert!(!cfg.data_dir.exists());
    cfg.allow_writes=true;
    let app=router(cfg.clone());
    let c=labui_core::db::open_rw(&cfg.rag_data_dir().join("memory.db")).unwrap();
    c.execute_batch("CREATE TABLE memories(memory_id TEXT,content TEXT,memory_type TEXT,importance REAL,source_query TEXT,created_at REAL,access_count INTEGER);
        INSERT INTO memories VALUES('old','Water transport','insight',0.7,'Why?',1,0);").unwrap();
    let search="/api/rag/memory/search";
    let q=json!({"query":"transport","keyword_only":true});
    assert_eq!(json(&app,"POST",search,q.clone()).await[0]["memory_id"],"old");
    json(&app,"POST",url,json!({"content":"Next","memory_type":"note"})).await;
    assert_eq!(json(&app,"POST",search,q).await[0]["memory_id"],"old");
    c.execute_batch("CREATE TABLE memories_vec(memory_id TEXT);
        INSERT INTO memories_vec VALUES('old');
        CREATE TRIGGER reject BEFORE DELETE ON memories_vec BEGIN SELECT RAISE(ABORT,'blocked'); END;").unwrap();
    assert_eq!(request(&app,"DELETE",&format!("{url}/old"),json!(null)).await.status(),StatusCode::INTERNAL_SERVER_ERROR);
    for table in ["memories","memories_fts","memories_vec"] {
        assert_eq!(c.query_row(&format!("SELECT count(*) FROM {table} WHERE memory_id='old'"),[],|r| r.get::<_,usize>(0)).unwrap(),1);
    }
}

#[tokio::test]
async fn style_samples_bank_and_context_follow_the_independent_library() {
    let (_dir,mut cfg) = fixture(false);
    cfg.skills_dir_override=Some(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Local_Rag/rag/skills"));
    let root="/api/rag/style";
    let bank="/api/rag/style/phrasebank";
    let hide=format!("{bank}/hide");
    let ctx=format!("{bank}/context");
    let ro=router(cfg.clone());
    assert_eq!(json(&ro,"GET",root,json!(null)).await,json!([]));
    assert_eq!(json(&ro,"GET",bank,json!(null)).await["cards"].as_array().unwrap().len(),39);
    let body=json!({"title":"My draft","content":"Thus, the sample was stable. Thus, the sample stayed clear."});
    assert_eq!(request(&ro,"POST",root,body.clone()).await.status(),StatusCode::CONFLICT);
    assert!(!cfg.data_dir.exists());
    cfg.allow_writes=true;
    let app=router(cfg.clone());
    let sample=json(&app,"POST",root,body.clone()).await;
    assert_eq!(sample["id"],"My_draft");
    let record=format!("{root}/My_draft");
    let saved=json(&app,"GET",&record,json!(null)).await;
    assert_eq!(saved["content"],body["content"]);
    let initial=json(&app,"POST",&format!("{bank}/rebuild"),json!({})).await;
    assert_eq!(initial["stats"]["matched"],2);
    assert_eq!(initial["moves"][0]["move"],"Inference");
    assert_eq!(initial["openers"][0]["count"],2);
    assert!(initial["connectives"].as_array().unwrap().iter().any(|c|c["status"]=="over"));
    let phrase="6b2ef2429e94";
    let hidden=json(&app,"POST",&hide,json!({"ids":[phrase]})).await;
    assert_eq!(hidden["bank"]["stats"]["matched"],1);
    assert_eq!(json(&ro,"GET",bank,json!(null)).await["stats"]["hidden"],1);
    assert_eq!(request(&ro,"POST",&hide,json!({"ids":["all"],"hidden":false})).await.status(),StatusCode::CONFLICT);
    assert_eq!(json(&app,"GET",&record,json!(null)).await,saved);
    let moves=json(&app,"GET","/api/rag/skills/phrases?section=Methods",json!(null)).await;
    assert_eq!(moves["moves"][0]["sec"],"3. Methods");
    assert!(moves["moves"].as_array().unwrap().iter().all(|m|m["sec"]=="3. Methods" || m["general"]==true));
    let restored=json(&app,"POST",&hide,json!({"ids":["all"],"hidden":false})).await;
    assert_eq!(restored["bank"]["stats"]["matched"],2);
    let snapshot=json(&app,"GET",&ctx,json!(null)).await;
    assert!(snapshot["text"].as_str().unwrap().contains("Thus, the sample"));
    let query=json!({"query":"Draft a paragraph","agent":"chat","style_revision":snapshot["revision"]});
    assert_eq!(request(&app,"POST","/api/rag/query",query.clone()).await.status(),StatusCode::UNPROCESSABLE_ENTITY);
    let mut query=query;
    query["agent"]=json!("writing");
    assert_eq!(json(&app,"POST",root,json!({"title":"My draft","content":"Another sample."})).await["id"],"My_draft_2");
    assert_eq!(request(&app,"POST","/api/rag/query",query).await.status(),StatusCode::CONFLICT);
    let deletion=format!("{record}?revision={}",saved["revision"].as_str().unwrap());
    assert_eq!(request(&ro,"DELETE",&deletion,json!(null)).await.status(),StatusCode::CONFLICT);
    std::fs::write(cfg.style_dir().join("My_draft.md"),"External edit").unwrap();
    assert_eq!(request(&app,"DELETE",&deletion,json!(null)).await.status(),StatusCode::CONFLICT);
    let current=json(&app,"GET",&record,json!(null)).await;
    assert_eq!(current["content"],"External edit");
    json(&app,"DELETE",&format!("{record}?revision={}",current["revision"].as_str().unwrap()),json!(null)).await;
    assert_eq!(json(&app,"GET",root,json!(null)).await.as_array().unwrap().len(),1);
}

#[tokio::test]
async fn style_protects_existing_files_and_limits_shared_text() {
    let (_dir,cfg)=fixture(true);
    let app=router(cfg.clone());
    let dir=cfg.style_dir();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("paper.txt"),"Original paper").unwrap();
    std::fs::write(dir.join(".ignored.md"),"Secret").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.join(".ignored.md"),dir.join("link.md")).unwrap();
    let root="/api/rag/style";
    assert_eq!(json(&app,"GET",root,json!(null)).await.as_array().unwrap().len(),1);
    let new=json(&app,"POST",root,json!({"title":"../paper","content":"β".repeat(15000)})).await;
    assert_eq!(new["id"],"paper_2");
    let ctx=json(&app,"GET","/api/rag/style/phrasebank/context",json!(null)).await;
    let text=ctx["text"].as_str().unwrap();
    assert_eq!(text.chars().count(),12000);
    assert!(!text.contains("Secret"));
    let mut messages=vec![json!({"content":"system"}),json!({"content":"user"})];
    rag::apply_writing_style(&mut messages,"standard",Some("example prose"));
    assert_eq!(messages[0]["content"],"system\n\nstandard");
    assert!(messages[1]["content"].as_str().unwrap().ends_with("example prose\n# End of samples\n\nuser"));
    assert_eq!(std::fs::read_to_string(dir.join("paper.txt")).unwrap(),"Original paper");
}

#[tokio::test]
async fn workspace_overviews_are_authenticated_and_do_not_initialize_storage() {
    let (_dir, cfg) = fixture(false);
    let app = router(cfg.clone());
    let unauth = Request::get("/api/workspaces/lab").body(Body::empty()).unwrap();
    assert_eq!(app.clone().oneshot(unauth).await.unwrap().status(), StatusCode::UNAUTHORIZED);
    for (space, counter, list) in [
        ("lab", "open_tasks", "tasks"),
        ("research", "session_count", "findings"),
        ("writing", "manuscript_count", "projects"),
    ] {
        let data = json(&app, "GET", &format!("/api/workspaces/{space}"), Value::Null).await;
        assert_eq!(data["space"], space);
        assert_eq!(data[counter], 0);
        assert_eq!(data[list], json!([]));
    }
    assert_eq!(request(&app, "GET", "/api/workspaces/unknown", Value::Null).await.status(), StatusCode::NOT_FOUND);
    assert!(!cfg.data_dir.exists());
    std::fs::create_dir_all(cfg.rag_data_dir()).unwrap();
    std::fs::write(cfg.rag_db_path(), b"damaged").unwrap();
    let response = request(&app, "GET", "/api/workspaces/research", Value::Null).await;
    assert_eq!(json_body(response, StatusCode::SERVICE_UNAVAILABLE).await,
        json!({"detail":"Workspace overview could not be loaded."}));
    assert_eq!(std::fs::read(cfg.rag_db_path()).unwrap(), b"damaged");
}

#[tokio::test]
async fn workspace_lab_orders_open_work_and_separates_results() {
    let (_dir, cfg) = fixture(true);
    let paths = labui_lab::Paths::from_config(&cfg);
    labui_lab::equipment::save_equipment(&paths, &json!({"name":"Meter","calibration_due_on":"2000-01-01"}), None).unwrap();
    labui_lab::equipment::save_equipment(&paths, &json!({"name":"Old meter","status":"retired"}), None).unwrap();
    let c = labui_lab::open(&paths).unwrap();
    c.execute_batch("INSERT INTO task(id,title,due_date,priority,status) VALUES
        ('a','Undated',NULL,'normal','todo'),('b','Later','2099-01-01','high','todo'),
        ('c','Next','2000-01-01','normal','todo'),('d','First','2000-01-01','high','in_progress'),
        ('e','Finished','1999-01-01','high','done'),('f','No date','','low','todo'),('g','Extra',NULL,'normal','todo');
        INSERT INTO experiment(id,name,scheduled_for,status,results_md) VALUES
        ('x','Planning',NULL,'planned',NULL),('y','Running','2026-02-02','in_progress',NULL),
        ('z','Finished',NULL,'done','Private result');
        INSERT INTO manuscript(id,title,abstract,principal_claim,created_at,updated_at)
        VALUES('m','Linked manuscript','abstract','claim','date','date');
        UPDATE experiment SET manuscript_id='m' WHERE id='z';").unwrap();
    let data = json(&router(cfg), "GET", "/api/workspaces/lab", Value::Null).await;
    assert_eq!(data["open_tasks"], 6);
    assert_eq!(data["overdue"], 2);
    assert_eq!(data["tasks"].as_array().unwrap().len(), 5);
    assert_eq!(data["tasks"][0]["id"], "d");
    assert_eq!(data["tasks"][1]["overdue"], 1);
    assert_eq!(data["tasks"][2]["id"], "b");
    assert_eq!(data["planned"], 1);
    assert_eq!(data["running"], 1);
    assert_eq!(data["preparation"][0]["id"], "y");
    assert_eq!(data["results"][0]["has_results"], 1);
    assert_eq!(data["results"][0]["manuscript_title"], "Linked manuscript");
    assert!(!data.to_string().contains("Private result"));
    assert_eq!(data["equipment_count"], 1);
    assert_eq!(data["equipment_attention"], 1);
}

#[tokio::test]
async fn workspace_research_supports_sessions_before_first_memory() {
    let (_dir, cfg) = fixture(true);
    seed(&cfg);
    let (app, state) = router_with_state(cfg);
    state.sessions.create_session("Fixture chat", "matrix").unwrap();
    let url = "/api/workspaces/research";
    let data = json(&app, "GET", url, Value::Null).await;
    assert_eq!(data["paper_count"], 2);
    assert_eq!(data["sessions"][0]["title"], "Fixture chat");
    assert_eq!(data["memory_count"], 0);
    for (i, id) in ["gaps", "evidence", "matrix"].iter().enumerate() {
        assert_eq!(data["agents"][i]["id"], *id);
        assert!(data["agents"][i].get("system").is_none());
    }
    json(&app, "POST", "/api/rag/memory", json!({"content":"A saved finding","memory_type":"finding"})).await;
    let updated = json(&app, "GET", url, Value::Null).await;
    assert_eq!(updated["memory_count"], 1);
    assert_eq!(updated["findings"][0]["content"], "A saved finding");
}

#[tokio::test]
async fn workspace_writing_keeps_projects_and_publication_records_distinct() {
    use labui_lab::tracker;
    let (_dir, cfg) = fixture(true);
    let writing = labui_writing::Paths::from_config(&cfg);
    let project = labui_writing::create_project(&writing, "Draft", "draft", "", "").unwrap();
    labui_writing::create_file(&writing, project["id"].as_str().unwrap(), "Methods", "methods",
        "Text", "manuscript", &json!({})).unwrap();
    let paths = labui_lab::Paths::from_config(&cfg);
    let journal = tracker::add_journal(&paths, &json!({"name":"Fixture journal"})).unwrap();
    for state in ["under_review","withdrawn","rejected_desk","rejected_post_review","published"] {
        let ms = tracker::create_manuscript(&paths, &json!({"title":state,"abstract":"Abstract","principal_claim":"Claim"})).unwrap();
        let c = labui_lab::open(&paths).unwrap();
        c.execute("INSERT INTO submission(id,manuscript_id,journal_id,current_state,created_at,updated_at)
                   VALUES(?,?,?,?,'2026-01-01','2026-01-01')",
            [state, ms["id"].as_str().unwrap(), journal["id"].as_str().unwrap(), state]).unwrap();
    }
    let data = json(&router(cfg), "GET", "/api/workspaces/writing", Value::Null).await;
    assert_eq!(data["project_count"], 1);
    assert_eq!(data["projects"][0]["section_count"], 1);
    assert_eq!(data["manuscript_count"], 5);
    assert_eq!(data["manuscripts"].as_array().unwrap().len(), 3);
    assert_eq!(data["published_count"], 1);
    assert_eq!(data["active_count"], 1);
    assert_eq!(data["submissions"].as_array().unwrap().len(), 1);
    assert_eq!(data["submissions"][0]["state_label"], "Peer review");
}

#[tokio::test]
async fn manuscript_counts_agree_across_readonly_views_with_repeat_attempts() {
    use labui_lab::tracker;
    let (_dir, mut cfg) = fixture(true);
    let paths = labui_lab::Paths::from_config(&cfg);
    let journal = tracker::add_journal(&paths, &json!({"name":"Test"})).unwrap();
    let histories: &[&[&str]] = &[
        &[], &["rejected_desk"], &["withdrawn"], &["accepted"], &["proofs"],
        &["rejected_post_review", "submitted"], &[], &["rejected_desk", "published"],
        &["published", "published"],
    ];
    let c = labui_lab::open(&paths).unwrap();
    for (i, states) in histories.iter().enumerate() {
        let mid = format!("m{i}");
        tracker::create_manuscript(&paths, &json!({"ms_id":mid,"title":"Study"})).unwrap();
        for (j, state) in states.iter().enumerate() {
            c.execute("INSERT INTO submission(id,manuscript_id,journal_id,current_state,created_at,updated_at)
                       VALUES(?,?,?,?,'1','1')",
                rusqlite::params![format!("s{i}-{j}"), mid, journal["id"].as_str().unwrap(), state]).unwrap();
        }
    }
    drop(c);
    cfg.allow_writes = false;
    let app = router(cfg);
    for (url, active) in [("/api/workspaces/writing", "active_count"), ("/api/dashboard", "active_sub_count")] {
        let data = json(&app, "GET", url, Value::Null).await;
        assert_eq!(data["manuscript_count"], 9);
        assert_eq!(data["in_progress_count"], 7);
        assert_eq!(data["published_count"], 2);
        assert_eq!(data[active], 3);
    }
    let rows = json(&app, "GET", "/api/manuscripts", Value::Null).await;
    let published: Vec<_> = rows.as_array().unwrap().iter().filter(|m| m["is_published"] == 1).collect();
    assert_eq!(published.len(), 2);
    assert!(published.iter().all(|m| m["id"] == "m7" || m["id"] == "m8"));
}

#[tokio::test]
async fn global_search_auth_validation_and_storage_failures() {
    let (_dir, cfg) = fixture(false);
    let app = router(cfg.clone());
    let path = "/api/workspaces/search?q=sample";
    let unauth = Request::get(path).body(Body::empty()).unwrap();
    assert_eq!(app.clone().oneshot(unauth).await.unwrap().status(), StatusCode::UNAUTHORIZED);
    for query in ["", "q=x", "q=+x+", "q=++", "q=ok&limit=0", "q=ok&limit=31", "q=ok&limit=x",
                  &format!("q={}", "a".repeat(121))] {
        let url = format!("/api/workspaces/search?{query}");
        assert_eq!(request(&app, "GET", &url, Value::Null).await.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
    assert_eq!(json(&app, "GET", path, Value::Null).await, json!({"items":[]}));
    assert!(!cfg.data_dir.exists());
    std::fs::create_dir_all(cfg.rag_data_dir()).unwrap();
    std::fs::write(cfg.rag_db_path(), b"damaged").unwrap();
    let response = request(&app, "GET", path, Value::Null).await;
    assert_eq!(json_body(response, StatusCode::SERVICE_UNAVAILABLE).await,
        json!({"detail":"Search is temporarily unavailable"}));
    assert_eq!(std::fs::read(cfg.rag_db_path()).unwrap(), b"damaged");
}

#[tokio::test]
async fn global_search_returns_ranked_links_across_all_six_record_types() {
    let (_dir, mut cfg) = fixture(true);
    seed(&cfg);
    let paths = labui_lab::Paths::from_config(&cfg);
    let equipment = labui_lab::equipment::save_equipment(&paths, &json!({
        "name":"Meter","model":"LX10","serial_number":"serial-999","vendor_name":"Sample supplier",
        "asset_tag":"lab123","location":"Annex"
    }), None).unwrap();
    let ms = labui_lab::tracker::create_manuscript(&paths, &json!({
        "title":"Sample manuscript","abstract":"Abstract","principal_claim":"Claim"
    })).unwrap();
    let c = labui_lab::open(&paths).unwrap();
    c.execute_batch("INSERT INTO task(id,title) VALUES('t&1','Sample task');
        INSERT INTO experiment(id,name) VALUES('exp_1','Sample experiment')").unwrap();
    let writing = labui_writing::Paths::from_config(&cfg);
    let project = labui_writing::create_project(&writing, "Sample project", "sample", "", "").unwrap();
    labui_writing::sync_catalog(&writing).unwrap();
    let db = labui_core::db::open_rw(&cfg.rag_db_path()).unwrap();
    db.execute("UPDATE citation_catalog SET citation_key='sample2024' WHERE paper_id='paper_a'", []).unwrap();
    cfg.allow_writes = false;
    let app = router(cfg);
    let url = "/api/workspaces/search?q=Sample&workspace=writing";
    let data = json(&app, "GET", url, Value::Null).await;
    let items = data["items"].as_array().unwrap();
    assert_eq!(items.len(), 6);
    assert_eq!(items[0]["href"], "/research/paper/paper_a/view");
    assert_eq!(items[0]["sub"], "sample2024 · A. Scientist · 2024");
    assert_eq!(items[1]["href"], format!("/manuscripts/{}/edit", ms["id"].as_str().unwrap()));
    assert_eq!(items[2]["href"], format!("/write/{}", project["id"].as_str().unwrap()));
    assert_eq!(items[3]["href"], "/plan?open=experiment:exp_1");
    assert_eq!(items[4]["href"], "/plan?open=task:t%261");
    assert_eq!(items[5]["href"], format!("/equipment/{}", equipment["id"].as_str().unwrap()));
    assert_eq!(items[5]["sub"], "LX10 · lab123 · Annex");
    let limited = json(&app, "GET", "/api/workspaces/search?q=sample&limit=2&workspace=lab", Value::Null).await;
    assert_eq!(limited["items"].as_array().unwrap().len(), 2);
    assert_eq!(limited["items"][1]["tag"], "Experiment");
    for q in ["lx10","serial-999","LAB123"] {
        let result = json(&app, "GET", &format!("/api/workspaces/search?q={q}"), Value::Null).await;
        assert_eq!(result["items"][0]["tag"], "Equipment");
    }
}

#[tokio::test]
async fn global_search_matches_literal_unicode_and_papers_without_a_catalog() {
    let (_dir, cfg) = fixture(false);
    seed(&cfg);
    let c = labui_core::db::open_rw(&cfg.rag_db_path()).unwrap();
    c.execute("UPDATE papers SET title=? WHERE paper_id='paper_b'", [r"100%_v\2"]).unwrap();
    let app = router(cfg);
    for (q, id) in [("STRASSE", "paper_a"), ("scientist","paper_a"), ("%25_", "paper_b"), ("%5C2", "paper_b")] {
        let data = json(&app, "GET", &format!("/api/workspaces/search?q={q}"), Value::Null).await;
        assert_eq!(data["items"].as_array().unwrap().len(), 1);
        assert_eq!(data["items"][0]["href"], format!("/research/paper/{id}/view"));
    }
    assert_eq!(json(&app, "GET", "/api/workspaces/search?q=__", Value::Null).await["items"], json!([]));
    assert_eq!(c.query_row("SELECT count(*) FROM sqlite_master WHERE name='citation_catalog'", [],
        |r| r.get::<_, i64>(0)).unwrap(), 0);
}

#[tokio::test]
async fn planner_recovery_survives_restart_and_rejects_stale_updates() {
    let (_dir, cfg) = fixture(true);
    let app = router(cfg.clone());
    let path = "/api/plan/draft/experiment?id=exp_001";
    let initial = json(&app,"GET",path,Value::Null).await;
    assert!(initial["draft"].is_null());
    let body = json!({"revision":initial["revision"], "draft":{"base":"v1","fields":{"notes_md":"α observations"}}});
    let saved = json(&app,"PUT",path,body.clone()).await;
    drop(app);
    let app = router(cfg.clone());
    assert_eq!(json(&app,"GET",path,Value::Null).await["draft"],body["draft"]);
    assert_eq!(request(&app,"PUT",path,body).await.status(),StatusCode::CONFLICT);
    assert!(json(&app,"GET","/api/plan/draft/experiment",Value::Null).await["draft"].is_null());
    assert!(json(&app,"GET","/api/plan/draft/task?id=exp_001",Value::Null).await["draft"].is_null());
    json(&app,"PUT",path,json!({"revision":saved["revision"],"draft":null})).await;
    assert!(json(&app,"GET",path,Value::Null).await["draft"].is_null());
    drop(app);
    let mut ro = cfg;
    ro.allow_writes = false;
    assert_eq!(request(&router(ro),"PUT",path,json!({"revision":"x","draft":null})).await.status(),StatusCode::CONFLICT);
}

#[tokio::test]
async fn planner_stale_forms_cannot_replace_tasks_or_mirrored_notes() {
    let (_dir,cfg) = fixture(true);
    let app = router(cfg);
    for (kind, mut body) in [
        ("experiments",json!({"name":"Run","notes_md":"First"})),
        ("tasks",json!({"title":"Prep","description_md":"First"})),
    ] {
        let path = format!("/api/{kind}");
        let created = json_body(request(&app,"POST",&path,body.clone()).await,StatusCode::CREATED).await;
        let item = format!("{path}/{}",created["id"].as_str().unwrap());
        let original = json(&app,"GET",&item,Value::Null).await;
        assert_eq!(request(&app,"PUT",&item,body.clone()).await.status(),StatusCode::PRECONDITION_REQUIRED);
        body["base_revision"] = original["revision"].clone();
        let field = if kind=="experiments" {
            json(&app,"PUT","/api/rag/notes/experiment-exp_001",json!({"title":"Run","content":"Newer"})).await;
            "notes_md"
        } else {
            let mut current = body.clone();
            current["description_md"] = json!("Newer");
            json(&app,"PUT",&item,current).await;
            "description_md"
        };
        assert_eq!(request(&app,"PUT",&item,body).await.status(),StatusCode::CONFLICT);
        assert_eq!(json(&app,"GET",&item,Value::Null).await[field],"Newer");
    }
}

#[tokio::test]
async fn project_assistant_respects_links_preview_versions_and_reopened_sessions() {
    use labui_lab::{tracker,planner};
    use crate::project_context as pc;
    let (_dir,cfg) = fixture(true);
    seed(&cfg);
    let writing = labui_writing::Paths::from_config(&cfg);
    let paths = labui_lab::Paths::from_config(&cfg);
    let linked = tracker::create_manuscript(&paths,&json!({"title":"Alpha","abstract":"Scope A","principal_claim":"Claim A"})).unwrap();
    let other = tracker::create_manuscript(&paths,&json!({"title":"Beta","abstract":"Scope B","principal_claim":"Claim B"})).unwrap();
    let ms = linked["id"].as_str().unwrap();
    let other_key = format!("manuscript:{}",other["id"].as_str().unwrap());
    let p = labui_writing::create_project(&writing,"Alpha draft","alpha","Test claim","").unwrap();
    let id = p["id"].as_str().unwrap();
    labui_writing::create_file(&writing,id,"Discussion","discussion","Draft text @paper_a","manuscript",&json!({})).unwrap();
    labui_writing::create_file(&writing,id,"Methods","methods","Procedure text","manuscript",&json!({})).unwrap();
    labui_core::db::open_rw(&cfg.manuscripts_db_path()).unwrap()
        .execute("UPDATE writing_projects SET jfr_manuscript_id=? WHERE id=?",[ms,id]).unwrap();
    for (mid,result) in [(ms,"Measured A"),(other["id"].as_str().unwrap(),"Private B")] {
        let experiment = serde_json::from_value(json!({"name":"Test","manuscript_id":mid,"results_md":result})).unwrap();
        planner::save_experiment(&paths,&cfg.notes_dir(),None,&experiment).unwrap();
        let task = serde_json::from_value(json!({"title":format!("Task {result}"),"manuscript_id":mid})).unwrap();
        planner::save_task(&paths,None,&task).unwrap();
    }
    let (app,state) = router_with_state(cfg.clone());
    let key = format!("writing:{id}");
    let path = format!("/api/rag/project-context/preview?key={key}");
    let list = json(&app,"GET","/api/rag/project-context",Value::Null).await;
    assert_eq!(list.as_array().unwrap().len(),3);
    let first = json(&app,"GET",&path,Value::Null).await;
    assert_eq!(first["papers"][0]["id"],"paper_a");
    let selected = json(&app,"GET",&format!("{path}&section=methods"),Value::Null).await;
    assert_eq!(selected["groups"]["draft"],"Methods\nProcedure text");
    let request_section = serde_json::from_value(json!({"key":key,"parts":["draft"],"revision":selected["revision"],"section":"methods"})).unwrap();
    let focused = pc::reviewed(&cfg,Some(&request_section),None).unwrap().unwrap();
    assert!(!focused.text.contains("Draft text") && focused.ids.is_empty());
    assert!(!first.to_string().contains("Private B"));
    assert!(first["groups"]["tasks"].as_str().unwrap().contains("Task Measured A"));
    assert!(!cfg.rag_data_dir().join("project-assistant.db").exists());
    let edit = json!({"key":key,"version":0,"profile":{"objectives":"Objective A","papers":["paper_b"]}});
    json(&app,"PUT","/api/rag/project-context",edit.clone()).await;
    assert_eq!(request(&app,"PUT","/api/rag/project-context",edit.clone()).await.status(),StatusCode::CONFLICT);
    let selection = |revision:&Value| json!({"key":key,"parts":["draft","experiments","papers"],"revision":revision});
    let stale = json!({"query":"Compare","project":selection(&first["revision"])});
    assert_eq!(request(&app,"POST","/api/rag/query",stale).await.status(),StatusCode::CONFLICT);
    let latest = json(&app,"GET",&path,Value::Null).await;
    let choice = serde_json::from_value(selection(&latest["revision"])).unwrap();
    let context = pc::reviewed(&cfg,Some(&choice),None).unwrap().unwrap();
    assert_eq!(context.ids,vec!["paper_b","paper_a"]);
    let mut messages = labui_chat::prompt::build_messages("Compare",&[],"chat",&[],None,&[]);
    pc::apply(&mut messages, &context, "chat", "Compare", false);
    assert!(messages[0]["content"].as_str().unwrap().contains("Use saved observations"));
    assert!(!messages[0]["content"].as_str().unwrap().contains("strictly from the provided paper excerpts"));
    assert!(messages[1]["content"].as_str().unwrap().starts_with("# Input\nCompare\n\n# Research project"));
    assert!(messages[1]["content"].as_str().unwrap().contains("Results: Measured A"));
    assert!(!messages[1]["content"].as_str().unwrap().contains("conditions_json"));
    let excerpts = [json!({"paper_id":"paper_a","title":"Alpha","text":"Paper evidence"})];
    let mut with_papers = labui_chat::prompt::build_messages("Compare",&excerpts,"chat",&[],None,&[]);
    pc::apply(&mut with_papers, &context, "chat", "Compare", true);
    assert!(with_papers[1]["content"].as_str().unwrap().contains("[1] Alpha"));
    assert!(with_papers[1]["content"].as_str().unwrap().contains("Paper evidence"));
    let text = messages[1]["content"].as_str().unwrap();
    assert!(text.contains("Measured A") && text.contains("Draft text"));
    assert!(!text.contains("Objective A") && !text.contains("Task Measured") && !text.contains("Private B"));
    let sid = state.sessions.create_session("Question","chat").unwrap();
    pc::bind(&cfg,&sid,&key).unwrap();
    state.sessions.add_turn(&sid,"user","Question",None,&[],&[]).unwrap();
    state.sessions.add_turn(&sid,"assistant","Earlier answer A",None,&[],&[]).unwrap();
    drop(app);
    drop(state);
    let app = router(cfg.clone());
    let session = json(&app,"GET",&format!("/api/rag/sessions/{sid}"),Value::Null).await;
    assert_eq!(session["project_key"],key);
    assert!(pc::reviewed(&cfg,None,Some(&sid)).is_err());
    let reopened = json(&app,"GET",&path,Value::Null).await;
    assert_eq!(reopened["version"],1);
    assert!(reopened["groups"]["discussion"].as_str().unwrap().contains("Earlier answer A"));
    let b = json(&app,"GET",&format!("/api/rag/project-context/preview?key={other_key}"),Value::Null).await;
    assert_eq!(b["groups"]["discussion"],"");
    let other = serde_json::from_value(json!({"key":other_key,"parts":["manuscript"],"revision":b["revision"]})).unwrap();
    assert!(pc::reviewed(&cfg,Some(&other),Some(&sid)).is_err());
    assert!(pc::reviewed(&cfg,Some(&other),None).unwrap().unwrap().ids.is_empty());
    let mixed = json!({"query":"Compare","project":selection(&reopened["revision"]),"selected_paper_ids":["paper_a"]});
    assert_eq!(request(&app,"POST","/api/rag/query",mixed).await.status(),StatusCode::UNPROCESSABLE_ENTITY);
    let ro = router(Config {allow_writes:false,..cfg});
    assert_eq!(request(&ro,"PUT","/api/rag/project-context",edit).await.status(),StatusCode::CONFLICT);
}

#[tokio::test]
async fn project_assistant_reviews_a_standalone_experiment_without_a_paper_index() {
    use crate::project_context as pc;
    use labui_lab::{planner, tracker, Paths};

    let (_dir, cfg) = fixture(true);
    let paths = Paths::from_config(&cfg);
    let app = router(cfg.clone());
    let endpoint = "/api/rag/project-context";
    assert_eq!(json(&app, "GET", endpoint, Value::Null).await, json!([]));
    let manuscript = tracker::create_manuscript(&paths, &json!({
        "title": "Nanobubble stability in saline water", "ms_id": "salinity-demo"
    })).unwrap();
    let key = "manuscript:salinity-demo";
    let results = "After 24 hours, 82% remained in fresh water and 61% in saline water. One observation per condition.";
    let experiment = serde_json::from_value(json!({
        "name": "24-hour stability test (fictional)", "status": "done",
        "manuscript_id": manuscript["id"], "results_md": results
    })).unwrap();
    planner::save_experiment(&paths, &cfg.notes_dir(), None, &experiment).unwrap();
    let edit = json!({"key":key, "version":0, "profile":{"hypothesis":"More bubbles persist at lower salinity."}});
    assert_eq!(json(&app, "PUT", endpoint, edit).await["version"], 1);
    let preview = json(&app, "GET", &format!("{endpoint}/preview?key={key}"), Value::Null).await;
    assert_eq!(preview["groups"]["brief"], "Hypothesis: More bubbles persist at lower salinity.");
    assert_eq!(preview["groups"]["experiments"],
        format!("Name: 24-hour stability test (fictional)\nStatus: done\nResults: {results}"));
    assert_eq!(preview["papers"], json!([]));
    let choice = serde_json::from_value(json!({
        "key":key, "revision":preview["revision"], "parts":["brief", "manuscript", "experiments"]
    })).unwrap();
    let context = pc::reviewed(&cfg, Some(&choice), None).unwrap().unwrap();
    assert!(context.text.contains(results) && context.ids.is_empty());
    assert!(!cfg.rag_db_path().exists());

    // A record edit between review and send must force another review.
    labui_core::db::open_rw(&cfg.jfr_db_path()).unwrap()
        .execute("UPDATE experiment SET results_md='Revised result'", []).unwrap();
    assert!(pc::reviewed(&cfg, Some(&choice), None).is_err());
}

#[tokio::test]
async fn review_preview_suggests_only_clear_unfiled_matches_and_flags_title_damage() {
    let (_dir, cfg) = fixture(true);
    seed(&cfg);
    labui_core::db::open_rw(&cfg.rag_db_path()).unwrap().execute_batch("
        INSERT INTO papers(paper_id,title,doi) VALUES
        ('a','Énergy ⠁ conversion',''),('b','Energy storage',''),('c','Energy conversion',''),
        ('d','Bioenergy',''),('e','Flo⠁w','10.1234/X'),('f','Flow','https://doi.org/10.1234/x'),
        ('g','A�B','');").unwrap();
    let app = router(cfg);
    let folder = json_body(request(&app,"POST","/api/rag/library/folders",json!({"name":"Energy"})).await,StatusCode::CREATED).await;
    json_body(request(&app,"POST","/api/rag/library/folders",json!({"name":"Storage"})).await,StatusCode::CREATED).await;
    json(&app,"PUT","/api/rag/library/membership",json!({"paper_ids":["c"],"folder_id":folder["id"]})).await;
    let before = json(&app,"GET","/api/rag/library",json!(null)).await;
    let result = json(&app,"GET","/api/rag/library/review-preview",json!(null)).await;
    assert_eq!(result["folder_suggestions"], json!([{"paper_id":"a","title":"Énergy ⠁ conversion",
        "folder_id":folder["id"],"folder_name":"Energy","matched_terms":["energy"]}]));
    let repairs = result["title_repairs"].as_array().unwrap();
    assert_eq!(repairs.len(), 3);
    assert_eq!(repairs[0]["suggested"], "Énergy conversion");
    assert_eq!(repairs[1]["suggested"], "Flow");
    assert_eq!(repairs[1]["source_paper_id"], "f");
    assert!(repairs[2]["suggested"].is_null());
    assert_eq!(json(&app,"GET","/api/rag/library",json!(null)).await, before);
}

#[tokio::test]
async fn review_preview_verifies_doi_and_titles_without_modifying_records() {
    let (_dir,cfg)=fixture(true); seed(&cfg);
    let conn=labui_core::db::open_rw(&cfg.rag_db_path()).unwrap();
    conn.execute_batch("INSERT INTO papers(paper_id,title,authors,year,doi,journal,abstract) VALUES
        ('full','Verified Title For Enrichment','A',2022,'https://doi.org/10.1234/ENRICH','J','Full abstract text.'),
        ('missing','Verified Title For Enrichment','',NULL,'','',NULL),
        ('same-doi','A different title with the same DOI','',2022,'10.1234/enrich','',''),
        ('other-doi','Verified Title For Enrichment','',2022,'10.1234/other','','');").unwrap();
    drop(conn);
    let app=router(cfg.clone());
    let before=json(&app,"GET","/api/rag/library",json!(null)).await;
    let result=json(&app,"GET","/api/rag/library/review-preview",json!(null)).await;
    assert_eq!(result["external_lookups"],false);
    assert_eq!(result["records_modified"],false);
    assert!(result["note"].as_str().unwrap().contains("Preview only"));
    let duplicates=result["duplicates"].as_array().unwrap();
    let pair_exists=|left:&str,right:&str|duplicates.iter().any(|item|{
        let ids:Vec<&str>=item["candidates"].as_array().unwrap().iter().map(|c|c["paper_id"].as_str().unwrap()).collect();
        (ids[0]==left&&ids[1]==right)||(ids[0]==right&&ids[1]==left)
    });
    assert!(pair_exists("full","missing"));
    assert!(pair_exists("full","same-doi"));
    assert!(!pair_exists("full","other-doi"));
    let full_pair=duplicates.iter().find(|item|{
        let ids:Vec<&str>=item["candidates"].as_array().unwrap().iter().map(|c|c["paper_id"].as_str().unwrap()).collect();
        ids.contains(&"full")&&ids.contains(&"same-doi")
    }).unwrap();
    assert_eq!(full_pair["match"],"doi");
    assert_eq!(full_pair["doi_verified"],true);
    assert_eq!(full_pair["title_verified"],false);
    assert_eq!(full_pair["score"],1.0);
    let enrichment=result["enrichment"].as_array().unwrap();
    let missing=enrichment.iter().find(|item|item["paper_id"]=="missing").unwrap();
    let suggestions=missing["suggestions"].as_array().unwrap();
    let field=|name:&str|suggestions.iter().find(|s|s["field"]==name).unwrap();
    assert_eq!(field("doi")["suggested"],"10.1234/enrich");
    assert_eq!(field("doi")["source_paper_id"],"full");
    assert_eq!(field("doi")["title_verified"],true);
    assert_eq!(field("doi")["doi_verified"],true);
    assert_eq!(field("year")["suggested"],2022);
    assert_eq!(field("year")["title_verified"],true);
    assert_eq!(field("year")["doi_verified"],false);
    assert_eq!(field("abstract")["suggested"],"Full abstract text.");
    assert_eq!(field("abstract")["title_verified"],true);
    let same_doi=enrichment.iter().find(|item|item["paper_id"]=="same-doi").unwrap();
    let abstract_suggestion=same_doi["suggestions"].as_array().unwrap().iter().find(|s|s["field"]=="abstract").unwrap();
    assert_eq!(abstract_suggestion["doi_verified"],true);
    assert_eq!(abstract_suggestion["title_verified"],false);
    assert_eq!(abstract_suggestion["source_paper_id"],"full");
    assert!(!enrichment.iter().any(|item|item["paper_id"]=="other-doi"));
    let after=json(&app,"GET","/api/rag/library",json!(null)).await;
    assert_eq!(before["total_all"],after["total_all"]);
    let conn=labui_core::db::open_readonly(&cfg.rag_db_path()).unwrap();
    let abstract_missing:Option<String>=conn.query_row("SELECT abstract FROM papers WHERE paper_id='missing'",[],|r|r.get(0)).unwrap();
    assert_eq!(abstract_missing,None);
}

#[tokio::test]
async fn journal_trash_retains_corpus_and_rejects_conflicts() {
    let (_dir, cfg) = fixture(true);
    let app = router(cfg.clone());
    let db = labui_lab::open(&labui_lab::Paths::from_config(&cfg)).unwrap();
    db.execute_batch("INSERT INTO journal(id,name,publisher,publisher_family) VALUES
                     ('j','Original','ACS','acs'), ('other','Other','ACS','acs');
                     INSERT INTO corpus_article(id,journal_id,doi,vector_id,ingested_at)
                     VALUES(7,'j','unique','vector','date');").unwrap();
    let delete = "/api/journals/j";
    let trash = "/api/trash/journals";
    let restore = "/api/trash/journals/j/restore";
    json(&app, "POST", "/api/trash/journals/j", json!({})).await;
    assert_eq!(json(&app, "GET", trash, json!(null)).await,
        json!([{"id":"j","name":"Original","article_count":1}]));
    let added = json_body(request(&app,"POST","/api/journals",json!({"id":"j","name":"New"})).await, StatusCode::CREATED).await;
    assert_eq!(added["id"], "j_2");
    db.execute("INSERT INTO corpus_article(journal_id,doi,ingested_at) VALUES('other','unique','today')", []).unwrap();
    let app = router(cfg);
    assert_eq!(request(&app,"POST",restore,json!({})).await.status(),StatusCode::CONFLICT);
    assert_eq!(json(&app,"GET",trash,json!(null)).await[0]["article_count"],1);
    assert_eq!(db.query_row("SELECT count(*) FROM journal WHERE id='j'", [], |r|r.get::<_,i64>(0)).unwrap(),0);
    db.execute("DELETE FROM corpus_article WHERE journal_id='other'", []).unwrap();
    json(&app, "POST", restore, json!({})).await;
    assert_eq!(json(&app, "GET", trash, json!(null)).await, json!([]));
    assert_eq!(db.query_row("SELECT vector_id FROM corpus_article WHERE id=7 AND journal_id='j'", [], |r|r.get::<_,String>(0)).unwrap(),"vector");
    assert_eq!(request(&app,"POST",restore,json!({})).await.status(),StatusCode::NOT_FOUND);
    db.execute_batch("INSERT INTO manuscript(id,title,abstract,principal_claim,created_at,updated_at) VALUES ('m','title','abstract','claim','date','date');
                      UPDATE journal SET metadata_json='{\"active\":false}' WHERE id='j';").unwrap();
    let start = json!({"manuscript_id":"m","journal_id":"j"});
    assert_eq!(request(&app,"POST","/api/submissions",start.clone()).await.status(),StatusCode::UNPROCESSABLE_ENTITY);
    db.execute("UPDATE journal SET metadata_json='{}' WHERE id='j'", []).unwrap();
    assert!(request(&app,"POST","/api/submissions",start).await.status().is_success());
    assert_eq!(request(&app,"DELETE",delete,json!(null)).await.status(),StatusCode::CONFLICT);
    assert_eq!(json(&app,"GET","/api/journals/j/stats",json!(null)).await["total"],1);
}

#[tokio::test]
async fn journal_edit_preserves_history_and_rejects_stale_and_read_only_writes() {
    let (_dir, mut cfg) = fixture(true);
    let app = router(cfg.clone());
    let db = labui_lab::open(&labui_lab::Paths::from_config(&cfg)).unwrap();
    db.execute_batch(r#"
        INSERT INTO journal(id,name,publisher,publisher_family,metadata_json,submission_url)
            VALUES('j','Old','ACS','acs','{"active":false,"extra":1}','https://old.org');
        INSERT INTO corpus_article(id,journal_id,vector_id,ingested_at) VALUES(7,'j','vec','date');
        INSERT INTO manuscript(id,title,abstract,principal_claim,created_at,updated_at)
            VALUES('m','title','abstract','claim','date','date');
        INSERT INTO submission(id,manuscript_id,journal_id,current_state,created_at,updated_at)
            VALUES('s','m','j','submitted','date','date');
    "#).unwrap();
    let path = "/api/journals/j/edit";
    let original = json(&app, "GET", path, json!(null)).await;
    assert_eq!(original["inactive"], true);
    assert!(original.get("metadata_json").is_none());
    let patch = json!({"base_revision":original["revision"],"name":" Revised ",
        "publisher":"American Chemical Society","issn_electronic":"1234567x",
        "impact_factor":4.5,"access_model":"hybrid","submission_url":""});
    cfg.allow_writes = false;
    let reader = router(cfg);
    assert_eq!(json(&reader, "GET", path, json!(null)).await, original);
    assert_eq!(request(&reader,"PATCH",path,patch.clone()).await.status(), StatusCode::CONFLICT);
    for mut invalid in [
        json!({}), json!({"id":"changed"}), json!({"metadata_json":"{}"}), json!({"access_model":"no"}),
        json!({"issn_print":"bad"}), json!({"publisher_family":" "}), json!({"impact_factor":-1}),
        json!({"impact_factor":true}), json!({"submission_url":"javascript:bad"}),
        json!({"submission_url":"https://me@host.org"}), json!({"abstract_format":"unknown"}),
    ] {
        invalid["base_revision"] = original["revision"].clone();
        assert_eq!(request(&app,"PATCH",path,invalid).await.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
    assert_eq!(request(&app,"PATCH",path,json!({"name":"No revision"})).await.status(), StatusCode::UNPROCESSABLE_ENTITY);
    db.execute("UPDATE journal SET last_corpus_refresh='today'", []).unwrap();
    let saved = json(&app, "PATCH", path, patch.clone()).await;
    assert_ne!(saved["revision"], original["revision"]);
    assert_eq!(saved["name"], "Revised");
    assert_eq!(saved["inactive"], true);
    assert_eq!(saved["publisher_family"], "acs");
    assert_eq!(saved["issn_electronic"], "1234-567X");
    assert_eq!(saved["access_model"], "hybrid");
    assert!(saved["submission_url"].is_null());
    assert_eq!(request(&app,"PATCH",path,patch).await.status(), StatusCode::CONFLICT);
    assert_eq!(json(&app,"GET",path,json!(null)).await, saved);
    assert_eq!(request(&app,"GET","/api/journals/missing/edit",json!(null)).await.status(), StatusCode::NOT_FOUND);
    let linked: i64 = db.query_row(r#"SELECT count(*) FROM journal j
        JOIN submission s ON s.journal_id=j.id JOIN corpus_article a ON a.journal_id=j.id
        WHERE j.id='j' AND s.id='s' AND s.current_state='submitted' AND a.id=7 AND a.vector_id='vec'
        AND j.metadata_json='{"active":false,"extra":1}' AND j.last_corpus_refresh='today'
        AND j.is_hybrid_oa=1 AND j.is_fully_oa=0"#, [], |r| r.get(0)).unwrap();
    assert_eq!(linked, 1);
}

#[tokio::test]
async fn manuscript_details_validate_atomically_survive_restart_and_clear() {
    let (_dir, mut cfg) = fixture(true);
    let app = router(cfg.clone());
    let path = "/api/manuscripts/details";
    let new = json!({"ms_id":"details", "title":"Draft", "abstract":"Text", "principal_claim":"Claim",
        "authors":[" Li, Mei ", "Zoë"], "corresponding_author":" Zoë ", "target_journal":" Planned ",
        "file_links":["https://files.example/draft?a=1&b=2", "http://files.example/fig"]});
    let mut invalid = new.clone();
    invalid["file_links"] = json!(["javascript:bad"]);
    assert_eq!(request(&app,"POST","/api/manuscripts",invalid).await.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(request(&app,"POST","/api/manuscripts",new.clone()).await.status(), StatusCode::CREATED);
    let row = json(&app,"GET",path,json!(null)).await;
    assert_eq!(serde_json::from_str::<Value>(row["authors_json"].as_str().unwrap()).unwrap(), json!(["Li, Mei","Zoë"]));
    assert_eq!(row["corresponding_author"], "Zoë");
    assert_eq!(row["target_journal"], "Planned");
    assert_eq!(serde_json::from_str::<Value>(row["file_links_json"].as_str().unwrap()).unwrap(), new["file_links"]);
    let mut edit = json!({"title":"Revised", "abstract":"Text", "principal_claim":"Claim",
        "techniques":[], "bibtex_key":null, "base_revision":row["revision"]});
    for bad in ["file:///a", "javascript:bad", "https://user@host/", "//host", "https://x:bad",
                "https://bad host/", "https:///example", "https://x\\evil", "https://x:0"] {
        let mut draft = edit.clone();
        draft["file_links"] = json!([bad]);
        assert_eq!(request(&app,"PUT",path,draft).await.status(), StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    }
    for bad in [json!(["Other"]), json!("name"), json!([5]), json!(["Zoë","A\nB"])] {
        let mut draft = edit.clone();
        draft["authors"] = bad;
        assert_eq!(request(&app,"PUT",path,draft).await.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
    assert_eq!(json(&app,"GET",path,json!(null)).await, row);
    let saved = json(&app,"PUT",path,edit.clone()).await;
    for key in ["authors_json","corresponding_author","target_journal","file_links_json"] {
        assert_eq!(saved[key], row[key]);
    }
    edit["base_revision"] = saved["revision"].clone();
    edit["corresponding_author"] = json!("Li, Mei");
    let changed = json(&app,"PUT",path,edit.clone()).await;
    assert_eq!(changed["corresponding_author"], "Li, Mei");
    assert_eq!(request(&app,"PUT",path,edit.clone()).await.status(), StatusCode::CONFLICT);
    cfg.allow_writes = false;
    let reader = router(cfg);
    let registry = json(&reader,"GET","/api/manuscripts",json!(null)).await;
    assert_eq!(registry[0]["corresponding_author"], "Li, Mei");
    edit["base_revision"] = changed["revision"].clone();
    edit["authors"] = json!([]);
    edit["file_links"] = json!([]);
    edit["target_journal"] = json!("");
    edit["corresponding_author"] = json!("");
    assert_eq!(request(&reader,"PUT",path,edit.clone()).await.status(), StatusCode::CONFLICT);
    assert_eq!(json(&reader,"GET",path,json!(null)).await, changed);
    let cleared = json(&app,"PUT",path,edit).await;
    assert_eq!(cleared["authors_json"], "[]");
    assert_eq!(cleared["file_links_json"], "[]");
    assert_eq!(cleared["corresponding_author"], "");
    assert_eq!(cleared["target_journal"], "");
}

#[tokio::test]
async fn manuscript_paper_links_survive_reopening_and_guard_notes_and_deletion() {
    let (_dir, cfg) = fixture(true);
    seed(&cfg);
    let app = router(cfg.clone());
    for id in ["alpha", "beta"] {
        json_body(
            request(
                &app,
                "POST",
                "/api/manuscripts",
                json!({
                    "ms_id":id,"title":id,"abstract":"Draft","principal_claim":"Claim"
                }),
            )
            .await,
            StatusCode::CREATED,
        )
        .await;
    }
    let list = "/api/rag/links/alpha";
    let path = "/api/rag/links";
    let preview = "/api/rag/project-context/preview?key=manuscript:alpha";
    let before = json(&app, "GET", preview, Value::Null).await;
    let manuscript = json(&app, "GET", "/api/manuscripts/alpha", Value::Null).await;
    let mut link =
        json!({"ms_id":"alpha","paper_id":"paper_a","link_type":"supports","note":"Fig. 2"});
    assert_eq!(
        json(&app, "POST", path, link.clone()).await["success"],
        true
    );
    let first = json(&app, "GET", list, Value::Null).await["links"][0].clone();
    assert_eq!(first["title"], "A Straße paper");
    assert_eq!(first["has_pdf"], true);
    assert!(first.get("source_pdf").is_none());
    assert_eq!(
        json(&app, "GET", "/api/rag/links/beta", Value::Null).await["total"],
        0
    );
    let after = json(&app, "GET", preview, Value::Null).await;
    assert_ne!(before["revision"], after["revision"]);
    assert_eq!(after["papers"][0]["id"], "paper_a");
    assert!(after["groups"]["papers"]
        .as_str()
        .unwrap()
        .contains("Fig. 2"));
    link.as_object_mut().unwrap().remove("note");
    json(&app, "POST", path, link.clone()).await;
    assert_eq!(
        json(&app, "GET", list, Value::Null).await["links"],
        json!([first])
    );
    link["note"] = json!("Fig. 3");
    link["base_revision"] = first["revision"].clone();
    json(&app, "POST", path, link.clone()).await;
    assert_eq!(
        request(&app, "POST", path, link.clone()).await.status(),
        StatusCode::CONFLICT
    );
    let remove = format!("{}/{}", path, first["id"]);
    assert_eq!(
        request(&app, "DELETE", &format!("{remove}?ms_id=beta"), Value::Null)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        request(
            &app,
            "DELETE",
            &format!(
                "{remove}?base_revision={}",
                first["revision"].as_str().unwrap()
            ),
            Value::Null
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    for kind in ["cites", "contrasts", "background", "extends", "related"] {
        json(
            &app,
            "POST",
            path,
            json!({"ms_id":"alpha","paper_id":"paper_a","link_type":kind}),
        )
        .await;
    }
    let mut readonly = cfg.clone();
    readonly.allow_writes = false;
    let ro = router(readonly);
    let saved = json(&ro, "GET", list, Value::Null).await;
    assert_eq!(saved["total"], 6);
    let last = &saved["links"][5];
    assert_eq!(last["id"], first["id"]);
    assert_eq!(last["note"], "Fig. 3");
    assert_eq!(
        request(&ro, "POST", path, link.clone()).await.status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        request(&ro, "DELETE", &remove, Value::Null).await.status(),
        StatusCode::CONFLICT
    );
    json(
        &app,
        "DELETE",
        &format!(
            "{remove}?ms_id=alpha&base_revision={}",
            last["revision"].as_str().unwrap()
        ),
        Value::Null,
    )
    .await;
    assert_eq!(
        request(&app, "DELETE", &remove, Value::Null).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        request(&app, "POST", path, link).await.status(),
        StatusCode::CONFLICT
    );
    assert_eq!(json(&app, "GET", list, Value::Null).await["total"], 5);
    assert_eq!(
        json(&app, "GET", "/api/manuscripts/alpha", Value::Null).await,
        manuscript
    );
    assert_eq!(
        json(&app, "GET", "/api/rag/library", Value::Null).await["total_all"],
        2
    );
}

#[tokio::test]
async fn manuscript_paper_links_support_web_forms_and_missing_indexes() {
    let (_dir, cfg) = fixture(true);
    let app = router(cfg.clone());
    let path = "/api/rag/links";
    let list = "/api/rag/links/alpha";
    let body = json!({"ms_id":"alpha","paper_id":"paper_a"});
    assert_eq!(
        request(&app, "GET", list, Value::Null).await.status(),
        StatusCode::NOT_FOUND
    );
    assert!(!cfg.jfr_db_path().exists());
    json_body(
        request(
            &app,
            "POST",
            "/api/manuscripts",
            json!({
                "ms_id":"alpha","title":"A","abstract":"Draft","principal_claim":"Claim"
            }),
        )
        .await,
        StatusCode::CREATED,
    )
    .await;
    let conn = labui_core::db::open_rw(&cfg.jfr_db_path()).unwrap();
    conn.execute_batch("DROP TABLE paper_links").unwrap();
    assert_eq!(json(&app, "GET", list, Value::Null).await["total"], 0);
    assert!(!conn.table_exists(None, "paper_links").unwrap());
    assert_eq!(
        request(&app, "POST", path, body.clone()).await.status(),
        StatusCode::NOT_FOUND
    );
    assert!(!cfg.rag_db_path().exists());
    seed(&cfg);
    for (params, code) in [
        (
            json!({"ms_id":"other","paper_id":"paper_a"}),
            StatusCode::NOT_FOUND,
        ),
        (
            json!({"ms_id":"alpha","paper_id":"other"}),
            StatusCode::NOT_FOUND,
        ),
        (
            json!({"ms_id":"alpha","paper_id":"paper_a","link_type":"oops"}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        assert_eq!(request(&app, "POST", path, params).await.status(), code);
    }
    for (mime,data) in [
        ("application/x-www-form-urlencoded","ms_id=alpha&paper_id=paper_a&note=a%26b"),
        ("multipart/form-data; boundary=abc","--abc\r\nContent-Disposition: form-data; name=\"ms_id\"\r\n\r\nalpha\r\n--abc\r\nContent-Disposition: form-data; name=\"paper_id\"\r\n\r\npaper_b\r\n--abc--\r\n"),
    ] {
        let req=Request::post(path).header(header::AUTHORIZATION,"Bearer fixture-token")
            .header(header::CONTENT_TYPE,mime).body(Body::from(data)).unwrap();
        assert_eq!(app.clone().oneshot(req).await.unwrap().status(),StatusCode::OK);
    }
    assert_eq!(json(&app, "GET", list, Value::Null).await["total"], 2);
    std::fs::rename(
        cfg.rag_db_path(),
        cfg.rag_db_path().with_extension("offline"),
    )
    .unwrap();
    let saved = json(&app, "GET", list, Value::Null).await;
    assert_eq!(saved["links"][1]["note"], "a&b");
    assert_eq!(saved["links"][1]["link_type"], "related");
    assert_eq!(saved["links"][1]["available"], false);
    assert_eq!(saved["links"][1]["title"], "paper_a");
    assert!(!cfg.rag_db_path().exists());
}

#[path = "maintenance_tests.rs"]
mod maintenance_tests;
