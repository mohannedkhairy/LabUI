//! /api equipment inventory, journals, manuscripts, and submission timelines.
//! Contract source: `submission_strategy/jfr/web/equipment_routes.py` and the
//! journal/manuscript/submission endpoints in `jfr/web/app.py`.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use labui_lab::equipment as inv;
use labui_lab::tracker;
use labui_lab::{LabError, Paths};

use crate::AppState;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/equipment", get(equipment_list).post(equipment_create))
        .route("/equipment/{id}", get(equipment_get).patch(equipment_update))
        .route("/equipment/{id}/records/{kind}", post(record_create))
        .route(
            "/equipment/{id}/records/{kind}/{record_id}",
            patch(record_update),
        )
        .route("/equipment/{id}/files", post(file_upload).layer(DefaultBodyLimit::max(21 * 1024 * 1024)))
        .route(
            "/equipment/{id}/files/{file_id}",
            get(file_get).delete(file_delete),
        )
        .route("/journals", get(journals_list).post(journals_create))
        .route("/trash/journals", get(trashed_journals))
        .route("/trash/journals/{id}", post(journals_delete))
        .route("/trash/journals/{id}/restore", post(restore_journal))
        .route("/journals/lookup", get(journals_lookup))
        .route("/journals/{id}/edit", get(journal_editor).patch(journal_edit))
        .route("/journals/{id}/stats", get(journals_stats))
        .route("/journals/{id}", axum::routing::delete(journals_delete))
        .route("/manuscripts", get(manuscripts_list).post(manuscripts_create))
        .route("/manuscripts/{id}", get(manuscripts_get).put(manuscripts_edit))
        .route("/submissions", get(submissions_list).post(submissions_create))
        .route("/submissions/active", get(submissions_active))
        .route("/submissions/{id}", get(submissions_get))
        .route("/submissions/{id}/actions", get(submissions_actions))
        .route("/submissions/{id}/transition", post(submissions_transition))
        .route("/submissions/{id}/timeline", patch(submissions_timeline))
        .route("/submissions/{id}/identifiers", patch(submissions_identifiers))
        .route("/submissions/{id}/correction", post(submissions_correction))
        .route("/submissions/{id}/publication", post(submissions_publication))
        .route("/submissions/{id}/publication/file",
            get(publication_pdf_get).post(publication_pdf_upload).layer(DefaultBodyLimit::max(51 * 1024 * 1024)))
        .route("/submissions/{id}/comments", post(submissions_comment_add))
        .route(
            "/submissions/{id}/comments/{comment_id}",
            patch(submissions_comment_update),
        )
        .route("/publications", get(publications_list))
}

fn paths(state: &AppState) -> Paths {
    Paths::from_config(&state.config)
}

pub(crate) fn lerr(e: LabError) -> Response {
    let code = if e.not_found {
        StatusCode::NOT_FOUND
    } else if e.conflict {
        StatusCode::CONFLICT
    } else {
        StatusCode::UNPROCESSABLE_ENTITY
    };
    (code, Json(json!({"detail": e.msg}))).into_response()
}

pub(crate) fn gate(state: &AppState) -> Option<Response> {
    if state.config.allow_writes {
        None
    } else {
        Some(
            (
                StatusCode::CONFLICT,
                Json(json!({"detail": "writes disabled: adopt the library in the setup wizard first"})),
            )
                .into_response(),
        )
    }
}

// ── Equipment ───────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct EquipmentQuery {
    #[serde(default)]
    q: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    due: String,
    limit: Option<usize>,
    offset: Option<usize>,
}

async fn equipment_list(
    State(state): State<Arc<AppState>>,
    Query(q): Query<EquipmentQuery>,
) -> Response {
    match inv::list_equipment(
        &paths(&state),
        &q.q,
        &q.status,
        &q.due,
        q.limit.unwrap_or(50).clamp(1, 100),
        q.offset.unwrap_or(0),
    ) {
        Ok(v) => Json(v).into_response(),
        Err(e) => lerr(e),
    }
}

async fn equipment_create(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = gate(&state) {
        return r;
    }
    match inv::save_equipment(&paths(&state), &body, None) {
        Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
        Err(e) => lerr(e),
    }
}

async fn equipment_get(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    match inv::detail(&paths(&state), &id) {
        Ok(v) => Json(v).into_response(),
        Err(e) => lerr(e),
    }
}

