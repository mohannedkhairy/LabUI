//! /api/rag writing projects, citations, exports and audits.
//! Contract source: `submission_strategy/jfr/web/writing_routes.py`.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use labui_writing::{audit, skills, style, Paths, WError, WResult};

use crate::AppState;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/projects", get(projects_list).post(projects_create))
        .route(
            "/projects/{project_id}",
            get(projects_get).put(projects_update).delete(projects_delete),
        )
        .route("/projects/{project_id}/files", post(files_create).layer(DefaultBodyLimit::max(13 * 1024 * 1024)))
        .route("/projects/{project_id}/files/order", put(files_order))
        .route(
            "/projects/{project_id}/files/{slug}",
            get(files_get).put(files_update).delete(files_delete).layer(DefaultBodyLimit::max(13 * 1024 * 1024)),
        )
        .route("/projects/{project_id}/assets", get(assets_list).post(assets_upload).layer(DefaultBodyLimit::max(16 * 1024 * 1024)))
        .route(
            "/projects/{project_id}/assets/{asset_id}",
            get(assets_get).delete(assets_delete),
        )
        .route("/projects/{project_id}/citations", get(projects_citations))
        .route("/cite/search", get(cite_search))
        .route("/citations/autocomplete", get(citations_autocomplete))
        .route("/citations/catalog", get(citations_catalog))
        .route("/citations/export", get(citations_export))
        .route("/citations/sync", post(citations_sync))
        .route("/writing/audit", post(writing_audit))
        .route("/projects/{project_id}/files/{slug}/audit", get(file_audit))
        .route("/projects/{project_id}/audit", get(project_audit))
        .route("/projects/{project_id}/export", get(projects_export))
        .route("/projects/{project_id}/push-jfr", post(push_jfr))
        .route("/style", get(style_list).post(style_add).layer(DefaultBodyLimit::max(4 * 1024 * 1024)))
        .route("/style/{sample}", get(style_get).delete(style_delete))
        .route("/style/phrasebank", get(style_bank))
        .route("/style/phrasebank/rebuild", post(style_bank))
        .route("/style/phrasebank/hide", post(style_hide))
        .route("/style/phrasebank/context", get(style_context))
        .route("/skills/phrases", get(section_phrases))
        .route("/skills", get(skills_list))
        .route("/skills/brief", get(skill_brief))
        .route("/skills/{skill}/phrasebank.html", get(skill_phrasebank))
}

fn paths(state: &AppState) -> Paths {
    Paths::from_config(&state.config)
}

fn werr(e: WError) -> Response {
    let code = if e.conflict { StatusCode::CONFLICT } else if e.not_found { StatusCode::NOT_FOUND } else { StatusCode::BAD_REQUEST };
    (code, Json(json!({"detail": e.msg}))).into_response()
}

