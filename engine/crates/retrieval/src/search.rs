//! Hybrid retrieval ported from retrieval/search.py: title + BM25 + dense +
//! graph arms, RRF fusion (k=60), remote rerank, per-paper diversification.
//! Spike B proved the three SQLite arms + RRF exact-parity; the graph arm
//! ports knowledge.candidate_chunks (see graph.rs).

use anyhow::Result;
use labui_core::Config;
use rusqlite::Connection;
use serde_json::{json, Value};

use crate::embed::RemoteEncoder;
use crate::graph;
use crate::rerank::{rerank, RemoteReranker};

pub const BM25_TOP_N: usize = 50;
pub const DENSE_TOP_N: usize = 50;
pub const RRF_K: f64 = 60.0;
pub const RERANK_TOP_N: usize = 40;
pub const FINAL_TOP_K: usize = 8;
pub const MAX_PER_PAPER: usize = 2;
pub const MIN_DIVERSE: usize = 6;

#[derive(Debug, Clone, Default)]
pub struct SearchParams {
    pub top_k: usize,
    pub selected_paper_ids: Option<Vec<String>>,
}

fn tokens(query: &str) -> Vec<String> {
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

pub fn sanitize_fts(query: &str) -> String {
    let t = tokens(query);
    if t.is_empty() {
        "\"\"".into()
    } else {
        t.iter().map(|x| format!("\"{x}\"")).collect::<Vec<_>>().join(" OR ")
    }
}

fn in_clause(ids: &[String]) -> String {
    ids.iter().map(|_| "?").collect::<Vec<_>>().join(",")
}

pub fn title_search(conn: &Connection, query: &str, top_n: usize, selected: Option<&[String]>) -> Result<Vec<String>> {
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
    let mut clauses: Vec<String> = terms.iter().map(|_| "lower(p.title) LIKE ? ESCAPE '\\'".into()).collect();
    let mut params: Vec<String> = terms.iter().map(|t| format!("%{}%", t.replace('_', "\\_"))).collect();
    if let Some(sel) = selected {
        clauses.push(format!("p.paper_id IN ({})", in_clause(sel)));
        params.extend(sel.iter().cloned());
    }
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

pub fn bm25_search(conn: &Connection, query: &str, top_n: usize, selected: Option<&[String]>) -> Result<Vec<String>> {
    let fts = sanitize_fts(query);
    let mut sql = "SELECT c.chunk_id FROM chunks_fts f JOIN chunks c ON c.chunk_id = f.chunk_id WHERE chunks_fts MATCH ?".to_string();
    let mut params: Vec<Box<dyn rusqlite::types::ToSql>> = vec![Box::new(fts)];
    if let Some(sel) = selected {
        sql += &format!(" AND c.paper_id IN ({})", in_clause(sel));
        for id in sel {
            params.push(Box::new(id.clone()));
        }
    }
    sql += " ORDER BY rank LIMIT ?";
    params.push(Box::new(top_n as i64));
    let mut stmt = conn.prepare(&sql)?;
    let refs: Vec<&dyn rusqlite::types::ToSql> = params.iter().map(|p| p.as_ref()).collect();
    let rows = stmt.query_map(refs.as_slice(), |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
}

pub fn dense_search(conn: &Connection, qvec: &[f32], top_n: usize, selected: Option<&[String]>) -> Result<Vec<String>> {
    let schema: Option<String> = conn
        .query_row("SELECT sql FROM sqlite_master WHERE name='chunks_vec'", [], |r| r.get(0))
        .ok();
    let Some(sql) = schema else { return Ok(vec![]) };
    let dim: usize = sql
        .split("FLOAT[")
        .nth(1)
        .and_then(|s| s.split(']').next())
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    anyhow::ensure!(dim == qvec.len(), "Embedding dimensions do not match the paper index. Rebuild vectors before switching models.");
    let bytes: Vec<u8> = qvec.iter().flat_map(|f| f.to_le_bytes()).collect();
    let mut sql = "SELECT v.chunk_id FROM chunks_vec v WHERE v.embedding MATCH ? AND v.k = ?".to_string();
    let mut params: Vec<Box<dyn rusqlite::types::ToSql>> = vec![Box::new(bytes), Box::new(top_n as i64)];
    if let Some(sel) = selected {
        let ph = in_clause(sel);
        let mut stmt = conn.prepare(&format!("SELECT chunk_id FROM chunks WHERE paper_id IN ({ph})"))?;
        let refs: Vec<&dyn rusqlite::types::ToSql> = sel.iter().map(|s| s as &dyn rusqlite::types::ToSql).collect();
        let chunk_ids: Vec<String> = stmt
            .query_map(refs.as_slice(), |r| r.get(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        if chunk_ids.is_empty() {
            return Ok(vec![]);
        }
        sql += &format!(" AND v.chunk_id IN ({})", in_clause(&chunk_ids));
        for id in chunk_ids {
            params.push(Box::new(id));
        }
    }
    sql += " ORDER BY v.distance";
    let mut stmt = conn.prepare(&sql)?;
    let refs: Vec<&dyn rusqlite::types::ToSql> = params.iter().map(|p| p.as_ref()).collect();
    let rows = stmt.query_map(refs.as_slice(), |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
}

/// RRF with Python's stable-tie semantics (first-appearance order across lists).
pub fn rrf(lists: &[Vec<String>]) -> Vec<String> {
    let mut order: Vec<String> = Vec::new();
    let mut scores: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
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

pub fn fetch_chunks(conn: &Connection, ids: &[String]) -> Result<Vec<Value>> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let sql = format!(
        "SELECT c.chunk_id, c.paper_id, c.section_name, c.page_start, c.page_end, c.text, \
         p.title, p.authors, p.year, p.doi, p.journal, p.url, p.abstract \
         FROM chunks c JOIN papers p ON p.paper_id = c.paper_id WHERE c.chunk_id IN ({})",
        in_clause(ids)
    );
    let mut stmt = conn.prepare(&sql)?;
    let refs: Vec<&dyn rusqlite::types::ToSql> = ids.iter().map(|s| s as &dyn rusqlite::types::ToSql).collect();
    let rows = stmt.query_map(refs.as_slice(), |r| {
        Ok(json!({
            "chunk_id": r.get::<_, String>(0)?,
            "paper_id": r.get::<_, String>(1)?,
            "section_name": r.get::<_, Option<String>>(2)?.unwrap_or_default(),
            "page_start": r.get::<_, Option<i64>>(3)?,
            "page_end": r.get::<_, Option<i64>>(4)?,
            "text": r.get::<_, String>(5)?,
            "title": r.get::<_, Option<String>>(6)?.unwrap_or_default(),
            "authors": r.get::<_, Option<String>>(7)?.unwrap_or_default(),
            "year": r.get::<_, Option<i64>>(8)?,
            "doi": r.get::<_, Option<String>>(9)?,
            "journal": r.get::<_, Option<String>>(10)?,
            "url": r.get::<_, Option<String>>(11)?,
            "abstract": r.get::<_, Option<String>>(12)?,
        }))
    })?;
    let by_id: std::collections::HashMap<String, Value> = rows
        .collect::<std::result::Result<Vec<_>, _>>()?
        .into_iter()
        .map(|v| (v["chunk_id"].as_str().unwrap_or("").to_string(), v))
        .collect();
    Ok(ids.iter().filter_map(|id| by_id.get(id).cloned()).collect())
}

fn diversify(chunks: Vec<Value>, max_per_paper: usize, min_total: usize) -> Vec<Value> {
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let (mut primary, mut overflow) = (Vec::new(), Vec::new());
    for c in chunks {
        let pid = c["paper_id"].as_str().unwrap_or("").to_string();
        let n = counts.entry(pid).or_insert(0);
        if *n < max_per_paper {
            primary.push(c);
            *n += 1;
        } else {
            overflow.push(c);
        }
    }
    if primary.len() < min_total {
        let needed = min_total - primary.len();
        primary.extend(overflow.into_iter().take(needed));
    }
    primary
}

/// Full hybrid pipeline (search.py::search). The SQLite connection is opened
/// and dropped inside a sync scope (rusqlite is !Send — never hold it across
/// an await); remote embed/rerank happen outside it.
pub async fn search(
    cfg: &Config,
    encoder: &RemoteEncoder,
    reranker: Option<&RemoteReranker>,
    query: &str,
    params: &SearchParams,
) -> Result<Vec<Value>> {
    let top_k = if params.top_k == 0 { FINAL_TOP_K } else { params.top_k };
    let sel = params.selected_paper_ids.as_deref();
    let qvec = encoder.encode_query(query).await?;

    let mut candidates = {
        let conn = labui_core::db::open_readonly(&cfg.rag_db_path())?;
        conn.execute_batch("BEGIN")?;
        let title = title_search(&conn, query, BM25_TOP_N, sel)?;
        let bm25 = bm25_search(&conn, query, BM25_TOP_N, sel)?;
        let dense = dense_search(&conn, &qvec, DENSE_TOP_N, sel)?;
        let graph_ids = graph::candidate_chunks(cfg, &conn, query, RERANK_TOP_N, sel).unwrap_or_default();
        let fused: Vec<String> = rrf(&[title, bm25, dense, graph_ids]).into_iter().take(RERANK_TOP_N).collect();
        let mut chunks = fetch_chunks(&conn, &fused)?;
        if let Some(selected) = sel {
            // A stale graph may have a reused chunk ID. Enforce scope against
            // the current paper owner before any text is sent to a reranker.
            chunks.retain(|chunk| chunk["paper_id"].as_str().is_some_and(|id| selected.iter().any(|p| p == id)));
        }
        chunks
    };
    if candidates.is_empty() {
        return Ok(vec![]);
    }
    if let Some(rnk) = reranker {
        rerank(rnk, query, &mut candidates, top_k * 2).await?;
    }
    let diversified = diversify(candidates, MAX_PER_PAPER, MIN_DIVERSE);
    Ok(diversified.into_iter().take(top_k).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rrf_tie_order_matches_python_insertion_order() {
        // Same id at same rank in two lists: score tie broken by first appearance.
        let a = vec!["x".into(), "y".into()];
        let b = vec!["y".into(), "x".into()];
        let fused = rrf(&[a, b]);
        assert_eq!(fused, vec!["x".to_string(), "y".to_string()]);
    }

    #[test]
    fn fts_sanitizer_or_joins_quoted_tokens() {
        assert_eq!(sanitize_fts("CO2 nanobubbles!"), "\"CO2\" OR \"nanobubbles\"");
        assert_eq!(sanitize_fts(""), "\"\"");
    }

    #[test]
    fn diversify_caps_and_backfills() {
        let mk = |pid: &str, i: usize| json!({"paper_id": pid, "chunk_id": format!("{pid}-{i}")});
        let chunks = vec![mk("a", 0), mk("a", 1), mk("a", 2), mk("b", 0)];
        let out = diversify(chunks, 2, 6);
        // cap 2 for a, then backfill from overflow to reach min 6 (only 1 available)
        assert_eq!(out.len(), 4);
        assert_eq!(out[2]["paper_id"], "b");
    }
}