async fn equipment_update(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = gate(&state) {
        return r;
    }
    match inv::save_equipment(&paths(&state), &body, Some(&id)) {
        Ok(v) => Json(v).into_response(),
        Err(e) => lerr(e),
    }
}

async fn record_create(
    State(state): State<Arc<AppState>>,
    Path((id, kind)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = gate(&state) {
        return r;
    }
    match inv::save_record(&paths(&state), &id, &kind, &body, None) {
        Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
        Err(e) => lerr(e),
    }
}

async fn record_update(
    State(state): State<Arc<AppState>>,
    Path((id, kind, record_id)): Path<(String, String, String)>,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = gate(&state) {
        return r;
    }
    match inv::save_record(&paths(&state), &id, &kind, &body, Some(&record_id)) {
        Ok(v) => Json(v).into_response(),
        Err(e) => lerr(e),
    }
}

async fn file_upload(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    mut multipart: Multipart,
) -> Response {
    if let Some(r) = gate(&state) {
        return r;
    }
    let mut caption = String::new();
    let mut related = String::new();
    let mut upload: Option<(String, Vec<u8>)> = None;
    while let Ok(Some(field)) = multipart.next_field().await {
        match field.name().unwrap_or("") {
            "caption" => caption = field.text().await.unwrap_or_default(),
            "related" => related = field.text().await.unwrap_or_default(),
            _ => {
                let name = field.file_name().map(str::to_string).unwrap_or_else(|| "attachment".into());
                match field.bytes().await {
                    Ok(bytes) => upload = Some((name, bytes.to_vec())),
                    Err(e) => {
                        return (StatusCode::BAD_REQUEST, Json(json!({"detail": e.to_string()})))
                            .into_response()
                    }
                }
            }
        }
    }
    let Some((name, bytes)) = upload else {
        return (StatusCode::BAD_REQUEST, Json(json!({"detail": "no file uploaded"}))).into_response();
    };
    match inv::create_file(&paths(&state), &id, &bytes, &name, &caption, &related) {
        Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
        Err(e) => lerr(e),
    }
}

async fn file_get(
    State(state): State<Arc<AppState>>,
    Path((id, file_id)): Path<(String, String)>,
) -> Response {
    match inv::attachment(&paths(&state), &id, &file_id) {
        Ok((meta, path)) => match std::fs::read(&path) {
            Ok(bytes) => {
                let mime = meta
                    .get("mime_type")
                    .and_then(Value::as_str)
                    .unwrap_or("application/octet-stream")
                    .to_string();
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, mime)
                    .header("X-Content-Type-Options", "nosniff")
                    .header("Referrer-Policy", "no-referrer")
                    .body(Body::from(bytes))
                    .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
            }
            Err(e) => lerr(LabError::missing(e.to_string())),
        },
        Err(e) => lerr(e),
    }
}

async fn file_delete(
    State(state): State<Arc<AppState>>,
    Path((id, file_id)): Path<(String, String)>,
) -> Response {
    if let Some(r) = gate(&state) {
        return r;
    }
    match inv::delete_file(&paths(&state), &id, &file_id) {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(e) => lerr(e),
    }
}

// ── Journals ────────────────────────────────────────────────────────────────

async fn journals_list(State(state): State<Arc<AppState>>) -> Response {
    match tracker::list_journals(&paths(&state)) {
        Ok(v) => Json(json!(v)).into_response(),
        Err(e) => lerr(e),
    }
}

