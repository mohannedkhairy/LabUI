//! Conversation sessions — memory.db schema-compatible port of rag/memory.py
//! (sessions/turns). Write gate: while the Python service owns the live data
//! dir (M1 dev), the engine keeps sessions in process memory; disk persistence
//! activates with the adoption wizard (--allow-writes).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;
use serde_json::{json, Value};

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs_f64()
}

fn uuid() -> String {
    uuid::Uuid::new_v4().to_string()
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS sessions (
    session_id  TEXT PRIMARY KEY,
    title       TEXT NOT NULL,
    agent_id    TEXT NOT NULL DEFAULT 'chat',
    created_at  REAL NOT NULL,
    updated_at  REAL NOT NULL,
    turn_count  INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS turns (
    turn_id     TEXT PRIMARY KEY,
    session_id  TEXT NOT NULL REFERENCES sessions(session_id) ON DELETE CASCADE,
    turn_index  INTEGER NOT NULL,
    role        TEXT NOT NULL,
    content     TEXT NOT NULL,
    agent_id    TEXT,
    papers_json TEXT DEFAULT '[]',
    sources_json TEXT DEFAULT '[]',
    web_json    TEXT DEFAULT '[]',
    created_at  REAL NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_turns_session ON turns(session_id, turn_index);
";

#[derive(Default)]
pub struct MemState {
    sessions: Vec<Value>,
    turns: HashMap<String, Vec<Value>>,
}

pub enum SessionStore {
    Disk(PathBuf),
    Memory(Mutex<MemState>),
}

impl SessionStore {
    pub fn new(path: PathBuf, allow_writes: bool) -> Result<Self> {
        if allow_writes {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let conn = labui_core::db::open_rw(&path)?;
            conn.execute_batch(SCHEMA)?;
            Ok(Self::Disk(path))
        } else {
            tracing::info!("sessions kept in process memory (write gate off; Python service owns the data dir)");
            Ok(Self::Memory(Mutex::new(MemState::default())))
        }
    }

    pub fn create_session(&self, title: &str, agent_id: &str) -> Result<String> {
        let id = uuid();
        let t = now();
        let title: String = title.chars().take(120).collect();
        match self {
            Self::Disk(path) => {
                let conn = labui_core::db::open_rw(path)?;
                conn.execute(
                    "INSERT INTO sessions (session_id,title,agent_id,created_at,updated_at) VALUES (?,?,?,?,?)",
                    rusqlite::params![id, title, agent_id, t, t],
                )?;
            }
            Self::Memory(m) => {
                m.lock().unwrap().sessions.push(json!({
                    "session_id": id, "title": title, "agent_id": agent_id,
                    "created_at": t, "updated_at": t, "turn_count": 0,
                }));
            }
        }
        Ok(id)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_turn(
        &self,
        session_id: &str,
        role: &str,
        content: &str,
        agent_id: Option<&str>,
        sources: &[Value],
        web: &[Value],
    ) -> Result<String> {
        let turn_id = uuid();
        let t = now();
        let papers: Vec<String> = sources
            .iter()
            .filter_map(|p| p["paper_id"].as_str().map(str::to_string))
            .collect();
        let papers_json = serde_json::to_string(&papers)?;
        let sources_json = serde_json::to_string(sources)?;
        let web_json = serde_json::to_string(web)?;
        match self {
            Self::Disk(path) => {
                let mut db = labui_core::db::open_rw(path)?;
                let conn = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                let idx: i64 = conn.query_row(
                    "SELECT COALESCE(MAX(turn_index)+1, 0) FROM turns WHERE session_id=?",
                    [session_id],
                    |r| r.get(0),
                )?;
                conn.execute(
                    "INSERT INTO turns (turn_id,session_id,turn_index,role,content,agent_id,papers_json,sources_json,web_json,created_at) VALUES (?,?,?,?,?,?,?,?,?,?)",
                    rusqlite::params![turn_id, session_id, idx, role, content, agent_id, papers_json, sources_json, web_json, t],
                )?;
                conn.execute(
                    "UPDATE sessions SET updated_at=?, turn_count=turn_count+1 WHERE session_id=?",
                    rusqlite::params![t, session_id],
                )?;
                conn.commit()?;
            }
            Self::Memory(m) => {
                let mut m = m.lock().unwrap();
                anyhow::ensure!(m.sessions.iter().any(|s| s["session_id"] == session_id), "Unknown session");
                let idx = m.turns.get(session_id).map(|t| t.len()).unwrap_or(0) as i64;
                m.turns.entry(session_id.to_string()).or_default().push(json!({
                    "turn_id": turn_id, "turn_index": idx, "role": role, "content": content,
                    "agent_id": agent_id, "papers_json": papers_json, "sources_json": sources_json,
                    "web_json": web_json, "created_at": t,
                }));
                if let Some(s) = m.sessions.iter_mut().find(|s| s["session_id"].as_str() == Some(session_id)) {
                    s["updated_at"] = json!(t);
                    s["turn_count"] = json!(s["turn_count"].as_i64().unwrap_or(0) + 1);
                }
            }
        }
        Ok(turn_id)
    }

    pub fn get_sessions(&self, limit: usize) -> Result<Vec<Value>> {
        match self {
            Self::Disk(path) => {
                let conn = labui_core::db::open_readonly(path)?;
                let mut stmt = conn.prepare(
                    "SELECT session_id,title,agent_id,created_at,updated_at,turn_count FROM sessions ORDER BY updated_at DESC LIMIT ?",
                )?;
                let rows = stmt.query_map([limit as i64], |r| {
                    Ok(json!({
                        "session_id": r.get::<_, String>(0)?, "title": r.get::<_, String>(1)?,
                        "agent_id": r.get::<_, String>(2)?, "created_at": r.get::<_, f64>(3)?,
                        "updated_at": r.get::<_, f64>(4)?, "turn_count": r.get::<_, i64>(5)?,
                    }))
                })?;
                Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
            }
            Self::Memory(m) => {
                let m = m.lock().unwrap();
                let mut s = m.sessions.clone();
                s.sort_by(|a, b| b["updated_at"].as_f64().unwrap_or(0.0).partial_cmp(&a["updated_at"].as_f64().unwrap_or(0.0)).unwrap());
                Ok(s.into_iter().take(limit).collect())
            }
        }
    }

    pub fn get_session(&self, session_id: &str) -> Result<Option<Value>> {
        self.session_tail(session_id, None)
    }

    // Keep the context query bounded even for long-running conversations.
    pub fn recent_exchanges(&self, session_id: &str) -> Result<Vec<Value>> {
        let session = self.session_tail(session_id, Some(16))?
            .ok_or_else(|| anyhow::anyhow!("Unknown session"))?;
        Ok(crate::prompt::recent_exchanges(session["turns"].as_array().unwrap()))
    }

    fn session_tail(&self, session_id: &str, limit: Option<usize>) -> Result<Option<Value>> {
        let parse_turn = |t: Value| -> Value {
            let mut t = t;
            for (json_key, out_key) in [("papers_json", "papers"), ("sources_json", "sources"), ("web_json", "web")] {
                let parsed = serde_json::from_str::<Value>(t[json_key].as_str().unwrap_or("[]"))
                    .unwrap_or(json!([]));
                t[out_key] = parsed;
            }
            t
        };
        match self {
            Self::Disk(path) => {
                let conn = labui_core::db::open_readonly(path)?;
                let head: Option<Value> = conn
                    .query_row(
                        "SELECT session_id,title,agent_id,created_at,updated_at,turn_count FROM sessions WHERE session_id=?",
                        [session_id],
                        |r| Ok(json!({
                            "session_id": r.get::<_, String>(0)?, "title": r.get::<_, String>(1)?,
                            "agent_id": r.get::<_, String>(2)?, "created_at": r.get::<_, f64>(3)?,
                            "updated_at": r.get::<_, f64>(4)?, "turn_count": r.get::<_, i64>(5)?,
                        })),
                    )
                    .ok();
                let Some(mut head) = head else { return Ok(None) };
                let mut stmt = conn.prepare(
                    "SELECT turn_id,turn_index,role,content,agent_id,papers_json,sources_json,web_json,created_at FROM turns WHERE session_id=? ORDER BY turn_index DESC LIMIT ?",
                )?;
                let turns: Vec<Value> = stmt
                    .query_map(rusqlite::params![session_id, limit.map_or(-1, |n| n as i64)], |r| {
                        Ok(json!({
                            "turn_id": r.get::<_, String>(0)?, "turn_index": r.get::<_, i64>(1)?,
                            "role": r.get::<_, String>(2)?, "content": r.get::<_, String>(3)?,
                            "agent_id": r.get::<_, Option<String>>(4)?,
                            "papers_json": r.get::<_, String>(5)?, "sources_json": r.get::<_, String>(6)?,
                            "web_json": r.get::<_, String>(7)?, "created_at": r.get::<_, f64>(8)?,
                        }))
                    })?
                    .collect::<std::result::Result<Vec<_>, _>>()?
                    .into_iter().rev()
                    .map(parse_turn)
                    .collect();
                head["turns"] = json!(turns);
                Ok(Some(head))
            }
            Self::Memory(m) => {
                let m = m.lock().unwrap();
                let Some(head) = m.sessions.iter().find(|s| s["session_id"].as_str() == Some(session_id)) else {
                    return Ok(None);
                };
                let mut head = head.clone();
                let turns: Vec<Value> = m
                    .turns
                    .get(session_id)
                    .map(|rows| &rows[rows.len().saturating_sub(limit.unwrap_or(rows.len()))..])
                    .unwrap_or_default()
                    .iter().cloned()
                    .map(parse_turn)
                    .collect();
                head["turns"] = json!(turns);
                Ok(Some(head))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn followups_preserve_source_ids_and_order_across_reopen() {
        for disk in [false,true] {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().join("memory.db");
            let store = SessionStore::new(path.clone(), disk).unwrap();
            let id = store.create_session("study", "chat").unwrap();
            let other = store.create_session("separate", "chat").unwrap();
            for i in 0..10 {
                store.add_turn(&id,"user",&format!("question {i}"),None,&[],&[]).unwrap();
                store.add_turn(&id,"assistant",&format!("answer {i} [1]"),None,
                    &[json!({"n":1,"paper_id":format!("paper-{i}"),"title":"Study","text":"private excerpt"})],
                    &[json!({"snippet":"private web"})]).unwrap();
            }
            store.add_turn(&id,"user","interrupted",None,&[],&[]).unwrap();
            let store = if disk { SessionStore::new(path,true).unwrap() } else { store };
            assert!(store.recent_exchanges(&other).unwrap().is_empty());
            assert!(store.recent_exchanges("missing").is_err());
            let history = store.recent_exchanges(&id).unwrap();
            assert_eq!(history.len(),8);
            assert_eq!(history[0]["content"],"question 6");
            assert!(history[7]["content"].as_str().unwrap().contains("paper-9"));
            let mut messages = crate::prompt::build_messages("Which one?", &[], "chat", &[], None, &[]);
            crate::prompt::include_history(&mut messages, history);
            assert_eq!(messages[0]["role"],"system");
            assert_eq!(messages[8]["role"],"assistant");
            assert!(messages[9]["content"].as_str().unwrap().contains("Which one?"));
            let payload = json!(messages).to_string();
            assert!(!payload.contains("private") && !payload.contains("interrupted"));
            assert_eq!(payload.matches("Which one?").count(),1);
            let saved = store.get_session(&id).unwrap().unwrap();
            assert_eq!(saved["turns"][0]["content"],"question 0");
            assert_eq!(saved["turns"].as_array().unwrap().len(),21);
        }
    }

    #[test]
    fn followup_limits_are_unicode_safe_and_skip_unanswered_questions() {
        let turns = vec![json!({"role":"user","content":"orphan"}),
            json!({"role":"user","content":"Δ".repeat(14000)}),
            json!({"role":"assistant","content":"🌱".repeat(20000)})];
        let history = crate::prompt::recent_exchanges(&turns);
        assert_eq!(history.len(),2);
        assert_eq!(history.iter().map(|m|m["content"].as_str().unwrap().chars().count()).sum::<usize>(),12000);
        assert!(history[0]["content"].as_str().unwrap().starts_with('Δ'));
    }

    #[test]
    fn failed_session_update_rolls_back_the_turn() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("memory.db");
        let sessions = SessionStore::new(path.clone(), true).unwrap();
        let id = sessions.create_session("draft", "chat").unwrap();
        sessions.add_turn(&id, "user", "question", None, &[], &[]).unwrap();
        labui_core::db::open_rw(&path).unwrap().execute_batch(
            "CREATE TRIGGER reject_update BEFORE UPDATE ON sessions BEGIN SELECT RAISE(FAIL, 'fixture'); END;"
        ).unwrap();
        assert!(sessions.add_turn(&id, "assistant", "answer", None, &[], &[]).is_err());
        let saved = sessions.get_session(&id).unwrap().unwrap();
        assert_eq!(saved["turn_count"], 1);
        assert_eq!(saved["turns"].as_array().unwrap().len(), 1);
    }
}
