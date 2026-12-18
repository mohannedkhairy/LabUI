//! Local, read-only lookup for the command palette. No embedding or catalog sync.
use super::{has, store};
use crate::AppState;
use anyhow::Result;
use axum::{
    extract::{rejection::QueryRejection, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use labui_core::Config;
use rusqlite::{functions::FunctionFlags, Connection};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;
use unicode_casefold::UnicodeCaseFold;

#[derive(Deserialize)]
pub(super) struct Search {
    q: String,
    workspace: Option<String>,
    limit: Option<usize>,
}

#[derive(Serialize)]
struct Hit {
    label: String,
    sub: String,
    tag: &'static str,
    space: &'static str,
    href: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    key: Option<String>,
}

pub(super) async fn read(
    State(state): State<Arc<AppState>>,
    params: Result<Query<Search>, QueryRejection>,
) -> Response {
    let invalid = || (StatusCode::UNPROCESSABLE_ENTITY,
        Json(json!({"detail":"Use 2–120 search characters and a limit of 1–30."}))).into_response();
    let Ok(Query(params)) = params else { return invalid() };
    let limit = params.limit.unwrap_or(12);
    if !(2..=120).contains(&params.q.trim().chars().count()) || !(1..=30).contains(&limit) {
        return invalid();
    }
    let cfg = state.config.clone();
    match tokio::task::spawn_blocking(move || search(&cfg, params, limit)).await {
        Ok(Ok(items)) => Json(json!({ "items": items })).into_response(),
        _ => (StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"detail":"Search is temporarily unavailable"}))).into_response(),
    }
}

fn fold(text: &str) -> String {
    if text.is_ascii() { text.to_ascii_lowercase() } else { text.case_fold().collect() }
}

// instr treats %, _ and backslashes literally. Use the same Unicode folding
// for matching and ranking, including author names and non-English titles.
fn enable_matching(c: &Connection) -> Result<()> {
    c.create_scalar_function("fold", 1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| Ok(fold(ctx.get::<Option<String>>(0)?.as_deref().unwrap_or(""))))?;
    Ok(())
}

fn encode(id: &str) -> String {
    url::form_urlencoded::byte_serialize(id.as_bytes()).collect::<String>().replace('+', "%20")
}

fn search(cfg: &Config, params: Search, limit: usize) -> Result<Vec<Hit>> {
    let needle = fold(params.q.trim());
    let preferred = match params.workspace.as_deref() {
        Some("writing") => "writing",
        Some("research") => "research",
        _ => "lab",
    };
    let mut hits = vec![];
    // Only compile table/column names from these fixed definitions. Rank
    // prefixes before applying each table's cap so older exact hits survive.
    let mut titles = |c: &Connection, table: &str, field: &str, tag, space, prefix: &str, suffix: &str| -> Result<()> {
        if !has(c, table)? { return Ok(()) }
        let mut stmt = c.prepare(&format!(
            "SELECT id,{field} FROM {table} WHERE instr(fold({field}),?1)>0
             ORDER BY instr(fold({field}),?1)=1 DESC,updated_at DESC,id LIMIT ?2"
        ))?;
        let mut rows = stmt.query((&needle, limit))?;
        while let Some(row) = rows.next()? {
            let id = encode(&row.get::<_, String>(0)?);
            hits.push(Hit {
                label: row.get(1)?, tag, space,
                sub: if space == "lab" { "Lab" } else { "Writing & Publishing" }.into(),
                href: format!("{prefix}{id}{suffix}"), key: None,
            });
        }
        Ok(())
    };
    let lab = store(cfg.jfr_db_path())?;
    if let Some(c) = &lab {
        enable_matching(c)?;
        titles(c, "task", "title", "Task", "lab", "/plan?open=task:", "")?;
        titles(c, "experiment", "name", "Experiment", "lab", "/plan?open=experiment:", "")?;
        titles(c, "manuscript", "title", "Manuscript", "writing", "/manuscripts/", "/edit")?;
    }
    if let Some(c) = store(cfg.manuscripts_db_path())? {
        enable_matching(&c)?;
        titles(&c, "writing_projects", "title", "Writing project", "writing", "/write/", "")?;
    }
    if let Some(c) = lab {
        if has(&c, "equipment")? {
            let mut stmt = c.prepare(
                "SELECT id,name,model,asset_tag,location FROM equipment
                 WHERE instr(fold(name),?1) OR instr(fold(model),?1) OR instr(fold(serial_number),?1)
                    OR instr(fold(asset_tag),?1) OR instr(fold(vendor_name),?1)
                 ORDER BY instr(fold(name),?1)=1 DESC,updated_at DESC,id LIMIT ?2")?;
            let mut rows = stmt.query((&needle, limit))?;
            while let Some(r) = rows.next()? {
                hits.push(Hit {
                    label: r.get(1)?, tag: "Equipment", space: "lab", key: None,
                    sub: subtitle([r.get(2)?, r.get(3)?, r.get(4)?]),
                    href: format!("/equipment/{}", encode(&r.get::<_, String>(0)?)),
                });
            }
        }
    }
    if let Some(c) = store(cfg.rag_db_path())? {
        if has(&c, "papers")? {
            enable_matching(&c)?;
            let (key, join) = if has(&c, "citation_catalog")? {
                ("c.citation_key", "LEFT JOIN citation_catalog c ON c.paper_id=p.paper_id")
            } else { ("NULL", "") };
            let mut stmt = c.prepare(&format!(
                "SELECT p.paper_id,coalesce(nullif(p.title,''),p.paper_id),p.authors,cast(p.year AS TEXT),{key}
                 FROM papers p {join}
                 WHERE instr(fold(p.title),?1) OR instr(fold(p.authors),?1) OR instr(fold({key}),?1)
                 ORDER BY instr(fold({key}),?1)=1 DESC,instr(fold(p.title),?1)=1 DESC,
                          p.year DESC,p.title,p.paper_id LIMIT ?2"))?;
            let mut rows = stmt.query((&needle, limit))?;
            while let Some(r) = rows.next()? {
                let key: Option<String> = r.get(4)?;
                hits.push(Hit {
                    label: r.get(1)?, tag: "Paper", space: "research",
                    sub: subtitle([key.clone(), r.get(2)?, r.get(3)?]),
                    href: format!("/research/paper/{}/view", encode(&r.get::<_, String>(0)?)),
                    key: Some(key.unwrap_or_default()),
                });
            }
        }
    }
    hits.sort_by_cached_key(|h| {
        let title = fold(&h.label);
        (!fold(h.key.as_deref().unwrap_or("")).starts_with(&needle),
         !title.starts_with(&needle), h.space != preferred, title)
    });
    hits.truncate(limit);
    Ok(hits)
}

fn subtitle(fields: [Option<String>; 3]) -> String {
    fields.into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
}
