//! Read-only port of GitHub main@4e97651's dashboard context in web/app.py.
//! Never import web records, initialize storage, or call a model to render home.
use std::sync::Arc;
use axum::{extract::State, http::StatusCode, response::{IntoResponse,Response}, routing::get, Json, Router};
use labui_core::Config;
use labui_lab::{notes, tracker, Paths};
use serde_json::{json, Value};
use crate::AppState;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new().route("/dashboard", get(read))
}

fn section<T: Default>(result: anyhow::Result<T>, name: &str, warnings: &mut Vec<String>) -> T {
    result.unwrap_or_else(|e| {
        tracing::warn!(section = name, error = %e, "dashboard section unavailable");
        warnings.push(format!("{name} could not be loaded."));
        T::default()
    })
}

fn days_since(iso: &str, now: chrono::DateTime<chrono::Utc>) -> i64 {
    // Match main's _days_since: elapsed UTC days for aware timestamps; missing,
    // malformed or naive dates return zero rather than inventing elapsed time.
    let normalized = if iso.as_bytes().get(10) == Some(&b' ') { iso.replacen(' ', "T", 1) } else { iso.to_string() };
    chrono::DateTime::parse_from_rfc3339(&normalized).map(|date|
        (now.timestamp() - date.timestamp()).div_euclid(86400)).unwrap_or(0)
}

fn memory(cfg: &Config) -> anyhow::Result<(usize, Vec<Value>, Vec<Value>)> {
    let path = cfg.rag_data_dir().join("memory.db");
    if !path.exists() { return Ok((0, vec![], vec![])); }
    let conn = labui_core::db::open_readonly(&path)?;
    let has = |name: &str| -> anyhow::Result<bool> {
        Ok(conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name=?)", [name], |r| r.get(0))?)
    };
    let (count, sessions) = if has("sessions")? {
        let count: usize = conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?;
        let mut stmt = conn.prepare("SELECT session_id,title,agent_id,updated_at,turn_count FROM sessions ORDER BY updated_at DESC LIMIT 5")?;
        let rows = stmt.query_map([], labui_lab::row_to_json)?.collect::<Result<Vec<_>, _>>()?;
        (count, rows)
    } else { (0, vec![]) };
    let findings = if has("memories")? {
        let mut stmt = conn.prepare("SELECT memory_id,content,memory_type,importance,source_query,created_at,access_count FROM memories ORDER BY created_at DESC LIMIT 5")?;
        let rows = stmt.query_map([], labui_lab::row_to_json)?.collect::<Result<Vec<_>, _>>()?;
        rows
    } else { vec![] };
    Ok((count, sessions, findings))
}

pub fn snapshot(cfg: &Config) -> Value {
    let mut warnings = vec![];
    let mut paths = Paths::from_config(cfg);
    paths.read_only = true;
    let manuscripts = section(tracker::list_manuscripts(&paths).map_err(Into::into), "Manuscripts", &mut warnings);
    let published = manuscripts.iter().filter(|m| m["is_published"] == 1).count();
    let mut active = section(tracker::list_active_submissions(&paths).map_err(Into::into), "Submissions", &mut warnings);
    let now = chrono::Utc::now();
    for submission in &mut active {
        let date = submission["submitted_at"].as_str().filter(|s| !s.is_empty())
            .or_else(|| submission["created_at"].as_str()).unwrap_or("");
        let days = days_since(date, now);
        submission["days_elapsed"] = json!(days);
    }
    let counts = || -> anyhow::Result<(i64, i64)> {
        let conn = labui_lab::open(&paths)?;
        Ok((conn.query_row("SELECT COUNT(*) FROM submission", [], |r| r.get(0))?,
            conn.query_row("SELECT COUNT(*) FROM journal", [], |r| r.get(0))?))
    };
    let (total_subs, journal_count) = section(counts(), "Publishing counts", &mut warnings);
    let papers = || -> anyhow::Result<(i64, i64)> {
        if !cfg.rag_db_path().exists() { return Ok((0, 0)); }
        let conn = labui_core::db::open_readonly(&cfg.rag_db_path())?;
        Ok((conn.query_row("SELECT COUNT(*) FROM papers", [], |r| r.get(0))?,
            conn.query_row("SELECT COUNT(*) FROM chunks", [], |r| r.get(0))?))
    };
    let (paper_count, chunk_count) = section(papers(), "Library counts", &mut warnings);
    let (session_count, sessions, findings) = section(memory(cfg), "Conversations and research memory", &mut warnings);
    let recent_notes = || -> anyhow::Result<Vec<Value>> {
        let mut rows = notes::list(&cfg.notes_dir())?;
        rows.truncate(3);
        for note in &mut rows {
            let full = notes::get(&cfg.notes_dir(), note["id"].as_str().unwrap_or(""))?;
            let (_, body) = labui_lab::planner::parse_note(full["content"].as_str().unwrap_or(""));
            let body = body.trim_start();
            let body = if body.starts_with("# ") { body.split_once('\n').map(|(_, rest)| rest).unwrap_or("") } else { body };
            note["preview"] = json!(body.trim().chars().take(140).collect::<String>().replace('\n', " "));
        }
        Ok(rows)
    };
    let notes = section(recent_notes(), "Notes", &mut warnings);
    json!({
        "manuscript_count": manuscripts.len(), "manuscripts": manuscripts,
        "published_count": published, "in_progress_count": manuscripts.len() - published,
        "active_sub_count": active.len(), "active_subs": active,
        "total_subs": total_subs, "journal_count": journal_count,
        "rag_paper_count": paper_count, "rag_chunk_count": chunk_count,
        "chat_sessions": sessions, "chat_session_count": session_count,
        "recent_findings": findings, "recent_notes": notes, "warnings": warnings,
    })
}

