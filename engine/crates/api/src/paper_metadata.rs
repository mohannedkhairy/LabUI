//! Explicit native metadata correction. Title edits refresh passage embeddings
//! before a single transaction changes metadata/vectors. Failed/cancelled network
//! requests leave the index unchanged; stable paper/citation ids are never rekeyed.
use std::sync::Arc;
use axum::{extract::{DefaultBodyLimit,Path,State},http::StatusCode,response::{IntoResponse,Response},routing::get,Json,Router};
use labui_core::{db,model_settings::ModelSettings};
use rusqlite::{params,Connection,OptionalExtension};
use serde::Deserialize;
use serde_json::{json,Value};
use crate::AppState;
const TABLE:&str="CREATE TABLE IF NOT EXISTS paper_metadata_overrides (
 paper_id TEXT PRIMARY KEY,metadata_json TEXT NOT NULL,revision INTEGER NOT NULL DEFAULT 0)";
const FIELDS:[&str;12]=["title","authors","year","doi","journal","volume","issue","pages","publisher","url","abstract","title_original"];
pub fn routes()->Router<Arc<AppState>> {
    Router::new().route("/paper/{id}/metadata",get(read).put(save)).layer(DefaultBodyLimit::max(128*1024))
}
fn error(code:StatusCode,message:impl ToString)->Response {(code,Json(json!({"detail":message.to_string()}))).into_response()}
fn private_json(value:Value)->Response {
    let mut response=Json(value).into_response();
    response.headers_mut().insert(axum::http::header::CACHE_CONTROL,"private, no-store".parse().unwrap());
    response
}
fn rows(conn:&Connection,id:&str)->anyhow::Result<Vec<Value>> {
    let mut stmt=conn.prepare("SELECT chunk_id,section_name,text FROM chunks WHERE paper_id=? ORDER BY chunk_id")?;
    let records=stmt.query_map([id],labui_lab::row_to_json)?.collect::<Result<Vec<_>,_>>()?;
    Ok(records)
}
fn revision(conn:&Connection,id:&str)->anyhow::Result<u64> {
    let exists:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='paper_metadata_overrides')",[],|r|r.get(0))?;
    if !exists {return Ok(0);}
    Ok(conn.query_row("SELECT revision FROM paper_metadata_overrides WHERE paper_id=?",[id],|r|r.get(0)).optional()?.unwrap_or(0))
}
fn detail(cfg:&labui_core::Config,id:&str)->anyhow::Result<Option<Value>> {
    if !cfg.rag_db_path().exists() {return Ok(None);}
    let conn=db::open_readonly(&cfg.rag_db_path())?;
    let mut value=match conn.query_row("SELECT * FROM papers WHERE paper_id=?",[id],labui_lab::row_to_json).optional()? {
        Some(v)=>v,None=>return Ok(None),
    };
    value["metadata_revision"]=json!(revision(&conn,id)?);
    value["chunk_count"]=json!(conn.query_row("SELECT COUNT(*) FROM chunks WHERE paper_id=?",[id],|r|r.get::<_,i64>(0))?);
    Ok(Some(value))
}
async fn read(State(s):State<Arc<AppState>>,Path(id):Path<String>)->Response {
    match detail(&s.config,&id) {
        Ok(Some(v))=>private_json(v),Ok(None)=>error(StatusCode::NOT_FOUND,"Paper not found"),
        Err(e)=>error(StatusCode::INTERNAL_SERVER_ERROR,e),
    }
}
// Use the existing JSON field "abstract", not a Rust keyword, at the boundary.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    base_revision:u64,
    #[serde(default)] refresh_title_embeddings:bool,
    title:String,authors:String,year:Option<i64>,doi:String,journal:String,
    volume:String,issue:String,pages:String,publisher:String,url:String,
    #[serde(rename="abstract")] abstract_text:String,
}
impl Body {
    fn metadata(&self)->anyhow::Result<Value> {
        anyhow::ensure!(!self.title.trim().is_empty(),"Paper title is required");
        for (s,max) in [(&self.title,2000),(&self.authors,16000),(&self.doi,512),(&self.journal,2000),
            (&self.volume,200),(&self.issue,200),(&self.pages,200),(&self.publisher,2000),(&self.url,4096)] {
            anyhow::ensure!(s.len()<=max&&!s.chars().any(char::is_control),"Metadata field is too long or contains control characters");
        }
        anyhow::ensure!(self.abstract_text.len()<=64_000&&!self.abstract_text.contains('\0'),"Abstract is too long or contains a null character");
        anyhow::ensure!(self.year.is_none_or(|y|(1000..=2100).contains(&y)),"Year must be blank or 1000–2100");
        let doi=labui_scout::sources::normalize_doi(self.doi.trim());
        anyhow::ensure!(self.doi.trim().is_empty()||!doi.is_empty(),"Enter a valid DOI, or leave it blank");
        let url=self.url.trim();
        if !url.is_empty() {
            let parsed=reqwest::Url::parse(url)?;
            anyhow::ensure!(matches!(parsed.scheme(),"http"|"https")&&parsed.host_str().is_some()&&parsed.username().is_empty()&&parsed.password().is_none(),"Paper URL must use HTTP(S) without credentials");
        }
        Ok(json!({"title":self.title.trim(),"authors":self.authors.trim(),"year":self.year,"doi":doi,"journal":self.journal.trim(),
            "volume":self.volume.trim(),"issue":self.issue.trim(),"pages":self.pages.trim(),"publisher":self.publisher.trim(),"url":url,"abstract":self.abstract_text.trim()}))
    }
}
async fn save(State(s):State<Arc<AppState>>,Path(id):Path<String>,Json(body):Json<Body>)->Response {
    if !s.config.allow_writes {return error(StatusCode::CONFLICT,"Paper metadata is read-only");}
    if !labui_lab::review::valid_id(&id) {return error(StatusCode::BAD_REQUEST,"Invalid paper id");}
    if s.ingest.lock().unwrap().running {return error(StatusCode::CONFLICT,"Wait for indexing to finish before editing paper metadata");}
    let metadata=match body.metadata() {Ok(v)=>v,Err(e)=>return error(StatusCode::UNPROCESSABLE_ENTITY,e)};
    let loaded=(||->anyhow::Result<Option<(Value,Vec<Value>,u64,bool)>> {
        if !s.config.rag_db_path().exists() {return Ok(None);}
        let conn=db::open_readonly(&s.config.rag_db_path())?;
        let paper=conn.query_row("SELECT * FROM papers WHERE paper_id=?",[&id],labui_lab::row_to_json).optional()?;
        let Some(paper)=paper else {return Ok(None);};
        let vectors:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='chunks_vec')",[],|r|r.get(0))?;
        Ok(Some((paper,rows(&conn,&id)?,revision(&conn,&id)?,vectors)))
    })();
    let (before,chunks,version,has_vectors)=match loaded {
        Ok(Some(v))=>v,Ok(None)=>return error(StatusCode::NOT_FOUND,"Paper not found"),
        Err(e)=>return error(StatusCode::INTERNAL_SERVER_ERROR,e),
    };
    if version!=body.base_revision {return error(StatusCode::CONFLICT,"Paper metadata changed in another window. Keep a copy of your edits before reloading.");}
    let changed_title=before["title"]!=metadata["title"];
    let refresh=changed_title&&has_vectors&&!chunks.is_empty();
    if refresh&&!body.refresh_title_embeddings {return error(StatusCode::CONFLICT,"Confirm the title-dependent passage embedding refresh before saving");}
    if chunks.len()>5000&&refresh {return error(StatusCode::PAYLOAD_TOO_LARGE,"This paper needs a dedicated rebuild; metadata was not changed");}
    if let Err(e)=ModelSettings::verify_index(&s.config) {return error(StatusCode::CONFLICT,e);}
    let mut vectors=Vec::new();
    if refresh {
        let texts=chunks.iter().map(|c|format!("[{} — {}]\n{}",metadata["title"].as_str().unwrap_or(""),
            c["section_name"].as_str().unwrap_or(""),c["text"].as_str().unwrap_or(""))).collect::<Vec<_>>();
        for batch in texts.chunks(8) {
            match s.encoder.encode(batch).await {
                Ok(mut v)=>vectors.append(&mut v),
                Err(_)=>return error(StatusCode::BAD_GATEWAY,"Could not refresh title-dependent embeddings. No metadata or vectors were changed; check the retrieval embedding server and retry."),
            }
        }
    }
    let committed=(||->anyhow::Result<bool> {
        let mut conn=db::open_rw(&s.config.rag_db_path())?;
        let tx=conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let current=tx.query_row("SELECT * FROM papers WHERE paper_id=?",[&id],labui_lab::row_to_json).optional()?;
        if current.as_ref()!=Some(&before)||revision(&tx,&id)?!=body.base_revision||rows(&tx,&id)?!=chunks {return Ok(false);}
        tx.execute_batch(TABLE)?;
        let columns=tx.prepare("PRAGMA table_info(papers)")?.query_map([],|r|r.get::<_,String>(1))?.collect::<Result<Vec<_>,_>>()?;
        for field in FIELDS {
            if !columns.iter().any(|c|c==field) {tx.execute_batch(&format!("ALTER TABLE papers ADD COLUMN {field} {}",if field=="year" {"INTEGER"}else{"TEXT"}))?;}
        }
        let names=&FIELDS[..11];
        let sql=names.iter().map(|f|format!("{f}=?")).collect::<Vec<_>>().join(",");
        let mut values=names.iter().map(|f|match &metadata[*f] {
            Value::Null=>rusqlite::types::Value::Null,
            Value::Number(n)=>rusqlite::types::Value::Integer(n.as_i64().unwrap()),
            Value::String(v)=>rusqlite::types::Value::Text(v.clone()),_=>unreachable!(),
        }).collect::<Vec<_>>();
        values.push(rusqlite::types::Value::Text(id.clone()));
        tx.execute(&format!("UPDATE papers SET {sql} WHERE paper_id=?"),rusqlite::params_from_iter(values))?;
        if changed_title {
            tx.execute("UPDATE papers SET title_original=COALESCE(NULLIF(title_original,''),?) WHERE paper_id=?",params![before["title"].as_str().unwrap_or(""),id])?;
        }
        if refresh {
            anyhow::ensure!(vectors.len()==chunks.len(),"Incomplete embedding response");
            for (chunk,vector) in chunks.iter().zip(&vectors) {
                let cid=chunk["chunk_id"].as_str().unwrap();
                tx.execute("DELETE FROM chunks_vec WHERE chunk_id=?",[cid])?;
                labui_ingest::index::insert_vec(&tx,cid,vector)?;
            }
        }
        // Preserve the existing citation key and aliases; only bibliographic
        // values change. Older/minimal catalog schemas are tolerated.
        let catalog=tx.prepare("PRAGMA table_info(citation_catalog)")?.query_map([],|r|r.get::<_,String>(1))?.collect::<Result<Vec<_>,_>>()?;
        if catalog.iter().any(|c|c=="paper_id") {
            for field in names.iter().filter(|f|catalog.iter().any(|c|c==**f)) {
                let value=match &metadata[*field] {
                    Value::Null=>rusqlite::types::Value::Null,Value::Number(n)=>rusqlite::types::Value::Integer(n.as_i64().unwrap()),
                    Value::String(v)=>rusqlite::types::Value::Text(v.clone()),_=>unreachable!(),
                };
                tx.execute(&format!("UPDATE citation_catalog SET {field}=? WHERE paper_id=?"),params![value,id])?;
            }
        }
        tx.execute("INSERT INTO paper_metadata_overrides(paper_id,metadata_json,revision) VALUES(?,?,1)
            ON CONFLICT(paper_id) DO UPDATE SET metadata_json=excluded.metadata_json,revision=paper_metadata_overrides.revision+1",
            params![id,serde_json::to_string(&metadata)?])?;
        tx.commit()?;Ok(true)
    })();
    match committed {
        Ok(false)=>error(StatusCode::CONFLICT,"The paper or its passages changed while saving. No edits were applied; reload before retrying."),
        Err(e)=>error(StatusCode::INTERNAL_SERVER_ERROR,e),
        Ok(true)=>match detail(&s.config,&id) {
            Ok(Some(paper))=>private_json(json!({"paper":paper,"embeddings_refreshed":vectors.len(),"citation_key_preserved":true,
                "message":"Metadata saved. Stable paper/citation ids were preserved. Rebuild the research map to incorporate changed metadata."})),
            _=>error(StatusCode::INTERNAL_SERVER_ERROR,"Metadata saved, but reloading its details failed. Refresh before retrying."),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::{Body as HttpBody,to_bytes},http::Request,routing::post};
    use labui_core::Config;
    use tower::ServiceExt;
    fn fixture()->(tempfile::TempDir,Config) {
        let root=tempfile::tempdir().unwrap();
        let mut cfg=Config::standalone(root.path().join("library"));cfg.allow_writes=true;cfg.embed_dim=2;
        cfg.lm_studio_url="http://127.0.0.1:9/v1".into();
        std::fs::create_dir_all(cfg.rag_data_dir()).unwrap();
        let conn=db::open_rw(&cfg.rag_db_path()).unwrap();
        labui_ingest::index::init_db(&conn,&cfg).unwrap();
        conn.execute_batch("INSERT INTO papers(paper_id,title,authors,year,doi) VALUES('paper_a','Original title','A. Scientist',2024,'10.1234/old');
            INSERT INTO chunks(chunk_id,paper_id,section_name,position,text) VALUES('c1','paper_a','Results',0,'A measured result.');
            CREATE TABLE citation_catalog(paper_id TEXT,citation_key TEXT,title TEXT,authors TEXT,year INTEGER,doi TEXT,aliases_json TEXT);
            INSERT INTO citation_catalog VALUES('paper_a','scientist2024','Original title','A. Scientist',2024,'10.1234/old','[\"stable_alias\"]');").unwrap();
        labui_ingest::index::insert_vec(&conn,"c1",&[1.0,0.0]).unwrap();
        (root,cfg)
    }
    fn body()->Value {json!({"base_revision":0,"title":"Original title","authors":"Corrected Author","year":2025,"doi":"https://doi.org/10.1234/NEW",
        "journal":"Corrected Journal","volume":"12","issue":"2","pages":"1–9","publisher":"Publisher","url":"https://example.org/paper","abstract":"A corrected abstract."})}
    async fn call(app:Router,body:Value)->(StatusCode,Value) {
        let response=app.oneshot(Request::put("/api/rag/paper/paper_a/metadata").header("content-type","application/json")
            .body(HttpBody::from(body.to_string())).unwrap()).await.unwrap();
        let code=response.status();
        (code,serde_json::from_slice(&to_bytes(response.into_body(),1024*1024).await.unwrap()).unwrap())
    }
    #[tokio::test]
    async fn bibliography_corrections_are_atomic_keep_keys_and_survive_index_upserts() {
        let (_root,cfg)=fixture();
        let app=crate::router(cfg.clone());
        let (code,result)=call(app.clone(),body()).await;
        assert_eq!(code,StatusCode::OK,"{result}");
        assert_eq!(result["embeddings_refreshed"],0);
        let paper=detail(&cfg,"paper_a").unwrap().unwrap();
        assert_eq!(paper["metadata_revision"],1);assert_eq!(paper["doi"],"10.1234/new");
        assert_eq!(call(app,body()).await.0,StatusCode::CONFLICT);
        let conn=db::open_rw(&cfg.rag_db_path()).unwrap();
        let key:String=conn.query_row("SELECT citation_key FROM citation_catalog",[],|r|r.get(0)).unwrap();
        let aliases:String=conn.query_row("SELECT aliases_json FROM citation_catalog",[],|r|r.get(0)).unwrap();
        assert_eq!(key,"scientist2024");assert_eq!(aliases,"[\"stable_alias\"]");
        labui_ingest::index::upsert_paper(&conn,&json!({"paper_id":"paper_a","title":"Parser title","authors":["Parser author"],"year":2000,"source_pdf":"paper.pdf"})).unwrap();
        let reread=detail(&cfg,"paper_a").unwrap().unwrap();
        assert_eq!(reread["title"],"Original title");assert_eq!(reread["authors"],"Corrected Author");assert_eq!(reread["year"],2025);
    }
    #[tokio::test]
    async fn title_refresh_requires_consent_and_failure_preserves_metadata_and_vectors() {
        let (_root,cfg)=fixture();
        let app=crate::router(cfg.clone());
        let conn=db::open_readonly(&cfg.rag_db_path()).unwrap();
        let original:Vec<u8>=conn.query_row("SELECT embedding FROM chunks_vec WHERE chunk_id='c1'",[],|r|r.get(0)).unwrap();
        let mut value=body();value["title"]=json!("Corrected title");
        assert_eq!(call(app.clone(),value.clone()).await.0,StatusCode::CONFLICT);
        value["refresh_title_embeddings"]=json!(true);
        assert_eq!(call(app,value).await.0,StatusCode::BAD_GATEWAY);
        let paper=detail(&cfg,"paper_a").unwrap().unwrap();
        assert_eq!(paper["title"],"Original title");assert_eq!(paper["metadata_revision"],0);
        assert_eq!(conn.query_row("SELECT embedding FROM chunks_vec WHERE chunk_id='c1'",[],|r|r.get::<_,Vec<u8>>(0)).unwrap(),original);
    }
    #[tokio::test]
    async fn successful_title_refresh_commits_new_vectors_and_preserves_original_title() {
        let (_root,mut cfg)=fixture();
        let requests=Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let seen=requests.clone();
        let app=Router::new().route("/v1/embeddings",post(move |Json(value):Json<Value>| {
            let seen=seen.clone();
            async move {seen.lock().unwrap().push(value);Json(json!({"data":[{"index":0,"embedding":[0.0,1.0]}]}))}
        }));
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        cfg.lm_studio_url=format!("http://{}/v1",listener.local_addr().unwrap());
        let task=tokio::spawn(async move {axum::serve(listener,app).await.unwrap();});
        let mut value=body();value["title"]=json!("Corrected title");value["refresh_title_embeddings"]=json!(true);
        let (code,result)=call(crate::router(cfg.clone()),value).await;
        task.abort();
        assert_eq!(code,StatusCode::OK,"{result}");assert_eq!(result["embeddings_refreshed"],1);
        assert_eq!(requests.lock().unwrap()[0]["input"][0],"[Corrected title — Results]\nA measured result.");
        let paper=detail(&cfg,"paper_a").unwrap().unwrap();
        assert_eq!(paper["title"],"Corrected title");assert_eq!(paper["title_original"],"Original title");
        let conn=db::open_readonly(&cfg.rag_db_path()).unwrap();
        let vector:Vec<u8>=conn.query_row("SELECT embedding FROM chunks_vec WHERE chunk_id='c1'",[],|r|r.get(0)).unwrap();
        assert_eq!(vector,[0.0f32,1.0].iter().flat_map(|f|f.to_le_bytes()).collect::<Vec<_>>());
    }
    #[tokio::test]
    async fn readonly_invalid_fields_and_active_indexing_do_not_write() {
        let (_root,mut cfg)=fixture();
        cfg.allow_writes=false;
        assert_eq!(call(crate::router(cfg.clone()),body()).await.0,StatusCode::CONFLICT);
        cfg.allow_writes=true;
        let (app,state)=crate::router_with_state(cfg.clone());
        let mut value=body();value["url"]=json!("javascript:alert(1)");
        assert_eq!(call(app.clone(),value).await.0,StatusCode::UNPROCESSABLE_ENTITY);
        state.ingest.lock().unwrap().running=true;
        assert_eq!(call(app,body()).await.0,StatusCode::CONFLICT);
        assert_eq!(detail(&cfg,"paper_a").unwrap().unwrap()["metadata_revision"],0);
    }
    #[tokio::test]
    async fn concurrent_edit_during_title_embedding_refresh_is_not_overwritten() {
        let (_root,mut cfg)=fixture();
        let started=Arc::new(tokio::sync::Notify::new());
        let release=Arc::new(tokio::sync::Notify::new());
        let (notify,wait)=(started.clone(),release.clone());
        let fake=Router::new().route("/v1/embeddings",post(move || {
            let (notify,wait)=(notify.clone(),wait.clone());
            async move {
                notify.notify_one();wait.notified().await;
                Json(json!({"data":[{"index":0,"embedding":[0.0,1.0]}]}))
            }
        }));
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        cfg.lm_studio_url=format!("http://{}/v1",listener.local_addr().unwrap());
        let server=tokio::spawn(async move {axum::serve(listener,fake).await.unwrap();});
        let mut value=body();value["title"]=json!("Corrected title");value["refresh_title_embeddings"]=json!(true);
        let app=crate::router(cfg.clone());
        let request=tokio::spawn(async move {call(app,value).await});
        tokio::time::timeout(std::time::Duration::from_secs(5),started.notified()).await.unwrap();
        let conn=db::open_rw(&cfg.rag_db_path()).unwrap();
        conn.execute("UPDATE papers SET authors='Concurrent correction' WHERE paper_id='paper_a'",[]).unwrap();
        release.notify_one();
        let (code,_)=request.await.unwrap();server.abort();
        assert_eq!(code,StatusCode::CONFLICT);
        let paper=detail(&cfg,"paper_a").unwrap().unwrap();
        assert_eq!(paper["title"],"Original title");assert_eq!(paper["authors"],"Concurrent correction");
        let vector:Vec<u8>=conn.query_row("SELECT embedding FROM chunks_vec WHERE chunk_id='c1'",[],|r|r.get(0)).unwrap();
        assert_eq!(vector,[1.0f32,0.0].iter().flat_map(|f|f.to_le_bytes()).collect::<Vec<_>>());
    }
}