async fn journals_create(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> Response {
    if let Some(r) = gate(&state) {
        return r;
    }
    match tracker::add_journal(&paths(&state), &body) {
        Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
        Err(e) => lerr(e),
    }
}

async fn journal_editor(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    match labui_lab::journal_edit::get(&paths(&state), &id) {
        Ok(v) => Json(v).into_response(),
        Err(e) => lerr(e),
    }
}

async fn journal_edit(
    State(state): State<Arc<AppState>>, Path(id): Path<String>, Json(body): Json<Value>,
) -> Response {
    if let Some(r) = gate(&state) {
        return r;
    }
    match labui_lab::journal_edit::edit(&paths(&state), &id, &body) {
        Ok(v) => Json(v).into_response(),
        Err(e) => lerr(e),
    }
}

async fn journals_delete(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    if let Some(r) = gate(&state) {
        return r;
    }
    match tracker::delete_journal(&paths(&state), &id) {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(e) => lerr(e),
    }
}

async fn trashed_journals(State(state): State<Arc<AppState>>) -> Response {
    match tracker::trashed_journals(&paths(&state)) {
        Ok(rows) => Json(rows).into_response(),
        Err(e) => lerr(e),
    }
}

async fn restore_journal(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    if let Some(r) = gate(&state) {
        return r;
    }
    match tracker::restore_journal(&paths(&state), &id) {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(e) => lerr(e),
    }
}

async fn journals_stats(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    match tracker::journal_stats(&paths(&state), &id) {
        Ok(v) => Json(v).into_response(),
        Err(e) => lerr(e),
    }
}

#[derive(Deserialize)]
struct LookupQuery {
    #[serde(default)]
    q: String,
}

async fn journals_lookup(Query(q): Query<LookupQuery>) -> Response {
    let q = q.q.trim().to_string();
    if q.is_empty() {
        return Json(json!({"results": []})).into_response();
    }
    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(8))
        .build()
    {
        Ok(c) => c,
        Err(e) => return (StatusCode::BAD_GATEWAY, Json(json!({"detail": e.to_string()}))).into_response(),
    };
    let resp = client
        .get("https://api.crossref.org/journals")
        .query(&[("query", q.as_str()), ("rows", "10")])
        .header(
            "User-Agent",
            "LabUI/1.0 (+journal-lookup; mailto:none@example.com)",
        )
        .send()
        .await;
    let payload: Value = match resp {
        Ok(r) => match r.error_for_status() {
            Ok(r) => match r.json().await {
                Ok(v) => v,
                Err(e) => {
                    return (StatusCode::BAD_GATEWAY, Json(json!({"detail": format!("Online lookup failed: {e}")})))
                        .into_response()
                }
            },
            Err(e) => {
                return (StatusCode::BAD_GATEWAY, Json(json!({"detail": format!("Online lookup failed: {e}")})))
                    .into_response()
            }
        },
        Err(e) => {
            return (StatusCode::BAD_GATEWAY, Json(json!({"detail": format!("Online lookup failed: {e}")})))
                .into_response()
        }
    };
    Json(json!({"results": lookup_results(&payload)})).into_response()
}

fn lookup_results(payload: &Value) -> Vec<Value> {
    let mut results = Vec::new();
    if let Some(items) = payload
        .get("message")
        .and_then(|m| m.get("items"))
        .and_then(Value::as_array)
    {
        for it in items {
            let name = it.get("title").and_then(Value::as_str).unwrap_or("");
            if name.is_empty() {
                continue;
            }
            let mut issn_print: Option<&str> = None;
            let mut issn_electronic: Option<&str> = None;
            if let Some(types) = it.get("issn-type").and_then(Value::as_array) {
                for t in types {
                    let value = t.get("value").and_then(Value::as_str);
                    match t.get("type").and_then(Value::as_str) {
                        Some("print") => issn_print = value,
                        Some("electronic") => issn_electronic = value,
                        _ => {}
                    }
                }
            }
            if issn_print.is_none() && issn_electronic.is_none() {
                issn_print = it
                    .get("ISSN")
                    .and_then(Value::as_array)
                    .and_then(|a| a.first())
                    .and_then(Value::as_str);
            }
            results.push(json!({
                "name": name,
                "publisher": it.get("publisher").and_then(Value::as_str).unwrap_or(""),
                "issn_print": issn_print,
                "issn_electronic": issn_electronic
            }));
        }
    }
    results
}

#[test]
fn electronic_only_lookup_keeps_print_issn_empty() {
    let payload = json!({"message":{"items":[
        {"title":"Digital","issn-type":[{"type":"electronic","value":"1234-567X"}],"ISSN":["1234-567X"]},
        {"title":"Legacy","ISSN":["9876-5432"]}
    ]}});
    let results = lookup_results(&payload);
    assert_eq!(results[0]["issn_electronic"], "1234-567X");
    assert!(results[0]["issn_print"].is_null());
    assert_eq!(results[1]["issn_print"], "9876-5432");
}

// ── Manuscripts ─────────────────────────────────────────────────────────────

async fn manuscripts_list(State(state): State<Arc<AppState>>) -> Response {
    match tracker::list_manuscripts(&paths(&state)) {
        Ok(v) => Json(json!(v)).into_response(),
        Err(e) => lerr(e),
    }
}