fn write_gate(state: &AppState) -> Option<Response> {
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

fn ok(v: Value) -> Response {
    Json(v).into_response()
}

// ── Projects ────────────────────────────────────────────────────────────────

async fn projects_list(State(state): State<Arc<AppState>>) -> Response {
    match labui_writing::list_projects(&paths(&state)) {
        Ok(v) => ok(json!(v)),
        Err(e) => werr(e),
    }
}

#[derive(Deserialize)]
struct ProjectCreate {
    #[serde(default)]
    title: String,
    #[serde(default)]
    slug: String,
    #[serde(default)]
    principal_claim: String,
    #[serde(default)]
    techniques: String,
}

async fn projects_create(State(state): State<Arc<AppState>>, Json(body): Json<ProjectCreate>) -> Response {
    if let Some(r) = write_gate(&state) {
        return r;
    }
    match labui_writing::create_project(
        &paths(&state),
        &body.title,
        &body.slug,
        &body.principal_claim,
        &body.techniques,
    ) {
        Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
        Err(e) => werr(e),
    }
}

async fn projects_get(State(state): State<Arc<AppState>>, Path(project_id): Path<String>) -> Response {
    match labui_writing::load_project(&paths(&state), &project_id) {
        Ok(v) => ok(v),
        Err(e) => werr(e),
    }
}

#[derive(Deserialize)]
struct ProjectUpdate {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    jfr_manuscript_id: Option<String>,
    #[serde(default)]
    principal_claim: Option<String>,
    #[serde(default)]
    techniques: Option<String>,
    #[serde(default)]
    settings: Option<Value>,
}

async fn projects_update(
    State(state): State<Arc<AppState>>,
    Path(project_id): Path<String>,
    Json(body): Json<ProjectUpdate>,
) -> Response {
    if let Some(r) = write_gate(&state) {
        return r;
    }
    match labui_writing::update_project(
        &paths(&state),
        &project_id,
        body.title.as_deref(),
        body.jfr_manuscript_id.as_deref(),
        body.principal_claim.as_deref(),
        body.techniques.as_deref(),
        body.settings.as_ref(),
    ) {
        Ok(v) => ok(v),
        Err(e) => werr(e),
    }
}

async fn projects_delete(State(state): State<Arc<AppState>>, Path(project_id): Path<String>) -> Response {
    if let Some(r) = write_gate(&state) {
        return r;
    }
    match labui_writing::delete_project(&paths(&state), &project_id) {
        Ok(()) => ok(json!({"ok": true})),
        Err(e) => werr(e),
    }
}

// ── Files ───────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct FileCreate {
    #[serde(default)]
    title: String,
    #[serde(default)]
    slug: String,
    #[serde(default)]
    content: String,
    #[serde(default = "manuscript_style")]
    page_style: String,
    #[serde(default)]
    layout: Value,
}
fn manuscript_style() -> String {
    "manuscript".into()
}

async fn files_create(
    State(state): State<Arc<AppState>>,
    Path(project_id): Path<String>,
    Json(body): Json<FileCreate>,
) -> Response {
    if let Some(r) = write_gate(&state) {
        return r;
    }
    let layout = if body.layout.is_null() { json!({}) } else { body.layout };
    match labui_writing::create_file(
        &paths(&state),
        &project_id,
        &body.title,
        &body.slug,
        &body.content,
        &body.page_style,
        &layout,
    ) {
        Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
        Err(e) => werr(e),
    }
}

#[derive(Deserialize)]
struct OrderUpdate {
    slugs: Vec<String>,
    base_order: Option<Vec<String>>,
}

async fn files_order(
    State(state): State<Arc<AppState>>,
    Path(project_id): Path<String>,
    Json(body): Json<OrderUpdate>,
) -> Response {
    if let Some(r) = write_gate(&state) {
        return r;
    }
    match labui_writing::reorder_checked(&paths(&state), &project_id, &body.slugs, body.base_order.as_deref()) {
        Ok(()) => ok(json!({"ok": true})),
        Err(e) => werr(e),
    }
}

async fn files_get(
    State(state): State<Arc<AppState>>,
    Path((project_id, slug)): Path<(String, String)>,
) -> Response {
    match labui_writing::load_file(&paths(&state), &project_id, &slug) {
        Ok(v) => file_response(v),
        Err(e) => werr(e),
    }
}

fn file_response(value: Value) -> Response {
    let revision = labui_core::content_revision(value["content"].as_str().unwrap());
    crate::document_response(value, revision)
}

#[derive(Deserialize)]
struct FileUpdate {
    base_revision: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    page_style: Option<String>,
    #[serde(default)]
    layout: Option<Value>,
}

async fn files_update(
    State(state): State<Arc<AppState>>,
    Path((project_id, slug)): Path<(String, String)>,
    Json(body): Json<FileUpdate>,
) -> Response {
    if let Some(r) = write_gate(&state) {
        return r;
    }
    match labui_writing::update_file(
        &paths(&state),
        &project_id,
        &slug,
        body.title.as_deref(),
        body.content.as_deref(),
        body.page_style.as_deref(),
        body.layout.as_ref(),
        body.base_revision.as_deref(),
    ) {
        Ok(v) => file_response(v),
        Err(e) => werr(e),
    }
}

async fn files_delete(
    State(state): State<Arc<AppState>>,
    Path((project_id, slug)): Path<(String, String)>,
) -> Response {
    if let Some(r) = write_gate(&state) {
        return r;
    }
    match labui_writing::delete_file(&paths(&state), &project_id, &slug) {
        Ok(()) => ok(json!({"ok": true})),
        Err(e) => werr(e),
    }
}

