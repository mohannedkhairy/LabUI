//! Spike B (docs/DESKTOP_APP_PLAN.md §10.3b): prove rusqlite + statically
//! linked sqlite-vec can open the LIVE rag.db read-only and reproduce the
//! Python hybrid search's title/BM25/dense arms + RRF fusion exactly.
//!
//! The graph arm (knowledge.candidate_chunks) is M1 work; the Python oracle
//! script (tests-parity/spike_b_python.py) compares the same three arms.
//!
//! Usage:
//!   spike-search --query "nanobubble stability in high salinity brine" \
//!       [--db path] [--env-file path] [--out rust.json]
//!
//! Read-only: never writes to the live DB, never takes the writer lock.

use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::Parser;
use labui_core::Config;
use serde_json::json;

const BM25_TOP_N: usize = 50;
const DENSE_TOP_N: usize = 50;
const RRF_K: f64 = 60.0;
const RERANK_TOP_N: usize = 40;

#[derive(Parser, Debug)]
struct Args {
    #[arg(long)]
    query: String,
    #[arg(long)]
    db: Option<PathBuf>,
    #[arg(long)]
    env_file: Option<PathBuf>,
    #[arg(long)]
    out: Option<PathBuf>,
    /// Full pipeline: graph arm + remote rerank + diversify (M1 parity).
    #[arg(long, default_value_t = false)]
    full: bool,
    #[arg(long, default_value_t = 20)]
    top_k: usize,
}