async fn manuscripts_create(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = gate(&state) {
        return r;
    }
    match tracker::create_manuscript(&paths(&state), &body) {
        Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
        Err(e) => lerr(e),
    }
}

fn manuscript_response(mut row: Value) -> Response {
    if row.is_null() {
        return lerr(LabError::missing("Manuscript not found"));
    }
    row["revision"] = json!(tracker::manuscript_revision(&row));
    Json(row).into_response()
}

async fn manuscripts_get(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    match tracker::get_manuscript(&paths(&state), &id) {
        Ok(row) => manuscript_response(row),
        Err(e) => lerr(e),
    }
}

async fn manuscripts_edit(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = gate(&state) {
        return r;
    }
    match tracker::edit_manuscript(&paths(&state), &id, &body) {
        Ok(Some(row)) => manuscript_response(row),
        Ok(None) => (StatusCode::CONFLICT, Json(json!({
            "detail": "This manuscript changed elsewhere. Copy your edits before reopening the current record."
        }))).into_response(),
        Err(e) => lerr(e),
    }
}

// ── Submissions ─────────────────────────────────────────────────────────────

async fn submissions_list(State(state): State<Arc<AppState>>) -> Response {
    match tracker::list_submissions(&paths(&state)) {
        Ok(v) => Json(json!(v)).into_response(),
        Err(e) => lerr(e),
    }
}

async fn submissions_active(State(state): State<Arc<AppState>>) -> Response {
    match tracker::list_active_submissions(&paths(&state)) {
        Ok(v) => Json(json!(v)).into_response(),
        Err(e) => lerr(e),
    }
}

async fn submissions_get(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    match tracker::get_submission(&paths(&state), &id) {
        Ok(v) => Json(v).into_response(),
        Err(e) => lerr(e),
    }
}

async fn submissions_actions(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    match tracker::submission_actions(&paths(&state), &id) {
        Ok(v) => Json(v).into_response(),
        Err(e) => lerr(e),
    }
}

async fn submissions_create(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = gate(&state) {
        return r;
    }
    match tracker::create_submission(&paths(&state), &body) {
        Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
        Err(e) => lerr(e),
    }
}

async fn submissions_transition(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = gate(&state) {
        return r;
    }
    match tracker::transition_submission(&paths(&state), &id, &body) {
        Ok(_) => Json(json!({"ok": true})).into_response(),
        Err(e) => lerr(e),
    }
}

async fn submissions_timeline(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = gate(&state) {
        return r;
    }
    match tracker::patch_timeline(&paths(&state), &id, &body) {
        Ok(v) => Json(v).into_response(),
        Err(e) => lerr(e),
    }
}

async fn submissions_identifiers(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = gate(&state) {
        return r;
    }
    match tracker::update_submission_identifiers(&paths(&state), &id, &body) {
        Ok(v) => Json(v).into_response(),
        Err(e) => lerr(e),
    }
}

async fn submissions_correction(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = gate(&state) {
        return r;
    }
    match tracker::correct_last_transition(&paths(&state), &id, &body) {
        Ok(v) => Json(v).into_response(),
        Err(e) => lerr(e),
    }
}

async fn submissions_comment_add(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = gate(&state) {
        return r;
    }
    let reviewer = body.get("reviewer_number").and_then(Value::as_i64).unwrap_or(1);
    let round = body.get("review_round").and_then(Value::as_i64).unwrap_or(1);
    let text = body.get("comment_text").and_then(Value::as_str).unwrap_or("");
    let received = body.get("received_at").and_then(Value::as_str);
    match tracker::add_reviewer_comment(&paths(&state), &id, reviewer, text, round, received) {
        Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
        Err(e) => lerr(e),
    }
}

async fn submissions_comment_update(
    State(state): State<Arc<AppState>>,
    Path((id, comment_id)): Path<(String, i64)>,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = gate(&state) {
        return r;
    }
    match tracker::update_reviewer_comment(&paths(&state), &id, comment_id, &body) {
        Ok(v) => Json(v).into_response(),
        Err(e) => lerr(e),
    }
}

async fn publications_list(State(state): State<Arc<AppState>>) -> Response {
    match tracker::list_publications(&paths(&state)) {
        Ok(v) => Json(json!(v)).into_response(),
        Err(e) => lerr(e),
    }
}