// ── Assets ──────────────────────────────────────────────────────────────────

async fn assets_list(State(state): State<Arc<AppState>>, Path(project_id): Path<String>) -> Response {
    match labui_writing::list_assets(&paths(&state), &project_id) {
        Ok(v) => ok(json!({"assets": v})),
        Err(e) => werr(e),
    }
}

async fn assets_upload(
    State(state): State<Arc<AppState>>,
    Path(project_id): Path<String>,
    mut multipart: Multipart,
) -> Response {
    if let Some(r) = write_gate(&state) {
        return r;
    }
    while let Ok(Some(field)) = multipart.next_field().await {
        let name = field.file_name().map(str::to_string).unwrap_or_else(|| "figure".into());
        let mime = field.content_type().map(str::to_string).unwrap_or_default();
        let Ok(bytes) = field.bytes().await else {
            return (StatusCode::BAD_REQUEST, Json(json!({"detail": "could not read upload"}))).into_response();
        };
        match labui_writing::create_asset(&paths(&state), &project_id, &name, &mime, &bytes) {
            Ok(v) => return (StatusCode::CREATED, Json(v)).into_response(),
            Err(e) => return werr(e),
        }
    }
    (StatusCode::BAD_REQUEST, Json(json!({"detail": "no file uploaded"}))).into_response()
}

async fn assets_get(
    State(state): State<Arc<AppState>>,
    Path((project_id, asset_id)): Path<(String, String)>,
) -> Response {
    match labui_writing::get_asset(&paths(&state), &project_id, &asset_id) {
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
                    .header(header::CACHE_CONTROL, "private, no-store")
                    .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
                    .header(header::CONTENT_SECURITY_POLICY, "default-src 'none'; sandbox")
                    .body(Body::from(bytes))
                    .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
            }
            Err(e) => werr(WError::missing(e.to_string())),
        },
        Err(e) => werr(e),
    }
}

async fn assets_delete(
    State(state): State<Arc<AppState>>,
    Path((project_id, asset_id)): Path<(String, String)>,
) -> Response {
    if let Some(r) = write_gate(&state) {
        return r;
    }
    match labui_writing::delete_asset(&paths(&state), &project_id, &asset_id) {
        Ok(()) => ok(json!({"ok": true})),
        Err(e) => werr(e),
    }
}

// ── Citations ───────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct ListQuery {
    #[serde(default)]
    q: String,
    #[serde(default = "default_limit")]
    limit: usize,
}
fn default_limit() -> usize {
    12
}

async fn projects_citations(
    State(state): State<Arc<AppState>>,
    Path(project_id): Path<String>,
) -> Response {
    match labui_writing::project_citations(&paths(&state), &project_id) {
        Ok(v) => ok(json!({"citations": v})),
        Err(e) => werr(e),
    }
}

async fn cite_search(State(state): State<Arc<AppState>>, Query(q): Query<ListQuery>) -> Response {
    match labui_writing::search_papers(&paths(&state), &q.q, q.limit) {
        Ok(v) => ok(json!({"papers": v})),
        Err(e) => werr(e),
    }
}

async fn citations_autocomplete(State(state): State<Arc<AppState>>, Query(q): Query<ListQuery>) -> Response {
    match labui_writing::autocomplete(&paths(&state), &q.q, q.limit) {
        Ok(v) => ok(json!({"citations": v})),
        Err(e) => werr(e),
    }
}

async fn citations_catalog(State(state): State<Arc<AppState>>, Query(q): Query<ListQuery>) -> Response {
    let limit = if q.limit == 12 { 50 } else { q.limit };
    let result = if q.q.trim().is_empty() {
        labui_writing::catalog_all(&paths(&state), limit)
    } else {
        labui_writing::catalog_search(&paths(&state), &q.q, limit)
    };
    match result {
        Ok(v) => ok(json!({"citations": v})),
        Err(e) => werr(e),
    }
}

#[derive(Deserialize)]
struct ExportQuery {
    #[serde(default = "bibtex")]
    format: String,
}
fn bibtex() -> String {
    "bibtex".into()
}

