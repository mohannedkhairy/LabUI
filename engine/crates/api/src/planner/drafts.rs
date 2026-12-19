//! Recovery copies live in the selected library, independent of the random
//! desktop HTTP port. Keep them separate from committed records and mirrors.
use super::*;
use std::{collections::BTreeMap, fs, sync::Mutex};

pub(super) fn routes() -> Router<Arc<AppState>> {
    Router::new().route("/plan/draft/{kind}", get(read).put(write))
}

#[derive(Deserialize)]
struct Target { id: Option<String> }

#[derive(Deserialize)]
struct Update {
    revision: String,
    draft: Option<Draft>,
}

#[derive(Deserialize, serde::Serialize)]
struct Draft {
    base: String,
    fields: BTreeMap<String,String>,
}

static DRAFTS: Mutex<()> = Mutex::new(());

fn access(s: &AppState, kind: &str, target: Target, update: Option<Update>) -> Response {
    if let Some(r) = gate(s) { return r; }
    if !matches!(kind, "task" | "experiment") {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let dir = s.config.data_dir.join("planner-drafts");
    let key = labui_core::content_revision(&json!([kind,target.id]).to_string());
    let path = dir.join(format!("{key}.json"));
    let _guard = DRAFTS.lock().unwrap();
    let problem = || (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"detail":"Cannot access the planner recovery copy."}))).into_response();
    if dir.is_symlink() || path.is_symlink() { return problem(); }
    let previous = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return problem(),
    };
    let revision = labui_core::content_revision(&previous);
    let Some(update) = update else {
        let draft = if previous.is_empty() { None } else {
            match serde_json::from_str::<Draft>(&previous) {
                Ok(value) => Some(value),
                Err(_) => return problem(),
            }
        };
        return Json(json!({"revision":revision,"draft":draft})).into_response();
    };
    if update.revision != revision {
        return (StatusCode::CONFLICT, Json(json!({"detail":"A different window changed this recovery copy. Download your edits before closing."}))).into_response();
    }
    let text = match update.draft {
        Some(draft) => {
            let text = serde_json::to_string(&draft).unwrap();
            if fs::create_dir_all(&dir).and_then(|_|labui_core::write_document(&path, text.as_bytes(), false)).is_err() {
                return problem();
            }
            text
        }
        None => {
            if !previous.is_empty() && fs::remove_file(&path).is_err() { return problem(); }
            String::new()
        }
    };
    Json(json!({"revision":labui_core::content_revision(&text)})).into_response()
}

async fn read(State(s): State<Arc<AppState>>, Path(kind): Path<String>, Query(target): Query<Target>) -> Response {
    access(&s, &kind, target, None)
}

async fn write(State(s): State<Arc<AppState>>, Path(kind): Path<String>, Query(target): Query<Target>, Json(update): Json<Update>) -> Response {
    access(&s, &kind, target, Some(update))
}