async fn submissions_publication(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = gate(&state) {
        return r;
    }
    match tracker::record_publication(&paths(&state), &id, &body) {
        Ok(v) => Json(v).into_response(),
        Err(e) => lerr(e),
    }
}

async fn publication_pdf_upload(
    State(state): State<Arc<AppState>>, Path(id): Path<String>, mut form: Multipart,
) -> Response {
    if let Some(r) = gate(&state) { return r; }
    let p = paths(&state);
    match tracker::get_submission(&p, &id) {
        Err(e) => return lerr(e),
        Ok(s) if s["workflow"]["can_publish"] != true =>
            return lerr(LabError::bad("Record the journal acceptance before adding the published paper.")),
        _ => {}
    }
    let mut values = json!({});
    let mut pdf = None;
    loop {
        let field = match form.next_field().await {
            Ok(Some(f)) => f, Ok(None) => break,
            Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({"detail":e.to_string()}))).into_response(),
        };
        let key = field.name().unwrap_or("").to_string();
        if key == "pdf" {
            let name = field.file_name().unwrap_or("published-paper.pdf").replace('\\', "/")
                .split('/').next_back().unwrap_or("published-paper.pdf").chars()
                .map(|c| if c.is_alphanumeric() || "_ .()-".contains(c) {c} else {'_'})
                .take(180).collect::<String>();
            let mut bytes = Vec::new();
            let mut field = field;
            loop {
                match field.chunk().await {
                    Ok(Some(chunk)) => {
                        if bytes.len() + chunk.len() > 50 * 1024 * 1024 {
                            return (StatusCode::PAYLOAD_TOO_LARGE, Json(json!({"detail":"The final PDF must be 50 MB or smaller."}))).into_response();
                        }
                        bytes.extend_from_slice(&chunk);
                    }
                    Ok(None) => break,
                    Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({"detail":e.to_string()}))).into_response(),
                }
            }
            pdf = Some((name, bytes));
        } else if ["publication_date", "doi", "url", "notes"].contains(&key.as_str()) {
            match field.text().await {
                Ok(v) => values[&key] = json!(v),
                Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({"detail":e.to_string()}))).into_response(),
            }
        }
    }
    let Some((name, bytes)) = pdf else { return lerr(LabError::bad("Upload a valid PDF for the published paper.")); };
    if !bytes.starts_with(b"%PDF-") { return lerr(LabError::bad("Upload a valid PDF for the published paper.")); }
    if !labui_ingest::pdf::readable_unencrypted_pdf(&bytes) {
        return lerr(LabError::bad("Upload a readable, unencrypted PDF."));
    }
    let relative = format!("publications/{}.pdf", labui_lab::uuid_hex());
    let path = p.attachments.join(&relative);
    if let Err(e) = std::fs::create_dir_all(path.parent().unwrap()).and_then(|_| std::fs::write(&path, bytes)) {
        return lerr(LabError::bad(e.to_string()));
    }
    match tracker::record_publication_pdf(&p, &id, &values, &relative, &name) {
        Ok(v) => Json(v).into_response(),
        Err(e) => { let _ = std::fs::remove_file(path); lerr(e) }
    }
}

async fn publication_pdf_get(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let p = paths(&state);
    let sub = match tracker::get_submission(&p, &id) { Ok(v) => v, Err(e) => return lerr(e) };
    let Some(relative) = sub["publication_pdf"].as_str().filter(|s| !s.is_empty()) else {
        return lerr(LabError::missing("No final PDF is attached to this publication"));
    };
    let valid = p.attachments.canonicalize().ok().and_then(|root|
        p.attachments.join(relative).canonicalize().ok().filter(|path| path.starts_with(root) && path.is_file()));
    let Some(path) = valid else { return lerr(LabError::missing("Published PDF not found")); };
    match std::fs::read(path) {
        Ok(bytes) => Response::builder().header(header::CONTENT_TYPE, "application/pdf")
            .header(header::CONTENT_DISPOSITION, "inline; filename=\"published-paper.pdf\"")
            .header("X-Content-Type-Options", "nosniff").header("Referrer-Policy", "no-referrer")
            .body(Body::from(bytes)).unwrap().into_response(),
        Err(_) => lerr(LabError::missing("Published PDF not found")),
    }
}