async fn citations_export(State(state): State<Arc<AppState>>, Query(q): Query<ExportQuery>) -> Response {
    let format = q.format.to_lowercase();
    if !matches!(format.as_str(), "bibtex" | "bib" | "bibtex-catalog") {
        return (StatusCode::BAD_REQUEST, Json(json!({"detail": "format must be 'bibtex'"}))).into_response();
    }
    match labui_writing::catalog_bibtex(&paths(&state)) {
        Ok(text) => text_response(text, "labui-citation-catalog.bib"),
        Err(e) => werr(e),
    }
}

async fn citations_sync(State(state): State<Arc<AppState>>) -> Response {
    if let Some(r) = write_gate(&state) {
        return r;
    }
    match labui_writing::sync_catalog(&paths(&state)) {
        Ok(count) => ok(json!({"synced": count})),
        Err(e) => werr(e),
    }
}

// ── Audit ───────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct AuditBody {
    #[serde(default)]
    text: String,
    #[serde(default)]
    section: Option<String>,
}

fn valid_section(section: Option<String>) -> Option<String> {
    let s = section?.trim().to_lowercase();
    if skills::section_ids().contains(&s.as_str()) {
        Some(s)
    } else {
        None
    }
}

async fn writing_audit(State(state): State<Arc<AppState>>, Json(body): Json<AuditBody>) -> Response {
    let paths = paths(&state);
    if !skills::is_installed(&paths, skills::DEFAULT_SKILL) {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"detail": "no writing standard installed (Local_Rag/rag/skills/)"})),
        )
            .into_response();
    }
    let section = valid_section(body.section);
    match audit::audit_draft(&paths, &body.text, section.as_deref()) {
        Ok(report) => ok(report),
        Err(e) => werr(e),
    }
}

#[derive(Deserialize)]
struct SectionQuery {
    #[serde(default)]
    section: String,
}

async fn file_audit(
    State(state): State<Arc<AppState>>,
    Path((project_id, slug)): Path<(String, String)>,
    Query(q): Query<SectionQuery>,
) -> Response {
    let paths = paths(&state);
    if !skills::is_installed(&paths, skills::DEFAULT_SKILL) {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"detail": "no writing standard installed (Local_Rag/rag/skills/)"})),
        )
            .into_response();
    }
    let file = match labui_writing::load_file(&paths, &project_id, &slug) {
        Ok(f) => f,
        Err(e) => return werr(e),
    };
    let content = file.get("content").and_then(Value::as_str).unwrap_or("").to_string();
    let mut sec = valid_section(Some(q.section));
    if sec.is_none() {
        sec = labui_writing::guess_section(&[
            file.get("slug").and_then(Value::as_str).unwrap_or(""),
            file.get("title").and_then(Value::as_str).unwrap_or(""),
        ]);
    }
    let mut report = match audit::audit_draft(&paths, &content, sec.as_deref()) {
        Ok(report) => report,
        Err(e) => return werr(e),
    };
    report["file"] = json!({
        "slug": file.get("slug").cloned().unwrap_or(Value::Null),
        "title": file.get("title").cloned().unwrap_or(Value::Null),
        "section_guess": sec
    });
    ok(report)
}

async fn project_audit(State(state): State<Arc<AppState>>, Path(project_id): Path<String>) -> Response {
    let paths = paths(&state);
    if !skills::is_installed(&paths, skills::DEFAULT_SKILL) {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"detail": "no writing standard installed (Local_Rag/rag/skills/)"})),
        )
            .into_response();
    }
    let project = match labui_writing::load_project(&paths, &project_id) {
        Ok(p) => p,
        Err(e) => return werr(e),
    };
    let mut files = Vec::new();
    if let Some(list) = project.get("files").and_then(Value::as_array) {
        for f in list {
            let slug = f.get("slug").and_then(Value::as_str).unwrap_or("");
            let doc = match labui_writing::load_file(&paths, &project_id, slug) {
                Ok(d) => d,
                Err(e) => return werr(e),
            };
            let sec = labui_writing::guess_section(&[
                doc.get("slug").and_then(Value::as_str).unwrap_or(""),
                doc.get("title").and_then(Value::as_str).unwrap_or(""),
            ]);
            let content = doc.get("content").and_then(Value::as_str).unwrap_or("");
            let report = match audit::audit_draft(&paths, content, sec.as_deref()) {
                Ok(report) => report,
                Err(e) => return werr(e),
            };
            files.push(json!({
                "slug": slug,
                "title": f.get("title").cloned().unwrap_or(Value::Null),
                "section_guess": sec,
                "report": report
            }));
        }
    }
    let combined = match labui_writing::render_export_md(&paths, &project_id) {
        Ok(text) => text,
        Err(e) => return werr(e),
    };
    ok(json!({
        "project": {"id": project_id, "title": project.get("title").cloned().unwrap_or(Value::Null)},
        "files": files,
        "combined": audit::audit_text(&combined, None)
    }))
}

