//! Index maintenance shares the import reservation. Never hold a write lock
//! across inference. Keep the old search index readable until commit.
use crate::{reader::resolve_pdf, AppState};
use anyhow::{ensure, Context, Result};
use labui_core::{db, model_settings::ModelSettings};
use labui_ingest::{
    chunk, garbled, index, layout, ocr,
    pipeline::{self, FileState},
};
use rusqlite::{Connection, TransactionBehavior};
use std::sync::Arc;

pub fn start(state: Arc<AppState>, operation: &'static str) -> Result<()> {
    ensure!(state.config.allow_writes, "Library is read-only");
    ensure!(state.config.rag_db_path().is_file(), "No paper index yet");
    ModelSettings::verify_index(&state.config)?;
    {
        let summaries = state.summaries.lock().unwrap();
        ensure!(!summaries.running, "Wait for summaries to finish");
        pipeline::reserve_job(&state.ingest, operation)?;
    }
    tokio::spawn(async move {
        let worker = state.clone();
        let result = tokio::spawn(async move {
            if operation == "ocr" {
                repair(&worker).await
            } else {
                rebuild(&worker).await
            }
        })
        .await
        .context("Maintenance task interrupted")
        .and_then(|r| r);
        let mut s = state.ingest.lock().unwrap();
        s.running = false;
        s.current_file = None;
        if s.stopping {
            s.stage = "stopped".into();
            s.message = if operation == "ocr" {
                format!(
                    "Stopped after {} papers. Completed repairs were kept.",
                    s.completed
                )
            } else {
                "Rebuild stopped. Existing index kept.".into()
            };
            s.stopping = false;
            s.last_returncode = Some(130);
            for f in &mut s.files {
                if f.status == "queued" {
                    f.status = "stopped".into();
                }
            }
            return;
        }
        if let Err(e) = result {
            s.message = e.to_string();
            s.failed = s.failed.max(1);
            for f in &mut s.files {
                if f.status == "queued" || f.status == "parsing" {
                    f.status = "failed".into();
                    f.error = Some(e.to_string());
                }
            }
        }
        s.stage = if s.failed == 0 { "complete" } else { "failed" }.into();
        s.last_returncode = Some(i32::from(s.failed != 0));
    });
    Ok(())
}

fn version(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("PRAGMA main.data_version", [], |r| r.get(0))?)
}

fn check_version(conn: &Connection, original: i64) -> Result<()> {
    ensure!(
        version(conn)? == original,
        "The library changed while preparing the index. Retry after other edits finish."
    );
    Ok(())
}