fn tokens(query: &str) -> Vec<String> {
    // Python: re.findall(r"\w+", query) — Unicode word chars. Approximate with
    // alphanumeric runs (queries here are ASCII scientific English).
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in query.chars() {
        if ch.is_alphanumeric() || ch == '_' {
            cur.push(ch);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn sanitize_fts(query: &str) -> String {
    let t = tokens(query);
    if t.is_empty() {
        "\"\"".into()
    } else {
        t.iter().map(|x| format!("\"{x}\"")).collect::<Vec<_>>().join(" OR ")
    }
}

fn title_search(conn: &rusqlite::Connection, query: &str, top_n: usize) -> Result<Vec<String>> {
    let stopwords: &[&str] = &[
        "a", "an", "the", "and", "or", "of", "on", "in", "for", "to", "with", "from", "by",
        "how", "what", "is", "are", "does", "do", "find", "paper", "papers", "about", "called",
    ];
    let mut terms: Vec<String> = Vec::new();
    for t in tokens(&query.to_lowercase()) {
        if !stopwords.contains(&t.as_str()) && !terms.contains(&t) {
            terms.push(t);
        }
    }
    if terms.is_empty() || terms.len() > 20 {
        return Ok(vec![]);
    }
    let clauses: Vec<String> = terms
        .iter()
        .map(|_| "lower(p.title) LIKE ? ESCAPE '\\'".to_string())
        .collect();
    let mut params: Vec<String> = terms.iter().map(|t| format!("%{}%", t.replace('_', "\\_"))).collect();
    params.push(top_n.to_string());
    let sql = format!(
        "SELECT c.chunk_id FROM chunks c JOIN papers p USING(paper_id) WHERE {} ORDER BY c.position, c.chunk_id LIMIT ?",
        clauses.join(" AND ")
    );
    let mut stmt = conn.prepare(&sql)?;
    let refs: Vec<&dyn rusqlite::types::ToSql> = params.iter().map(|p| p as &dyn rusqlite::types::ToSql).collect();
    let rows = stmt.query_map(refs.as_slice(), |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
}

fn bm25_search(conn: &rusqlite::Connection, query: &str, top_n: usize) -> Result<Vec<String>> {
    let fts = sanitize_fts(query);
    let mut stmt = conn.prepare(
        "SELECT c.chunk_id FROM chunks_fts f JOIN chunks c ON c.chunk_id = f.chunk_id \
         WHERE chunks_fts MATCH ? ORDER BY rank LIMIT ?",
    )?;
    let rows = stmt.query_map(rusqlite::params![fts, top_n as i64], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
}

fn dense_search(conn: &rusqlite::Connection, vec: &[f32], top_n: usize) -> Result<Vec<String>> {
    // Dimension guard mirroring index_identity.ensure_compatible (read-only).
    let schema: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE name='chunks_vec'",
            [],
            |r| r.get(0),
        )
        .ok();
    if let Some(sql) = schema {
        let dim: usize = sql
            .split("FLOAT[")
            .nth(1)
            .and_then(|s| s.split(']').next())
            .and_then(|s| s.parse().ok())
            .context("cannot parse chunks_vec dimension")?;
        anyhow::ensure!(dim == vec.len(), "index dim {dim} != query dim {}", vec.len());
    } else {
        return Ok(vec![]);
    }
    let bytes: Vec<u8> = vec.iter().flat_map(|f| f.to_le_bytes()).collect();
    let mut stmt = conn.prepare(
        "SELECT v.chunk_id FROM chunks_vec v WHERE v.embedding MATCH ? AND v.k = ? ORDER BY v.distance",
    )?;
    let rows = stmt.query_map(rusqlite::params![bytes, top_n as i64], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
}

/// RRF with Python's stable-tie semantics: dict insertion order = first
/// appearance across lists (title, bm25, dense), stable sort by -score.
fn rrf(lists: &[Vec<String>]) -> Vec<String> {
    let mut order: Vec<String> = Vec::new();
    let mut scores: HashMap<String, f64> = HashMap::new();
    for list in lists {
        for (rank, id) in list.iter().enumerate() {
            if !scores.contains_key(id) {
                order.push(id.clone());
            }
            *scores.entry(id.clone()).or_insert(0.0) += 1.0 / (RRF_K + (rank + 1) as f64);
        }
    }
    order.sort_by(|a, b| scores[b].partial_cmp(&scores[a]).unwrap());
    order
}

async fn embed_query(cfg: &Config, query: &str) -> Result<Vec<f32>> {
    let text = format!("Instruct: {}\nQuery: {}", cfg.embed_instruction, query);
    let url = format!("{}/embeddings", cfg.lm_studio_url.trim_end_matches('/'));
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(120))
        .build()?;
    let resp: serde_json::Value = client
        .post(&url)
        .json(&json!({"model": cfg.embed_model, "input": [text], "encoding_format": "float"}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let emb = resp["data"][0]["embedding"]
        .as_array()
        .context("embedding response missing data[0].embedding")?;
    let mut v: Vec<f32> = emb.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect();
    anyhow::ensure!(v.len() == cfg.embed_dim, "expected {} dims, got {}", cfg.embed_dim, v.len());
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    anyhow::ensure!(norm > 0.0 && norm.is_finite(), "invalid embedding norm");
    for x in &mut v {
        *x /= norm;
    }
    Ok(v)
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let env_file = args.env_file.or_else(|| {
        let p = PathBuf::from(std::env::var("HOME").ok()?).join(".config/labui/labui.env");
        p.exists().then_some(p)
    });
    let cfg = Config::load(env_file.as_deref());
    let db_path = args.db.unwrap_or_else(|| cfg.rag_db_path());

    eprintln!("db: {}", db_path.display());
    eprintln!("embed model: {} ({} dims) via {}", cfg.embed_model, cfg.embed_dim, cfg.lm_studio_url);
    let qvec = embed_query(&cfg, &args.query).await.context("query embedding")?;
    eprintln!("query embedded: {} dims, L2 normalized", qvec.len());

    let conn = labui_core::db::open_readonly(&db_path)?;
    let papers: i64 = conn.query_row("SELECT count(*) FROM papers", [], |r| r.get(0))?;
    let chunks: i64 = conn.query_row("SELECT count(*) FROM chunks", [], |r| r.get(0))?;
    eprintln!("papers={papers} chunks={chunks} vec={}", labui_core::db::vec_version(&conn)?);

    if args.full {
        let encoder = labui_retrieval::RemoteEncoder::from_config(&cfg);
        let reranker = if cfg.rerank_provider == "lmstudio" {
            Some(labui_retrieval::RemoteReranker::from_config(&cfg))
        } else {
            None
        };
        if std::env::var("SPIKE_DEBUG_ARMS").is_ok() {
            let qv = encoder.encode_query(&args.query).await?;
            let g = labui_retrieval::graph::candidate_chunks(&cfg, &conn, &args.query, 40, None).unwrap_or_default();
            eprintln!("rust graph arm: {}", serde_json::to_string(&g)?);
            let t = labui_retrieval::search::title_search(&conn, &args.query, 50, None)?;
            let b = labui_retrieval::search::bm25_search(&conn, &args.query, 50, None)?;
            let d = labui_retrieval::search::dense_search(&conn, &qv, 50, None)?;
            let fused: Vec<String> = labui_retrieval::search::rrf(&[t, b, d, g]).into_iter().take(40).collect();
            eprintln!("rust fused: {}", serde_json::to_string(&fused)?);
        }
        let results = labui_retrieval::search(
            &cfg,
            &encoder,
            reranker.as_ref(),
            &args.query,
            &labui_retrieval::SearchParams { top_k: args.top_k, selected_paper_ids: None },
        )
        .await?;
        let ids: Vec<String> = results
            .iter()
            .map(|r| r["chunk_id"].as_str().unwrap_or("").to_string())
            .collect();
        let out = json!({
            "query": args.query, "engine": "rust-full", "papers": papers, "chunks": chunks,
            "results": results, "result_ids": ids,
        });
        let text = serde_json::to_string_pretty(&out)?;
        if let Some(path) = args.out {
            std::fs::write(&path, &text)?;
            eprintln!("wrote {}", path.display());
        }
        println!("{text}");
        return Ok(());
    }

    let title = title_search(&conn, &args.query, BM25_TOP_N)?;
    let bm25 = bm25_search(&conn, &args.query, BM25_TOP_N)?;
    let dense = dense_search(&conn, &qvec, DENSE_TOP_N)?;
    let fused = rrf(&[title.clone(), bm25.clone(), dense.clone()]);
    let fused: Vec<String> = fused.into_iter().take(RERANK_TOP_N).collect();

    // Fetch fused chunk metadata for eyeballing.
    let mut results = Vec::new();
    for id in &fused {
        let row: Option<(String, String, Option<i64>, String)> = conn
            .query_row(
                "SELECT c.paper_id, p.title, p.year, substr(c.text,1,160) FROM chunks c JOIN papers p USING(paper_id) WHERE c.chunk_id=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .ok();
        if let Some((paper_id, title, year, snippet)) = row {
            results.push(json!({"chunk_id": id, "paper_id": paper_id, "title": title, "year": year, "snippet": snippet}));
        }
    }

    let out = json!({
        "query": args.query,
        "engine": "rust-spike",
        "papers": papers,
        "chunks": chunks,
        "arms": {"title": title, "bm25": bm25, "dense": dense},
        "fused": fused,
        "results": results,
    });
    let text = serde_json::to_string_pretty(&out)?;
    if let Some(path) = args.out {
        std::fs::write(&path, &text)?;
        eprintln!("wrote {}", path.display());
    }
    println!("{text}");
    Ok(())
}