// ── Export ──────────────────────────────────────────────────────────────────

async fn projects_export(
    State(state): State<Arc<AppState>>,
    Path(project_id): Path<String>,
    Query(q): Query<ExportQuery>,
) -> Response {
    let paths = paths(&state);
    let format = q.format.to_lowercase();
    match format.as_str() {
        "bibtex" => {
            let citations = match labui_writing::project_citations(&paths, &project_id) {
                Ok(c) => c,
                Err(e) => return werr(e),
            };
            text_response(labui_writing::render_bibtex(&citations), &format!("{project_id}-references.bib"))
        }
        "md" => match labui_writing::render_export_md(&paths, &project_id) {
            Ok(text) => text_response(text, &format!("{project_id}.md")),
            Err(e) => werr(e),
        },
        "html" | "print" => match render_export_html(&paths, &project_id) {
            Ok(text) => html_response(text, &format!("{project_id}.html")),
            Err(e) => werr(e),
        },
        _ => (
            StatusCode::BAD_REQUEST,
            Json(json!({"detail": "format must be 'md', 'html', 'print', or 'bibtex'"})),
        )
            .into_response(),
    }
}

fn offline_markdown(text: &str) -> String {
    use pulldown_cmark::{html, Event, Options, Parser, Tag, TagEnd};
    let parser = Parser::new_ext(text, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_FOOTNOTES | Options::ENABLE_TASKLISTS);
    let safe = parser.map(|event| match event {
        Event::Html(raw) | Event::InlineHtml(raw) => Event::Text(raw),
        // Figures may point to private authenticated resources or remote URLs.
        // Preserve the description without embedding credentials or fetching.
        Event::Start(Tag::Image { .. }) => Event::Text("[Figure: ".into()),
        Event::End(TagEnd::Image) => Event::Text("]".into()),
        Event::Start(Tag::Link { link_type, dest_url, title, id }) => {
            let safe_url = dest_url.starts_with('#') || url::Url::parse(&dest_url)
                .is_ok_and(|url| matches!(url.scheme(), "https" | "http" | "mailto"));
            Event::Start(Tag::Link { link_type, dest_url: if safe_url { dest_url } else { "#".into() }, title, id })
        },
        other => other,
    });
    let mut output = String::new();
    html::push_html(&mut output, safe);
    output
}