async fn rebuild(state: &AppState) -> Result<()> {
    let mut conn = db::open_rw(&state.config.rag_db_path())?;
    let original = version(&conn)?;
    let total: usize = conn.query_row("SELECT count(*) FROM chunks", [], |r| r.get(0))?;
    ensure!(total > 0, "No indexed passages to rebuild");
    {
        let mut s = state.ingest.lock().unwrap();
        s.stage = "embedding".into();
        s.total = total;
        s.message = "Preparing replacement search vectors…".into();
    }
    // Connection-local staging also disappears on shutdown or failed inference.
    conn.execute_batch(
        "CREATE TEMP TABLE staged_vectors(id TEXT PRIMARY KEY, vector BLOB NOT NULL)",
    )?;
    let mut cursor = i64::MIN;
    let mut done = 0;
    while done < total {
        if state.ingest.lock().unwrap().stopping {
            return Ok(());
        }
        check_version(&conn, original)?;
        let rows = {
            let mut q=conn.prepare("SELECT c.rowid,c.chunk_id,COALESCE(p.title,''),COALESCE(c.section_name,''),c.text
             FROM chunks c JOIN papers p ON p.paper_id=c.paper_id WHERE c.rowid>? ORDER BY c.rowid LIMIT 16")?;
            let rows = q
                .query_map([cursor], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        format!(
                            "[{} — {}]\n{}",
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, String>(4)?
                        ),
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        cursor = rows
            .last()
            .context("An indexed passage has no paper. The existing index was kept.")?
            .0;
        let texts = rows.iter().map(|r| r.2.clone()).collect::<Vec<_>>();
        let vectors = state.encoder.encode(&texts).await?;
        ensure!(vectors.len() == rows.len(), "Incomplete embedding batch");
        let mut insert = conn.prepare("INSERT INTO temp.staged_vectors VALUES(?,?)")?;
        for ((_, id, _), v) in rows.iter().zip(vectors) {
            let bytes: Vec<_> = v.iter().flat_map(|n| n.to_le_bytes()).collect();
            insert.execute(rusqlite::params![id, bytes])?;
        }
        done += rows.len();
        state.ingest.lock().unwrap().completed = done;
    }
    {
        let mut s = state.ingest.lock().unwrap();
        if s.stopping {
            return Ok(());
        }
        s.stage = "committing".into();
    }
    let cfg = state.config.clone();
    let dims = cfg.embed_dim;
    tokio::task::spawn_blocking(move || -> Result<()> {
        let tx=conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_version(&tx,original)?;
        ensure!(done==total,"Incomplete replacement index");
        index::ensure_identity(&tx,&cfg)?;
        // Both virtual tables participate in the same SQLite transaction.
        tx.execute_batch(&format!("DROP TABLE IF EXISTS chunks_vec;
            CREATE VIRTUAL TABLE chunks_vec USING vec0(chunk_id TEXT PRIMARY KEY,embedding FLOAT[{dims}]);
            INSERT INTO chunks_vec(chunk_id,embedding) SELECT id,vector FROM temp.staged_vectors;
            DROP TABLE IF EXISTS chunks_fts;
            CREATE VIRTUAL TABLE chunks_fts USING fts5(chunk_id UNINDEXED,text,content='chunks',content_rowid='rowid');"))?;
        index::rebuild_fts(&tx)?;
        ensure!(tx.query_row("SELECT count(*) FROM chunks_vec",[],|r|r.get::<_,usize>(0))?==total,"Vector verification failed");
        tx.commit()?;
        Ok(())
    }).await??;
    let mut s = state.ingest.lock().unwrap();
    s.indexed = total;
    s.message = format!("Rebuilt vector and full-text search for {total} passages.");
    Ok(())
}

struct Candidate {
    id: String,
    title: String,
    source: String,
}

fn candidates(conn: &Connection) -> Result<Vec<Candidate>> {
    let mut q = conn.prepare(
        "SELECT p.paper_id,COALESCE(p.title,''),COALESCE(p.source_pdf,''),substr(c.text,1,40000)
        FROM papers p JOIN chunks c ON p.paper_id=c.paper_id WHERE c.chunk_id NOT GLOB 'clip_*'
        AND COALESCE(c.position,0)<1000000 ORDER BY p.paper_id,c.position",
    )?;
    let mut rows = q.query([])?;
    let mut found = vec![];
    let mut last = None;
    let mut sample = String::new();
    fn bad(text: &str) -> bool {
        text.chars().count() >= 80 && garbled::garbage_ratio(text) >= 0.25
    }
    while let Some(r) = rows.next()? {
        let id: String = r.get(0)?;
        if last.as_ref().is_none_or(|p: &Candidate| p.id != id) {
            if let Some(p) = last.take().filter(|_| bad(&sample)) {
                found.push(p);
            }
            sample.clear();
            last = Some(Candidate {
                id,
                title: r.get(1)?,
                source: r.get(2)?,
            });
        }
        if sample.len() < 40000 {
            sample.push_str(&r.get::<_, String>(3)?);
            sample.push(' ');
        }
    }
    if let Some(p) = last.filter(|_| bad(&sample)) {
        found.push(p);
    }
    Ok(found)
}

async fn repair(state: &AppState) -> Result<()> {
    let cfg = &state.config;
    state.ingest.lock().unwrap().message = "Checking indexed text for broken glyphs…".into();
    let path = cfg.rag_db_path();
    let mut conn = db::open_rw(&path)?;
    let original = version(&conn)?;
    let papers =
        tokio::task::spawn_blocking(move || candidates(&db::open_readonly(&path)?)).await??;
    {
        let mut s = state.ingest.lock().unwrap();
        s.total = papers.len();
        s.files = papers
            .iter()
            .map(|p| FileState {
                filename: p.id.clone(),
                status: "queued".into(),
                error: None,
            })
            .collect();
        if s.stopping {
            return Ok(());
        }
        if papers.is_empty() {
            s.message = "No garbled papers found.".into();
            return Ok(());
        }
        s.stage = "models".into();
        s.message = "Preparing local OCR models…".into();
    }
    let dir = ocr::model_dir(cfg);
    ensure!(
        ocr::available(&dir),
        "Install the local OCR models before repairing papers."
    );
    let layout_dir = layout::model_dir(&cfg.data_dir);
    layout::ensure_model(&layout_dir).await?;
    let mut models = tokio::task::spawn_blocking(move || -> Result<_> {
        Ok((
            layout::LayoutModel::load(&layout_dir)?,
            ocr::OcrEngine::load(&dir)?,
        ))
    })
    .await??;
    for (i, p) in papers.iter().enumerate() {
        check_version(&conn, original)?;
        {
            let mut s = state.ingest.lock().unwrap();
            if s.stopping {
                return Ok(());
            }
            s.current_file = Some(p.id.clone());
            s.stage = "parsing".into();
            s.files[i].status = "parsing".into();
            s.message = format!("Reading {} with OCR…", p.id);
        }
        let path = resolve_pdf(cfg, &p.source);
        let (parsed, returned) = tokio::task::spawn_blocking(move || {
            let result = path
                .context("Source PDF unavailable")
                .and_then(|path| pipeline::reocr_pdf(&path, &mut models.0, &models.1));
            (result, models)
        })
        .await?;
        models = returned;
        let outcome = match parsed {
            Ok(parsed) => replace_passages(state, &mut conn, original, p, parsed.sections).await,
            Err(e) => Err(e),
        };
        let mut s = state.ingest.lock().unwrap();
        if let Err(e) = outcome {
            s.failed += 1;
            s.files[i].status = "failed".into();
            s.files[i].error = Some(e.to_string());
        } else {
            s.indexed += 1;
            s.files[i].status = "indexed".into();
        }
        s.completed = i + 1;
        s.message = format!(
            "Repaired {} of {} garbled papers. {} failed.",
            s.indexed, s.total, s.failed
        );
    }
    Ok(())
}

async fn replace_passages(
    state: &AppState,
    conn: &mut Connection,
    original: i64,
    p: &Candidate,
    sections: Vec<chunk::Section>,
) -> Result<()> {
    let text = garbled::sections_text(&sections, None, 40000);
    ensure!(
        text.chars().filter(|ch| ch.is_alphanumeric()).count() >= 80
            && garbled::garbage_ratio(&text) < 0.25,
        "OCR text is still too sparse or garbled. Existing passages kept."
    );
    let chunks = chunk::chunk_paper(&p.id, &p.title, &sections);
    ensure!(!chunks.is_empty(), "No usable passages after OCR");
    state.ingest.lock().unwrap().stage = "embedding".into();
    let inputs = chunks
        .iter()
        .map(|c| c["embedded_text"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    let vectors = state.encoder.encode(&inputs).await?;
    ensure!(vectors.len() == chunks.len(), "Incomplete OCR embeddings");
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    check_version(&tx, original)?;
    let old=tx.prepare("SELECT chunk_id FROM chunks WHERE paper_id=? AND chunk_id NOT GLOB 'clip_*' AND COALESCE(position,0)<1000000")?
        .query_map([&p.id],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    for id in old {
        tx.execute("DELETE FROM chunks_vec WHERE chunk_id=?", [&id])?;
        tx.execute("DELETE FROM chunks WHERE chunk_id=?", [&id])?;
    }
    for (c, v) in chunks.iter().zip(vectors) {
        let id = c["chunk_id"].as_str().unwrap();
        ensure!(
            !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM chunks WHERE chunk_id=?)",
                [id],
                |r| r.get::<_, bool>(0)
            )?,
            "Passage ID collision"
        );
        tx.execute("DELETE FROM chunks_vec WHERE chunk_id=?", [id])?;
        index::insert_chunk(&tx, c)?;
        index::insert_vec(&tx, id, &v)?;
    }
    index::rebuild_fts(&tx)?;
    tx.commit()?;
    Ok(())
}