async fn read(State(state): State<Arc<AppState>>) -> Response {
    let cfg = state.config.clone();
    match tokio::task::spawn_blocking(move || snapshot(&cfg)).await {
        Ok(value) => Json(value).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"detail":"Dashboard could not be loaded."}))).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::{Body,to_bytes}, extract::Request, http::StatusCode};
    use tower::ServiceExt;

    #[test]
    fn elapsed_days_follow_the_github_utc_timestamp_contract() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-10T12:00:00Z").unwrap().to_utc();
        assert_eq!(days_since("2026-12-09T13:00:00Z", now), 0);
        assert_eq!(days_since("2026-12-09T11:00:00Z", now), 1);
        assert_eq!(days_since("2026-12-10T13:00:00Z", now), -1);
        for date in ["", "broken", "2026-12-01", "2026-12-01T12:00:00"] {
            assert_eq!(days_since(date, now), 0);
        }
    }

    #[test]
    fn empty_home_does_not_initialize_any_user_storage() {
        let root = std::env::temp_dir().join(format!("labui-home-{}", labui_lab::uuid_hex()));
        let mut cfg = Config::standalone(root.clone());
        cfg.allow_writes = true;
        let data = snapshot(&cfg);
        for key in ["manuscript_count","published_count","in_progress_count","active_sub_count","total_subs","journal_count","rag_paper_count","rag_chunk_count","chat_session_count"] {
            assert_eq!(data[key], 0, "{key}");
        }
        for key in ["manuscripts","active_subs","chat_sessions","recent_findings","recent_notes","warnings"] {
            assert_eq!(data[key], json!([]), "{key}");
        }
        assert!(!root.exists(), "Rendering home must not create a library or any database");
    }

    #[test]
    fn broken_section_is_reported_without_losing_the_other_panels() {
        let root = std::env::temp_dir().join(format!("labui-home-broken-{}", labui_lab::uuid_hex()));
        let cfg = Config::standalone(root.clone());
        std::fs::create_dir_all(cfg.rag_data_dir()).unwrap();
        std::fs::write(cfg.rag_db_path(), b"not a sqlite database").unwrap();
        let data = snapshot(&cfg);
        assert_eq!(data["warnings"], json!(["Library counts could not be loaded."]));
        assert_eq!(data["manuscripts"], json!([]));
        assert!(!cfg.jfr_db_path().exists());
        assert_eq!(std::fs::read(cfg.rag_db_path()).unwrap(), b"not a sqlite database");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn dashboard_uses_only_fixture_records_and_is_authenticated() {
        let root = std::env::temp_dir().join(format!("labui-home-api-{}", labui_lab::uuid_hex()));
        let mut cfg = Config::standalone(root.clone());
        cfg.allow_writes = true;
        cfg.token = Some("fixture-home".into());
        let paths = Paths::from_config(&cfg);
        let ms = tracker::create_manuscript(&paths, &json!({"title":"Fixture manuscript","abstract":"Abstract","principal_claim":"Claim"})).unwrap();
        let journal = tracker::add_journal(&paths, &json!({"name":"Fixture journal"})).unwrap();
        tracker::create_submission(&paths, &json!({"manuscript_id":ms["id"],"journal_id":journal["id"],"initial_state":"submitted","occurred_on":labui_lab::today_iso()})).unwrap();
        notes::create(&cfg.notes_dir(), "Fixture note", "A note body.", "", None).unwrap();
        let (app, state) = crate::router_with_state(cfg.clone());
        state.sessions.create_session("Fixture conversation", "chat").unwrap();
        let conn = labui_core::db::open_rw(&cfg.rag_data_dir().join("memory.db")).unwrap();
        conn.execute_batch("CREATE TABLE memories(memory_id TEXT, content TEXT, memory_type TEXT, importance REAL, source_query TEXT, created_at REAL, access_count INTEGER);
            INSERT INTO memories VALUES('fixture','A retained finding.','finding',0.7,'Fixture?',1,0);").unwrap();
        drop(conn);
        let conn = labui_core::db::open_rw(&cfg.rag_db_path()).unwrap();
        conn.execute_batch("CREATE TABLE papers(paper_id TEXT); CREATE TABLE chunks(chunk_id TEXT);
            INSERT INTO papers VALUES('fixture'); INSERT INTO chunks VALUES('one'),('two');").unwrap();
        let request = |auth| {
            let req = Request::get("/api/dashboard");
            let req = if auth { req.header("Authorization","Bearer fixture-home") } else { req };
            req.body(Body::empty()).unwrap()
        };
        assert_eq!(app.clone().oneshot(request(false)).await.unwrap().status(), StatusCode::UNAUTHORIZED);
        let response = app.oneshot(request(true)).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let data: Value = serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
        assert_eq!(data["manuscript_count"],1);
        assert_eq!(data["active_sub_count"],1);
        assert_eq!(data["total_subs"],1);
        assert_eq!(data["journal_count"],1);
        assert_eq!(data["rag_paper_count"],1);
        assert_eq!(data["rag_chunk_count"],2);
        assert_eq!(data["chat_sessions"][0]["title"],"Fixture conversation");
        assert_eq!(data["recent_findings"][0]["content"],"A retained finding.");
        assert_eq!(data["recent_notes"][0]["preview"],"A note body.");
        assert_eq!(data["warnings"],json!([]));
        drop(conn);
        drop(state);
        std::fs::remove_dir_all(root).unwrap();
    }
}