fn render_export_html(paths: &Paths, project_id: &str) -> Result<String, WError> {
    let project = labui_writing::load_project(paths, project_id)?;
    let text = labui_writing::render_export_md(paths, project_id)?;
    let title = project.get("title").and_then(Value::as_str).unwrap_or("Manuscript");
    let settings = project.get("settings").cloned().unwrap_or_else(labui_writing::default_layout);
    let get = |k: &str, d: f64| settings.get(k).and_then(Value::as_f64).unwrap_or(d);
    let page_w = if settings.get("page_size").and_then(Value::as_str) == Some("letter") { "8.5in" } else { "210mm" };
    let page_h = if settings.get("page_size").and_then(Value::as_str) == Some("letter") { "11in" } else { "297mm" };
    let style = settings.get("page_style").and_then(Value::as_str)
        .filter(|s| labui_writing::PAGE_STYLES.contains(s)).unwrap_or("manuscript");
    let bg = settings.get("page_color").and_then(Value::as_str)
        .filter(|color| color.strip_prefix('#').is_some_and(|hex| matches!(hex.len(),3|6|8) && hex.bytes().all(|b| b.is_ascii_hexdigit())))
        .unwrap_or("#fffdf8");
    let content = offline_markdown(&text);
    let css = format!(
        ":root{{--mt:{}mm;--mr:{}mm;--mb:{}mm;--ml:{}mm;--paper-bg:{};--fs:{}px;--lh:{};}}
         @page{{size:{page_w} {page_h};margin:var(--mt) var(--mr) var(--mb) var(--ml);}}
         *{{box-sizing:border-box;}}body{{margin:0;color:#29251f;background:#ece8df;font-family:Georgia,serif;}}
         main{{width:min(100%,8.5in);min-height:11in;margin:24px auto;padding:var(--mt) var(--mr) var(--mb) var(--ml);background:var(--paper-bg);font-size:var(--fs);line-height:var(--lh);}}
         h1,h2,h3{{break-after:avoid;}}img{{max-width:100%;height:auto;display:block;margin:1em auto;}}figure{{break-inside:avoid;margin:1.2em 0;}}
         figcaption{{text-align:center;color:#665f55;font-size:.9em;}}table{{border-collapse:collapse;max-width:100%;}}th,td{{border-bottom:1px solid #cfc8bc;padding:5px 8px;text-align:left;}}
         @media print{{body{{background:white;}}main{{width:auto;min-height:0;margin:0;box-shadow:none;}}}}",
        get("margin_top", 22.0),
        get("margin_right", 22.0),
        get("margin_bottom", 22.0),
        get("margin_left", 22.0),
        bg,
        get("font_size", 14.0),
        get("line_height", 1.72),
    );
    Ok(format!(
        "<!doctype html><html><head><meta charset='utf-8'><title>{}</title>
         <meta http-equiv='Content-Security-Policy' content=\"default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'\">
         <meta name='referrer' content='no-referrer'>
         <style>{css}</style></head><body><main class='{style}' id='paper'><div id='content'>{content}</div></main>
         </body></html>",
        escape_html(title)
    ))
}

#[test]
fn offline_export_is_readable_without_scripts_or_external_requests() {
    let html = offline_markdown("# Results\n\n**Observed** [source](https://example.org)\n\n<script>alert(1)</script>\n\n![figure](https://example.org/private?token=secret)\n\n[unsafe](javascript:alert(1))");
    assert!(html.contains("<h1>Results</h1>") && html.contains("<strong>Observed</strong>"));
    assert!(html.contains("href=\"https://example.org\"") && html.contains("[Figure: figure]"));
    assert!(!html.contains("<script") && !html.contains("javascript:") && !html.contains("secret"));
}

fn text_response(text: String, filename: &str) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::CONTENT_DISPOSITION, format!("attachment; filename=\"{filename}\""))
        .body(Body::from(text))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn html_response(text: String, filename: &str) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(header::CONTENT_DISPOSITION, format!("attachment; filename=\"{filename}\""))
        .body(Body::from(text))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

async fn push_jfr(
    State(state): State<Arc<AppState>>, Path(project_id): Path<String>, Json(body): Json<Value>,
) -> Response {
    if let Some(r) = write_gate(&state) {
        return r;
    }
    let paths = paths(&state);
    let project = match labui_writing::load_project(&paths, &project_id) {
        Ok(p) => p,
        Err(e) => return werr(e),
    };
    let abstract_text = match labui_writing::abstract_text(&paths, &project_id) {
        Ok(t) => t,
        Err(e) => return werr(e),
    };
    if abstract_text.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"detail": "Add text to the abstract or first section before saving the manuscript."})),
        )
            .into_response();
    }
    let title = project.get("title").and_then(Value::as_str).unwrap_or("Untitled manuscript");
    let mut claim = project
        .get("principal_claim")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if claim.is_empty() {
        let trimmed = abstract_text.trim();
        let first = trimmed.split(". ").next().unwrap_or(trimmed).trim_end_matches('.');
        claim = if first.chars().count() > 8 {
            format!("{first}.")
        } else {
            trimmed.chars().take(200).collect()
        };
    }
    let techniques: Vec<String> = project
        .get("techniques")
        .and_then(Value::as_str)
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect();
    let slug = project.get("slug").and_then(Value::as_str).unwrap_or(&project_id);
    let linked = project
        .get("jfr_manuscript_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let lab_paths = self::lab_paths(&state);
    let ms_id = linked.clone().unwrap_or_else(|| format!("wp.{slug}"));
    let mut db = match labui_lab::open(&lab_paths) {
        Ok(db) => db,
        Err(e) => return lab_err(e),
    };
    // One attached transaction rolls both updates back on SQL failures.
    // WAL does not guarantee cross-database atomicity on machine power loss.
    let result = (|| -> Result<bool, WError> {
        let registry = paths.manuscripts_db.to_str().ok_or_else(|| WError::bad("Invalid writing database path"))?;
        db.execute("ATTACH DATABASE ? AS writing", [registry])?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let existing = labui_lab::tracker::manuscript_in(&tx, &ms_id).map_err(|e| WError::bad(e.msg))?;
        if linked.is_some() && (existing.is_null()
            || body["base_revision"] != labui_lab::tracker::manuscript_revision(&existing)) {
            return Err(WError { conflict: true, ..WError::bad(
                "The linked manuscript changed or is missing. Review it before pushing again.") });
        }
        if linked.is_none() && !existing.is_null() {
            return Err(WError { conflict: true, ..WError::bad(
                "A different manuscript already uses this project name. Its record has been preserved.") });
        }
        let updated = tx.execute("UPDATE writing.writing_projects SET jfr_manuscript_id=?, updated_at=?
            WHERE id=? AND updated_at=? AND COALESCE(jfr_manuscript_id,'')=?",
            rusqlite::params![ms_id, labui_writing::now(), project_id, project["updated_at"].as_f64(),
                linked.as_deref().unwrap_or("")])?;
        if updated != 1 {
            return Err(WError { conflict: true, ..WError::bad("The writing project changed. Reload before pushing.") });
        }
        let (_, created) = labui_lab::tracker::upsert_manuscript_in(
            &tx, title, &abstract_text, &claim, &techniques, None, Some(&ms_id),
        ).map_err(|e| WError::bad(e.msg))?;
        tx.commit()?;
        Ok(created)
    })();
    let created = match result {
        Ok(created) => created,
        Err(e) => return werr(e),
    };
    ok(json!({
        "jfr_manuscript_id": ms_id,
        "created": created,
        "recommend_url": format!("/recommend?ms={ms_id}")
    }))
}

