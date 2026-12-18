//! /api/rag/links, shared by the manuscript editor and literature workspace.
use crate::{
    lab::{gate, lerr},
    AppState,
};
use axum::{
    extract::{DefaultBodyLimit, FromRequest, Multipart, Path, Query, Request, State},
    http::header,
    response::{IntoResponse, Response},
    routing::{get, post},
    Form, Json, Router,
};
use labui_lab::{paper_links, LResult, LabError};
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/links",
            post(save).layer(DefaultBodyLimit::max(128 * 1024)),
        )
        .route("/links/{id}", get(list).delete(remove))
}

async fn run(f: impl FnOnce() -> LResult<Value> + Send + 'static) -> Response {
    match tokio::task::spawn_blocking(f).await {
        Ok(Ok(data)) => Json(data).into_response(),
        Ok(Err(e)) => lerr(e),
        Err(_) => lerr(LabError::bad(
            "Could not complete the paper link operation.",
        )),
    }
}

async fn list(State(s): State<Arc<AppState>>, Path(ms): Path<String>) -> Response {
    run(move || paper_links::list(&s.config, &ms)).await
}

#[derive(Deserialize)]
struct Link {
    ms_id: String,
    paper_id: String,
    link_type: Option<String>,
    note: Option<String>,
    base_revision: Option<String>,
}

// The WebUI uses both FormData and URLSearchParams. The desktop sends JSON.
async fn payload(req: Request) -> Option<Link> {
    let mime = req
        .headers()
        .get(header::CONTENT_TYPE)?
        .to_str()
        .ok()?
        .split(';')
        .next()?
        .trim();
    match mime {
        "application/json" => Some(Json::<Link>::from_request(req, &()).await.ok()?.0),
        "application/x-www-form-urlencoded" => {
            Some(Form::<Link>::from_request(req, &()).await.ok()?.0)
        }
        "multipart/form-data" => {
            let mut form = Multipart::from_request(req, &()).await.ok()?;
            let mut fields = serde_json::Map::new();
            while let Some(field) = form.next_field().await.ok()? {
                let name = field.name()?.to_owned();
                if field.file_name().is_some() || fields.contains_key(&name) {
                    return None;
                }
                fields.insert(name, Value::String(field.text().await.ok()?));
            }
            serde_json::from_value(Value::Object(fields)).ok()
        }
        _ => None,
    }
}

async fn save(State(s): State<Arc<AppState>>, req: Request) -> Response {
    if let Some(r) = gate(&s) {
        return r;
    }
    let Some(body) = payload(req).await else {
        return lerr(LabError::bad("Expected a manuscript and paper ID."));
    };
    run(move || {
        paper_links::save(
            &s.config,
            &body.ms_id,
            &body.paper_id,
            body.link_type.as_deref().unwrap_or("related"),
            body.note.as_deref(),
            body.base_revision.as_deref(),
        )
    })
    .await
}

#[derive(Deserialize)]
struct Guard {
    ms_id: Option<String>,
    base_revision: Option<String>,
}

async fn remove(
    State(s): State<Arc<AppState>>,
    Path(id): Path<i64>,
    Query(q): Query<Guard>,
) -> Response {
    if let Some(r) = gate(&s) {
        return r;
    }
    run(move || {
        paper_links::remove(
            &s.config,
            id,
            q.ms_id.as_deref(),
            q.base_revision.as_deref(),
        )
    })
    .await
}