fn lab_paths(state: &AppState) -> labui_lab::Paths {
    labui_lab::Paths::from_config(&state.config)
}

fn lab_err(e: labui_lab::LabError) -> Response {
    let code = if e.not_found { StatusCode::NOT_FOUND } else { StatusCode::BAD_REQUEST };
    (code, Json(json!({"detail": e.msg}))).into_response()
}

// ── Skills ──────────────────────────────────────────────────────────────────

async fn skills_list(State(state): State<Arc<AppState>>) -> Response {
    let paths = paths(&state);
    let packs = skills::list_skills(&paths);
    let default = if skills::is_installed(&paths, skills::DEFAULT_SKILL) {
        Some(skills::DEFAULT_SKILL)
    } else {
        None
    };
    ok(json!({
        "skills": packs,
        "sections": skills::section_ids(),
        "default": default,
        "root": skills::skill_root(&paths).to_string_lossy()
    }))
}

#[derive(Deserialize)]
struct BriefQuery {
    #[serde(default)]
    section: String,
    #[serde(default = "draft")]
    mode: String,
    #[serde(default)]
    skill: String,
    #[serde(default)]
    preview: bool,
}
fn draft() -> String {
    "draft".into()
}

async fn skill_brief(State(state): State<Arc<AppState>>, Query(q): Query<BriefQuery>) -> Response {
    let paths = paths(&state);
    let skill = if q.skill.is_empty() { skills::DEFAULT_SKILL.to_string() } else { q.skill };
    if !skills::is_installed(&paths, &skill) {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"detail": format!("skill '{skill}' is not installed")})),
        )
            .into_response();
    }
    let section = skills::section_ids().iter().find(|s| **s == q.section).copied();
    let mut stats = skills::brief_stats(&paths, section, &q.mode, &skill);
    if q.preview {
        stats["text"] = json!(skills::build_writing_brief(
            &paths,
            section,
            &q.mode,
            &skill,
            skills::DEFAULT_BUDGET_CHARS,
            false
        ));
    }
    ok(stats)
}

async fn skill_phrasebank(
    State(state): State<Arc<AppState>>,
    Path(skill): Path<String>,
) -> Response {
    if !skill.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-') {
        return (StatusCode::BAD_REQUEST, Json(json!({"detail": "bad skill name"}))).into_response();
    }
    let paths = paths(&state);
    match skills::phrasebank_path(&paths, &skill) {
        Some(path) => match std::fs::read_to_string(path) {
            Ok(body) => html_response(body, &format!("{skill}-phrasebank.html")),
            Err(e) => werr(WError::missing(e.to_string())),
        },
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({"detail": format!("skill '{skill}' has no references/phrase-bank.md")})),
        )
            .into_response(),
    }
}

// Filesystem and phrase matching work stays off the streaming runtime.
async fn style_job(state: Arc<AppState>, writing: bool,
    job: impl FnOnce(&Paths) -> WResult<Value> + Send + 'static) -> Response {
    if writing {
        if let Some(response) = write_gate(&state) { return response; }
    }
    let paths = paths(&state);
    match tokio::task::spawn_blocking(move || job(&paths)).await {
        Ok(Ok(result)) => ok(result),
        Ok(Err(err)) => werr(err),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR,Json(json!({"detail":"Writing style analysis interrupted."}))).into_response(),
    }
}

async fn style_list(State(s): State<Arc<AppState>>) -> Response {
    style_job(s,false,style::list).await
}
async fn style_get(State(s): State<Arc<AppState>>,Path(id): Path<String>) -> Response {
    style_job(s,false,move |p| style::get(p,&id)).await
}
#[derive(Deserialize)]
struct SampleBody { #[serde(default)] title:String, content:String }
async fn style_add(State(s): State<Arc<AppState>>,Json(body): Json<SampleBody>) -> Response {
    style_job(s,true,move |p| style::add(p,&body.title,&body.content)).await
}
#[derive(Deserialize)]
struct StyleRevision { revision:String }
async fn style_delete(State(s): State<Arc<AppState>>,Path(id): Path<String>,Query(q): Query<StyleRevision>) -> Response {
    style_job(s,true,move |p| style::remove(p,&id,&q.revision)).await
}
async fn style_bank(State(s): State<Arc<AppState>>) -> Response {
    style_job(s,false,style::phrasebank).await
}
async fn style_context(State(s): State<Arc<AppState>>) -> Response {
    style_job(s,false,|p| {
        let text = style::prompt_samples(p)?;
        Ok(json!({"text":text,"revision":labui_core::content_revision(&text)}))
    }).await
}
#[derive(Deserialize)]
struct HiddenPhrases { ids:Vec<String>, hidden:Option<bool> }
async fn style_hide(State(s): State<Arc<AppState>>,Json(body): Json<HiddenPhrases>) -> Response {
    style_job(s,true,move |p| style::set_hidden(p,&body.ids,body.hidden.unwrap_or(true))).await
}

#[derive(Deserialize)]
struct PhraseQuery { section:Option<String>, skill:Option<String> }
async fn section_phrases(State(s): State<Arc<AppState>>,Query(q): Query<PhraseQuery>) -> Response {
    style_job(s,false,move |p| {
        if q.skill.as_deref().is_some_and(|k| !k.is_empty() && k!=skills::DEFAULT_SKILL) {
            return Err(WError::missing("Unknown writing standard."));
        }
        let text = q.section.unwrap_or_default();
        let section = labui_writing::guess_section(&[&text]);
        let title = skills::SECTION_MAP.iter().find(|spec| Some(spec.id)==section.as_deref()).map(|spec|spec.bank);
        let bank = style::phrasebank(p)?;
        let mut moves = vec![];
        for card in bank["cards"].as_array().unwrap() {
            let sec = card["sec"].as_str().unwrap();
            let general = sec.starts_with("1.");
            if !general && Some(sec)!=title { continue; }
            let mut card = card.clone();
            card["general"] = json!(general);
            card["corpus"].as_array_mut().unwrap().truncate(2);
            moves.push(card);
        }
        moves.sort_by_key(|m|m["general"].as_bool());
        Ok(json!({"section":section,"bank_section":title,"moves":moves,"samples":bank["samples"].as_array().unwrap().len()}))
    }).await
}
