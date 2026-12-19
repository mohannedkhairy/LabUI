//! Manuscript/submission tracker — port of `jfr/tracker/state_machine.py` and
//! the journal endpoints in `jfr/web/app.py`.

use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::{
    event_date, exists, gen_id, now_iso, open, row_to_json, s, today_iso, LabError, LResult, Paths,
};

pub const VALID_TRANSITIONS: [(&str, &[&str]); 15] = [
    ("drafting", &["internal_review", "withdrawn"]),
    ("internal_review", &["awaiting_supervisor_approval", "drafting", "withdrawn"]),
    ("awaiting_supervisor_approval", &["submitted", "internal_review", "withdrawn"]),
    ("submitted", &["under_review", "rejected_desk", "withdrawn"]),
    (
        "under_review",
        &[
            "revision_requested_minor",
            "revision_requested_major",
            "accepted",
            "rejected_post_review",
            "withdrawn",
        ],
    ),
    ("revision_requested_minor", &["revising", "withdrawn"]),
    ("revision_requested_major", &["revising", "withdrawn"]),
    ("revising", &["resubmitted", "withdrawn"]),
    (
        "resubmitted",
        &["under_review", "accepted", "rejected_post_review", "withdrawn"],
    ),
    ("accepted", &["proofs", "published"]),
    ("proofs", &["published"]),
    ("published", &[]),
    ("rejected_desk", &[]),
    ("rejected_post_review", &[]),
    ("withdrawn", &[]),
];

pub const TERMINAL_STATES: [&str; 4] = [
    "published",
    "rejected_desk",
    "rejected_post_review",
    "withdrawn",
];

pub fn state_label(state: &str) -> &'static str {
    match state {
        "drafting" => "Drafting",
        "internal_review" => "Internal review",
        "awaiting_supervisor_approval" => "Supervisor approval",
        "submitted" => "Submitted",
        "under_review" => "Peer review",
        "revision_requested_minor" => "Minor revisions requested",
        "revision_requested_major" => "Major revisions requested",
        "revising" => "Revising",
        "resubmitted" => "Revision submitted",
        "accepted" => "Accepted",
        "proofs" => "Proofs & production",
        "published" => "Published",
        "rejected_desk" => "Desk rejection",
        "rejected_post_review" => "Rejected after review",
        "withdrawn" => "Withdrawn",
        _ => "Unknown",
    }
}

pub fn allowed_from(state: &str) -> Vec<&'static str> {
    VALID_TRANSITIONS
        .iter()
        .find(|(k, _)| *k == state)
        .map(|(_, v)| v.to_vec())
        .unwrap_or_default()
}

pub fn is_terminal(state: &str) -> bool {
    TERMINAL_STATES.contains(&state)
}

fn require_journal(conn: &Connection, id: &str) -> LResult<Value> {
    crate::require_row(conn, "journal", "id", id, "Journal not found")
}

// ── Journals ────────────────────────────────────────────────────────────────

pub fn list_journals(paths: &Paths) -> LResult<Vec<Value>> {
    let conn = open(paths)?;
    let mut stmt = conn.prepare("SELECT * FROM journal ORDER BY name")?;
    let rows: Vec<Value> = stmt.query_map([], row_to_json)?.collect::<Result<_, _>>()?;
    Ok(rows)
}

pub fn journal_stats(paths: &Paths, journal_id: &str) -> LResult<Value> {
    let conn = open(paths)?;
    let (total, with_abstract, oldest, newest): (i64, Option<i64>, Option<String>, Option<String>) = conn.query_row(
        "SELECT COUNT(*),
                SUM(CASE WHEN abstract != '' AND abstract IS NOT NULL THEN 1 ELSE 0 END),
                MIN(published_date), MAX(published_date)
         FROM corpus_article WHERE journal_id=?",
        [journal_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let mut topics: std::collections::HashMap<String, (i64,usize)> = std::collections::HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT topics_json FROM corpus_article WHERE journal_id=? AND topics_json != '[]' LIMIT 500",
        )?;
        let rows: Vec<String> = stmt
            .query_map([journal_id], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        for raw in rows {
            if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&raw) {
                for t in items {
                    if let Some(name) = t.as_str() {
                        let index=topics.len();
                        topics.entry(name.to_string()).or_insert((0,index)).0 += 1;
                    }
                }
            }
        }
    }
    let mut top: Vec<(String, (i64,usize))> = topics.into_iter().collect();
    top.sort_by(|a, b| b.1.0.cmp(&a.1.0).then(a.1.1.cmp(&b.1.1)));
    top.truncate(10);
    Ok(json!({
        "total": total,
        "with_abstract": with_abstract,
        "oldest": oldest,
        "newest": newest,
        "top_topics": top.into_iter().map(|(t, n)| json!([t, n.0])).collect::<Vec<_>>()
    }))
}

pub fn slug_journal_id(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let out = out.trim_matches('_');
    if out.is_empty() {
        "journal".into()
    } else {
        out.chars().take(48).collect()
    }
}

pub fn add_journal(paths: &Paths, values: &Value) -> LResult<Value> {
    let mut db = open(paths)?;
    let conn = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let name = s(values, "name").trim().to_string();
    if name.is_empty() {
        return Err(LabError::bad("journal name is required"));
    }
    let taken: Vec<String> = {
        let mut stmt = conn.prepare("SELECT id FROM journal UNION SELECT id FROM journal_trash")?;
        let rows: Vec<String> = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<_, _>>()?;
        rows
    };
    let mut jid = crate::opt_s(values, "id").unwrap_or_default();
    if jid.trim().is_empty() {
        jid = slug_journal_id(&name);
    }
    let base = jid.clone();
    let mut n = 2;
    while taken.contains(&jid) {
        jid = format!("{base}_{n}");
        n += 1;
    }
    let publisher = {
        let p = s(values, "publisher").trim().to_string();
        if p.is_empty() { "Unknown".into() } else { p }
    };
    let family = publisher.to_lowercase().split_whitespace().next().unwrap_or("unknown").to_string();
    let meta = values.get("metadata").cloned().unwrap_or_else(|| json!({}));
    conn.execute(
        "INSERT INTO journal
         (id,name,publisher,publisher_family,issn_print,issn_electronic,is_fully_oa,is_hybrid_oa,
          impact_factor,society_affiliation,submission_url,abstract_format,scope_statement,metadata_json)
         VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        rusqlite::params![
            jid,
            name,
            publisher,
            family,
            crate::opt_s(values, "issn_print"),
            crate::opt_s(values, "issn_electronic"),
            values.get("is_fully_oa").and_then(Value::as_bool).unwrap_or(false) as i64,
            values.get("is_hybrid_oa").and_then(Value::as_bool).unwrap_or(false) as i64,
            values.get("impact_factor").and_then(Value::as_f64),
            crate::opt_s(values, "society_affiliation"),
            crate::opt_s(values, "submission_url"),
            crate::opt_s(values, "abstract_format").unwrap_or_else(|| "flat".into()),
            crate::opt_s(values, "scope_statement"),
            serde_json::to_string(&meta)?,
        ],
    )?;
    conn.commit()?;
    Ok(json!({"id": jid, "name": name}))
}

pub fn trashed_journals(paths: &Paths) -> LResult<Vec<Value>> {
    let conn = open(paths)?;
    // Existing libraries may be opened read-only before any migrations.
    if !conn.table_exists(None, "journal_trash")? {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(
        "SELECT j.id,j.name,(SELECT COUNT(*) FROM corpus_article_trash WHERE journal_id=j.id) AS article_count
         FROM journal_trash j ORDER BY j.name,j.id"
    )?;
    let rows = stmt.query_map([], row_to_json)?.collect::<Result<_, _>>()?;
    Ok(rows)
}

fn trash_error(error: rusqlite::Error) -> LabError {
    if error.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) {
        LabError::conflict("Journal or article conflicts with an existing record. No changes were made.")
    } else {
        error.into()
    }
}

pub fn delete_journal(paths: &Paths, journal_id: &str) -> LResult<()> {
    let mut db = open(paths)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    require_journal(&tx, journal_id)?;
    if exists(&tx, "SELECT 1 FROM submission WHERE journal_id=?", &[&journal_id])? {
        return Err(LabError::conflict("A submission references this journal. Its history must be retained."));
    }
    tx.execute("INSERT INTO journal_trash SELECT * FROM journal WHERE id=?", [journal_id]).map_err(trash_error)?;
    tx.execute("INSERT INTO corpus_article_trash SELECT * FROM corpus_article WHERE journal_id=?", [journal_id])?;
    tx.execute("DELETE FROM corpus_article WHERE journal_id=?", [journal_id])?;
    tx.execute("DELETE FROM journal WHERE id=?", [journal_id]).map_err(trash_error)?;
    tx.commit()?;
    Ok(())
}

pub fn restore_journal(paths: &Paths, journal_id: &str) -> LResult<()> {
    let mut db = open(paths)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if tx.execute("INSERT INTO journal SELECT * FROM journal_trash WHERE id=?", [journal_id]).map_err(trash_error)? == 0 {
        return Err(LabError::missing("Journal not found in Trash"));
    }
    tx.execute("INSERT INTO corpus_article SELECT * FROM corpus_article_trash WHERE journal_id=?", [journal_id]).map_err(trash_error)?;
    tx.execute("DELETE FROM corpus_article_trash WHERE journal_id=?", [journal_id])?;
    tx.execute("DELETE FROM journal_trash WHERE id=?", [journal_id])?;
    tx.commit()?;
    Ok(())
}

// ── Manuscripts ─────────────────────────────────────────────────────────────

// A manuscript can have many attempts. Only a published attempt closes the manuscript.
pub const IS_PUBLISHED: &str = "EXISTS (SELECT 1 FROM submission s
    WHERE s.manuscript_id=m.id AND s.current_state='published')";

pub fn list_manuscripts(paths: &Paths) -> LResult<Vec<Value>> {
    let conn = open(paths)?;
    let mut stmt = conn.prepare(&format!("SELECT m.*, {IS_PUBLISHED} AS is_published
        FROM manuscript m ORDER BY m.created_at DESC, m.id"))?;
    let rows: Vec<Value> = stmt.query_map([], row_to_json)?.collect::<Result<_, _>>()?;
    Ok(rows)
}

pub fn get_manuscript(paths: &Paths, id: &str) -> LResult<Value> {
    manuscript_in(&open(paths)?, id)
}

pub fn manuscript_in(conn: &Connection, id: &str) -> LResult<Value> {
    let mut stmt = conn.prepare("SELECT * FROM manuscript WHERE id=?")?;
    let row = stmt
        .query_row([id], row_to_json)
        .optional()?;
    Ok(row.unwrap_or(Value::Null))
}

// The tracker timestamp has second resolution. Hash the whole stored row so
// two edits within one second, including pushes from Writing, cannot collide.
pub fn manuscript_revision(row: &Value) -> String {
    labui_core::content_revision(&row.to_string())
}

fn techniques_json(values: &Value) -> LResult<String> {
    let items = values.get("techniques").cloned().unwrap_or_else(|| json!([]));
    if !items.as_array().is_some_and(|items| items.iter().all(Value::is_string)) {
        return Err(LabError::bad("Techniques must be a list of names"));
    }
    Ok(py_json(&items))
}

/// None indicates a stale editor. Keep figures, abstract format, creation
/// date and links to submissions and writing projects outside the edit set.
pub fn edit_manuscript(paths: &Paths, id: &str, values: &Value) -> LResult<Option<Value>> {
    for key in ["title", "abstract", "principal_claim", "base_revision"] {
        if s(values, key).trim().is_empty() {
            return Err(LabError::bad(format!("Missing {key}")));
        }
    }
    if values.get("techniques").is_none()
        || !matches!(values.get("bibtex_key"), Some(Value::Null | Value::String(_))) {
        return Err(LabError::bad("Include techniques and BibTeX key"));
    }
    let techniques = techniques_json(values)?;
    let mut conn = open(paths)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let current = manuscript_in(&tx, id)?;
    if current.is_null() {
        return Err(LabError::missing("Manuscript not found"));
    }
    if manuscript_revision(&current) != s(values, "base_revision") {
        return Ok(None);
    }
    let details = crate::manuscript_details::parse(values, &current)?;
    tx.execute(
        "UPDATE manuscript SET title=?, abstract=?, principal_claim=?, techniques_json=?,
         authors_json=COALESCE(?,authors_json), corresponding_author=COALESCE(?,corresponding_author),
         target_journal=COALESCE(?,target_journal), file_links_json=COALESCE(?,file_links_json),
         bibtex_key=?, updated_at=? WHERE id=?",
        rusqlite::params![s(values, "title").trim(), s(values, "abstract"),
            s(values, "principal_claim"), techniques,
            details.authors_json, details.corresponding_author, details.target_journal, details.file_links_json,
            crate::opt_s(values, "bibtex_key").filter(|k| !k.trim().is_empty()), now_iso(), id],
    )?;
    let updated = manuscript_in(&tx, id)?;
    tx.commit()?;
    Ok(Some(updated))
}

pub fn create_manuscript(paths: &Paths, values: &Value) -> LResult<Value> {
    let conn = open(paths)?;
    let title = s(values, "title");
    let abstract_text = s(values, "abstract");
    let claim = s(values, "principal_claim");
    if title.trim().is_empty() {
        return Err(LabError::bad("Enter a manuscript title"));
    }
    let techniques = techniques_json(values)?;
    let details = crate::manuscript_details::parse(values, &Value::Null)?;
    let figures = values.get("figures").cloned().unwrap_or_else(|| json!([]));
    // Python's create_manuscript defaults abstract_format to "flat".
    let format = match values.get("abstract_format").and_then(Value::as_str) {
        None | Some("") => "flat",
        Some(f @ ("flat" | "structured_hmf")) => f,
        Some(other) => return Err(LabError::bad(format!("unknown abstract format: {other}"))),
    };
    let custom = s(values, "ms_id").trim();
    let id = if custom.is_empty() {
        gen_id("ms")
    } else {
        if custom.len() > 128 || custom.starts_with('.')
            || !custom.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)) {
            return Err(LabError::bad("Use up to 128 letters, numbers, dots, hyphens or underscores. Start without a dot."));
        }
        if exists(&conn, "SELECT 1 FROM manuscript WHERE id=?", &[&custom])? {
            return Err(LabError::bad("That manuscript ID is already in use"));
        }
        custom.to_string()
    };
    let now = now_iso();
    conn.execute(
        "INSERT INTO manuscript
         (id,title,abstract,abstract_format,principal_claim,techniques_json,figures_json,bibtex_key,created_at,updated_at,
          authors_json,corresponding_author,target_journal,file_links_json)
         VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        rusqlite::params![
            id,
            title,
            abstract_text,
            format,
            claim,
            techniques,
            py_json(&figures),
            crate::opt_s(values, "bibtex_key"),
            now,
            now,
            details.authors_json.as_deref().unwrap_or("[]"),
            details.corresponding_author.unwrap_or_default(),
            details.target_journal.unwrap_or_default(),
            details.file_links_json.as_deref().unwrap_or("[]"),
        ],
    )?;
    Ok(json!({"id": id}))
}

// ── Submissions ─────────────────────────────────────────────────────────────

fn sync_submission_dates(conn: &Connection, sub_id: &str) -> rusqlite::Result<()> {
    let submitted: Option<(Option<String>, String)> = conn
        .query_row(
            "SELECT occurred_on, transitioned_at FROM submission_transition
             WHERE submission_id=? AND to_state='submitted' ORDER BY id LIMIT 1",
            [sub_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    if let Some((occurred, transitioned)) = submitted {
        let value = match occurred {
            Some(d) if d.len() == 7 => d,
            Some(d) if !d.is_empty() => format!("{d}T00:00:00+00:00"),
            _ => transitioned,
        };
        conn.execute(
            "UPDATE submission SET submitted_at=? WHERE id=?",
            rusqlite::params![value, sub_id],
        )?;
    }
    let published: Option<Option<String>> = conn
        .query_row(
            "SELECT occurred_on FROM submission_transition
             WHERE submission_id=? AND to_state='published' ORDER BY id DESC LIMIT 1",
            [sub_id],
            |r| r.get(0),
        )
        .ok();
    if let Some(Some(date)) = published {
        if !date.is_empty() {
            conn.execute(
                "UPDATE submission SET publication_date=? WHERE id=?",
                rusqlite::params![date, sub_id],
            )?;
        }
    }
    Ok(())
}

fn validate_event_dates(events: &[(String, Option<String>)]) -> LResult<()> {
    let mut previous: Option<(&String, &String)> = None;
    for (state, occurred) in events {
        let Some(date) = occurred.as_ref() else { continue };
        if let Some((pstate, pdate)) = previous {
            // Keep the strongest previous lower bound when a partial
            // date overlaps a known day within the same month.
            if date.len() == 7 && pdate.starts_with(date) {
                continue;
            }
            if date < pdate {
                return Err(LabError::bad(format!(
                    "{} ({date}) must be on or after {} ({pdate}). Edit the timeline dates together to correct older records.",
                    state_label(state),
                    state_label(pstate)
                )));
            }
        }
        previous = Some((state, date));
    }
    Ok(())
}

pub fn list_active_submissions(paths: &Paths) -> LResult<Vec<Value>> {
    let conn = open(paths)?;
    let mut stmt = conn.prepare(
        "SELECT s.*, m.title as manuscript_title, j.name as journal_name
         FROM submission s
         JOIN manuscript m ON m.id = s.manuscript_id
         JOIN journal j ON j.id = s.journal_id
         WHERE s.current_state NOT IN ('published','rejected_desk','rejected_post_review','withdrawn')
         ORDER BY s.updated_at ASC",
    )?;
    let rows: Vec<Value> = stmt.query_map([], row_to_json)?.collect::<Result<_, _>>()?;
    Ok(rows)
}

pub fn list_submissions(paths: &Paths) -> LResult<Vec<Value>> {
    let conn = open(paths)?;
    let mut stmt = conn.prepare(
        "SELECT s.*, m.title as manuscript_title, j.name as journal_name
         FROM submission s
         JOIN manuscript m ON m.id = s.manuscript_id
         JOIN journal j ON j.id = s.journal_id
         ORDER BY s.updated_at DESC",
    )?;
    let rows: Vec<Value> = stmt.query_map([], row_to_json)?.collect::<Result<_, _>>()?;
    Ok(rows)
}

const STAGES: [(&str, &str, &[&str]); 10] = [
    ("draft", "Draft", &["drafting"]),
    ("internal", "Internal review", &["internal_review"]),
    ("supervisor", "Supervisor approval", &["awaiting_supervisor_approval"]),
    ("submitted", "Submitted", &["submitted"]),
    ("review", "Peer review", &["under_review"]),
    (
        "revision",
        "Revisions",
        &[
            "revision_requested_minor",
            "revision_requested_major",
            "revising",
        ],
    ),
    ("resubmitted", "Revision submitted", &["resubmitted"]),
    ("accepted", "Accepted", &["accepted"]),
    ("proofs", "Proofs", &["proofs"]),
    ("published", "Published", &["published"]),
];

fn hint(state: &str) -> &'static str {
    match state {
        "drafting" => "Finish the manuscript, figures, and supporting material before internal review.",
        "internal_review" => "Work through internal feedback, then request supervisor approval. Return to drafting if needed.",
        "awaiting_supervisor_approval" => "Once approval is received and journal formatting is complete, record the submission.",
        "submitted" => "Wait for the journal to start peer review or record its editorial decision.",
        "under_review" => "Record the editor’s decision: minor revisions, major revisions, acceptance, or rejection.",
        "revision_requested_minor" => "Add this round’s reviewer comments, then start revising the manuscript.",
        "revision_requested_major" => "Add this round’s reviewer comments, then start revising the manuscript.",
        "revising" => "Make each requested change, write its response, and mark it addressed before resubmitting.",
        "resubmitted" => "Your revision is with the journal. Another peer-review cycle starts a new round.",
        "accepted" => "Record any proof or production work, then save the published paper when it is available.",
        "proofs" => "Check the proofs and publication details. Record the published paper when it is available.",
        "published" => "The published paper and its full review history are saved here.",
        "rejected_desk" => "This journal attempt has ended. Review the feedback and find a next journal for a new attempt.",
        "rejected_post_review" => "This journal attempt has ended. Use the feedback to choose a next journal for a new attempt.",
        "withdrawn" => "This attempt was withdrawn. Its history remains available when you choose a next journal.",
        _ => "",
    }
}

fn action_label(state: &str) -> &'static str {
    match state {
        "internal_review" => "Send for internal review",
        "drafting" => "Return to drafting",
        "awaiting_supervisor_approval" => "Request supervisor approval",
        "submitted" => "Record journal submission",
        "under_review" => "Record peer review started",
        "revision_requested_minor" => "Minor revisions requested",
        "revision_requested_major" => "Major revisions requested",
        "revising" => "Start revisions",
        "resubmitted" => "Record revision submitted",
        "accepted" => "Record acceptance",
        "proofs" => "Start proofs & production",
        "published" => "Record publication",
        "rejected_desk" => "Record desk rejection",
        "rejected_post_review" => "Record rejection",
        "withdrawn" => "Withdraw this attempt",
        _ => "",
    }
}

/// Python `build_workflow`: the visual stage rail, review rounds, and the
/// derived flags the UI relies on.
fn build_workflow(sub: &Value, transitions: &[Value], comments: &[Value]) -> Value {
    let state = s(sub, "current_state").to_string();
    let mut visited: std::collections::HashSet<String> = transitions
        .iter()
        .map(|t| s(t, "to_state").to_string())
        .collect();
    visited.insert(state.clone());
    let current_index = STAGES.iter().position(|(_, _, states)| states.contains(&state.as_str()));
    let stages: Vec<Value> = STAGES
        .iter()
        .enumerate()
        .map(|(i, (key, label, states))| {
            let recorded = states.iter().any(|st| visited.contains(*st));
            let status = if Some(i) == current_index {
                "current"
            } else if recorded {
                "complete"
            } else if current_index.map(|c| i < c).unwrap_or(false) {
                "unrecorded"
            } else {
                "future"
            };
            let dated = transitions
                .iter()
                .rev()
                .find(|t| states.contains(&s(t, "to_state")) && !s(t, "occurred_on").is_empty());
            let date = dated.map(|t| Value::String(s(t, "occurred_on").to_string()))
                .unwrap_or(Value::Null);
            json!({
                "key": key,
                "label": label,
                "status": status,
                "x": 58 + i * 100,
                "lines": label.splitn(2, ' ').collect::<Vec<_>>(),
                "recorded": recorded,
                "date_precision": dated.and_then(|e| e["date_precision"].as_str()),
                "date_estimated": dated.is_some_and(|e| e["date_estimated"] == true),
                "date": date
            })
        })
        .collect();

    let reviewed = transitions.iter().filter(|t| s(t, "to_state") == "under_review").count() as i64;
    let recorded = comments
        .iter()
        .filter_map(|c| c.get("round").and_then(Value::as_i64))
        .max()
        .unwrap_or(0);
    let number = reviewed.max(recorded).max(1);

    let mut round_numbers: Vec<i64> = comments
        .iter()
        .filter_map(|c| c.get("round").and_then(Value::as_i64))
        .collect();
    round_numbers.sort_unstable_by(|a, b| b.cmp(a));
    round_numbers.dedup();
    let rounds: Vec<Value> = round_numbers
        .iter()
        .map(|rn| {
            let items: Vec<Value> = comments
                .iter()
                .filter(|c| c.get("round").and_then(Value::as_i64) == Some(*rn))
                .cloned()
                .collect();
            let addressed = items
                .iter()
                .filter(|c| c.get("is_addressed").and_then(Value::as_i64).unwrap_or(0) != 0
                    && !s(c, "response_text").trim().is_empty())
                .count();
            json!({"number": rn, "comments": items, "total": items.len(), "addressed": addressed})
        })
        .collect();
    let current = rounds
        .iter()
        .find(|r| r.get("number").and_then(Value::as_i64) == Some(number))
        .cloned()
        .unwrap_or_else(|| json!({"total": 0, "addressed": 0}));
    let total = current.get("total").and_then(Value::as_i64).unwrap_or(0);
    let addressed = current.get("addressed").and_then(Value::as_i64).unwrap_or(0);

    let mut cycle = 0;
    let timeline: Vec<Value> = transitions
        .iter()
        .map(|t| {
            let to_state = s(t, "to_state");
            if to_state == "under_review" {
                cycle += 1;
            }
            let mut item = t.clone();
            if let Some(obj) = item.as_object_mut() {
                obj.insert("label".into(), json!(state_label(to_state)));
                obj.insert(
                    "round".into(),
                    if [
                        "under_review",
                        "revision_requested_minor",
                        "revision_requested_major",
                        "revising",
                        "resubmitted",
                    ]
                    .contains(&to_state)
                    {
                        json!(cycle.max(1))
                    } else {
                        Value::Null
                    },
                );
            }
            item
        })
        .collect();

    let days = transitions
        .last()
        .map(|t| {
            let entered = if !s(t, "occurred_on").is_empty() {
                s(t, "occurred_on").to_string()
            } else {
                s(t, "transitioned_at").chars().take(10).collect()
            };
            days_between(&entered, &today_iso()).max(0)
        })
        .unwrap_or(0);
    let last = transitions.last();
    let submitted = transitions.iter().find(|t| s(t, "to_state") == "submitted");
    let started_on = transitions
        .first()
        .map(|t| t.get("occurred_on").cloned().unwrap_or(Value::Null))
        .unwrap_or(Value::Null);
    json!({
        "label": state_label(&state),
        "hint": hint(&state),
        "stages": stages,
        "timeline": timeline,
        "round": number,
        "rounds": rounds,
        "total": total,
        "addressed": addressed,
        "pending": total - addressed,
        "response_percent": if total > 0 { (100 * addressed + total / 2) / total } else { 0 },
        "days_in_stage": days,
        "can_resubmit": total - addressed == 0,
        "stage_date_known": last.map(|t| !s(t, "occurred_on").is_empty()).unwrap_or(false),
        "started_on": started_on,
        "started_on_precision": transitions.first().and_then(|e| e["date_precision"].as_str()),
        "submitted_on_precision": submitted.and_then(|e| e["date_precision"].as_str()),
        "started_on_estimated": transitions.first().is_some_and(|e| e["date_estimated"] == true),
        "submitted_on": submitted.and_then(|e| e["occurred_on"].as_str()),
        "submitted_on_estimated": submitted.is_some_and(|e| e["date_estimated"] == true),
        "approximate_stage": last.is_some_and(|e| e["date_estimated"] == true || s(e,"occurred_on").len() == 7),
        "can_publish": matches!(state.as_str(), "accepted" | "proofs" | "published"),
        "closed": is_terminal(&state)
    })
}

pub fn get_submission(paths: &Paths, sub_id: &str) -> LResult<Value> {
    submission_in(&open(paths)?, sub_id)
}

fn submission_in(conn: &Connection, sub_id: &str) -> LResult<Value> {
    let mut sub = crate::require_row(conn, "submission", "id", sub_id, "Submission not found")?;
    let mut transitions: Vec<Value> = {
        let mut stmt = conn
            .prepare("SELECT * FROM submission_transition WHERE submission_id=? ORDER BY id")?;
        let rows: Vec<Value> = stmt
            .query_map([sub_id], row_to_json)?
            .collect::<Result<_, _>>()?;
        rows
    };
    let comments: Vec<Value> = {
        let mut stmt = conn.prepare(
            "SELECT * FROM reviewer_comment WHERE submission_id=? ORDER BY round, reviewer_number,id",
        )?;
        let rows: Vec<Value> = stmt
            .query_map([sub_id], row_to_json)?
            .collect::<Result<_, _>>()?;
        rows
    };
    let has_corrections: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='submission_correction')",
        [],
        |r| r.get(0),
    )?;
    let corrections: Vec<Value> = if has_corrections {
        let mut stmt = conn.prepare(
            "SELECT * FROM submission_correction WHERE submission_id=? ORDER BY id",
        )?;
        let rows: Vec<Value> = stmt
            .query_map([sub_id], row_to_json)?
            .collect::<Result<_, _>>()?;
        rows
    } else {
        Vec::new()
    };
    if !sub.get("manuscript_number").is_some_and(Value::is_string) {
        sub["manuscript_number"] = json!("");
    }
    if !sub.get("revision_suffix").is_some_and(Value::is_string) {
        sub["revision_suffix"] = json!("");
    }
    for event in &mut transitions {
        event["date_estimated"] = json!(event["date_estimated"] == 1);
        event["date_precision"] = match s(event, "occurred_on").len() {
            7 => json!("month"), 10 => json!("day"), _ => Value::Null,
        };
    }
    sub["transitions"] = Value::Array(transitions.clone());
    sub["corrections"] = Value::Array(corrections);
    sub["reviewer_comments"] = Value::Array(comments.clone());
    sub["workflow"] = build_workflow(&sub.clone(), &transitions, &comments);
    Ok(sub)
}

fn transition_actions(state: &str) -> Vec<Value> {
    allowed_from(state)
        .into_iter()
        .map(|to| json!({"to_state": to, "label": action_label(to), "danger": to == "withdrawn" || to.starts_with("rejected")}))
        .collect()
}

/// Kept for the UI: allowed transitions plus their human labels.
pub fn submission_actions(paths: &Paths, sub_id: &str) -> LResult<Value> {
    let sub = get_submission(paths, sub_id)?;
    let state = s(&sub, "current_state").to_string();
    Ok(json!({
        "state": state,
        "label": state_label(&state),
        "actions": transition_actions(&state)
    }))
}

fn days_between(a: &str, b: &str) -> i64 {
    fn to_days(text: &str) -> Option<i64> {
        let full;
        let s: &str = if text.len() == 7 {
            full = format!("{text}-01");
            &full
        } else {
            text
        };
        let y: i64 = s.get(0..4)?.parse().ok()?;
        let m: i64 = s.get(5..7)?.parse().ok()?;
        let d: i64 = s.get(8..10)?.parse().ok()?;
        let y = if m <= 2 { y - 1 } else { y };
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = y - era * 400;
        let mp = if m > 2 { m - 3 } else { m + 9 };
        let doy = (153 * mp + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        Some(era * 146_097 + doe - 719_468)
    }
    match (to_days(a), to_days(b)) {
        (Some(x), Some(y)) => y - x,
        _ => 0,
    }
}

fn attempt_field(value: Option<&str>, label: &str, limit: usize) -> LResult<String> {
    let text = value.unwrap_or("").trim();
    if text.chars().count() > limit {
        return Err(LabError::bad(format!("{label} must be {limit} characters or fewer.")));
    }
    if text.chars().any(|c| (c as u32) < 32 || c as u32 == 127) {
        return Err(LabError::bad(format!("{label} cannot contain control characters.")));
    }
    Ok(text.to_string())
}

fn rejection_reason<'a>(state: &str, values: &'a Value) -> LResult<Option<&'a str>> {
    let code = match values.get("rejection_reason") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(v)) if v.trim().is_empty() => return Ok(None),
        Some(Value::String(v)) => v.trim(),
        _ => return Err(LabError::bad("Invalid rejection reason.")),
    };
    let valid = match state {
        "rejected_desk" => ["scope_mismatch","novelty","format","completeness","ethics","other"].contains(&code),
        "rejected_post_review" => ["methods","analysis","evidence","novelty","presentation","ethics","other"].contains(&code),
        _ => false,
    };
    if !valid {
        return Err(LabError::bad("Choose a valid rejection reason for this outcome."));
    }
    Ok(Some(code))
}

pub fn create_submission(paths: &Paths, values: &Value) -> LResult<Value> {
    let mut db = open(paths)?;
    let conn = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let manuscript_id = s(values, "manuscript_id").to_string();
    let journal_id = s(values, "journal_id").to_string();
    let manuscript_number = attempt_field(values.get("manuscript_number").and_then(Value::as_str), "Journal manuscript number", 128)?;
    let revision_suffix = attempt_field(values.get("revision_suffix").and_then(Value::as_str), "Revision suffix", 32)?;
    let initial = {
        let st = s(values, "initial_state");
        if st.is_empty() { "drafting".to_string() } else { st.to_string() }
    };
    let occurred = event_date(values.get("occurred_on"))?;
    if VALID_TRANSITIONS.iter().all(|(k, _)| *k != initial.as_str()) || initial == "published" {
        return Err(LabError::bad(
            "Start at a valid workflow stage; publication needs its own record.",
        ));
    }
    if !exists(&conn, "SELECT 1 FROM manuscript WHERE id=?", &[&manuscript_id])? {
        return Err(LabError::missing("Manuscript not found"));
    }
    let journal = require_journal(&conn, &journal_id)?;
    if serde_json::from_str::<Value>(s(&journal, "metadata_json"))?["active"] == false {
        return Err(LabError::bad("Choose an active journal for a new submission."));
    }
    let states: Vec<String> = {
        let mut stmt = conn.prepare("SELECT current_state FROM submission WHERE manuscript_id=?")?;
        let rows: Vec<String> = stmt.query_map([&manuscript_id], |r| r.get(0))?.collect::<Result<_, _>>()?;
        rows
    };
    if states.iter().any(|s| s == "published") {
        return Err(LabError::bad(
            "This manuscript is already published. Create a new manuscript for a new project.",
        ));
    }
    if states.iter().any(|s| !is_terminal(s)) {
        return Err(LabError::bad(
            "This manuscript already has an active submission. Open its timeline or close that attempt first.",
        ));
    }
    let sub_id = gen_id("sub");
    let now = now_iso();
    conn.execute(
        "INSERT INTO submission (id,manuscript_id,journal_id,current_state,manuscript_number,revision_suffix,created_at,updated_at)
         VALUES (?,?,?,?,?,?,?,?)",
        rusqlite::params![sub_id, manuscript_id, journal_id, initial, manuscript_number, revision_suffix, now, now],
    )?;
    conn.execute(
        "INSERT INTO submission_transition (submission_id,from_state,to_state,transitioned_at,occurred_on,date_estimated,rejection_reason)
         VALUES (?,?,?,?,?,?,?)",
        rusqlite::params![sub_id, Option::<String>::None, initial, now, occurred,
            occurred.is_some() && values["date_estimated"] == true, rejection_reason(&initial, values)?],
    )?;
    sync_submission_dates(&conn, &sub_id)?;
    conn.commit()?;
    Ok(json!({"id": sub_id}))
}

pub fn transition_submission(paths: &Paths, sub_id: &str, values: &Value) -> LResult<Value> {
    let mut db = open(paths)?;
    let conn = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    transition_in(&conn, sub_id, values)?;
    conn.commit()?;
    get_submission(paths, sub_id)
}

fn transition_in(conn: &Connection, sub_id: &str, values: &Value) -> LResult<()> {
    let row = crate::require_row(conn, "submission", "id", sub_id, "Submission not found")?;
    let from_state = s(&row, "current_state").to_string();
    let to_state = s(values, "to_state").to_string();
    if is_terminal(&from_state) {
        return Err(LabError::bad(format!(
            "Cannot transition from terminal state '{from_state}'"
        )));
    }
    let allowed = allowed_from(&from_state);
    if !allowed.contains(&to_state.as_str()) {
        let allowed_repr = allowed
            .iter()
            .map(|a| format!("'{a}'"))
            .collect::<Vec<_>>()
            .join(", ");
        return Err(LabError::bad(format!(
            "Invalid transition '{from_state}' → '{to_state}'. Allowed: [{allowed_repr}]"
        )));
    }
    if to_state == "resubmitted" {
        let full = submission_in(conn, sub_id)?;
        let pending = full
            .get("workflow")
            .and_then(|w| w.get("pending"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let round = full
            .get("workflow")
            .and_then(|w| w.get("round"))
            .and_then(Value::as_i64)
            .unwrap_or(1);
        if pending > 0 {
            return Err(LabError::bad(format!(
                "Address all {pending} remaining reviewer comment(s) in round {round} before resubmitting."
            )));
        }
    }
    if to_state == "published" {
        let has_date = !s(&row, "publication_date").is_empty();
        let has_ref = [s(&row, "publication_doi"), s(&row, "publication_url"), s(&row, "publication_pdf")]
            .iter()
            .any(|v| !v.is_empty());
        if !has_date || !has_ref {
            return Err(LabError::bad(
                "Use Record publication to add the publication date and a DOI, link, or final PDF.",
            ));
        }
    }
    let occurred = if to_state == "published" {
        let date = s(&row, "publication_date").to_string();
        if date.is_empty() {
            None
        } else {
            Some(date)
        }
    } else {
        event_date(values.get("occurred_on"))?
    };
    let mut events: Vec<(String, Option<String>)> = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT to_state,occurred_on FROM submission_transition WHERE submission_id=? ORDER BY id",
        )?;
        let rows = stmt.query_map([sub_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        })?;
        for row in rows {
            events.push(row?);
        }
    }
    events.push((to_state.clone(), occurred.clone()));
    validate_event_dates(&events)?;
    let now = now_iso();
    let changed = conn.execute(
        "UPDATE submission SET current_state=?, updated_at=? WHERE id=? AND current_state=?",
        rusqlite::params![to_state, now, sub_id, from_state],
    )?;
    if changed == 0 {
        return Err(LabError::bad(
            "This submission changed in another window. Refresh its timeline and try again.",
        ));
    }
    conn.execute(
        "INSERT INTO submission_transition (submission_id,from_state,to_state,transitioned_at,notes,occurred_on,date_estimated,rejection_reason)
         VALUES (?,?,?,?,?,?,?,?)",
        rusqlite::params![
            sub_id,
            from_state,
            to_state,
            now,
            crate::opt_s(values, "notes"),
            occurred,
            to_state != "published" && occurred.is_some() && values["date_estimated"] == true,
            rejection_reason(&to_state, values)?
        ],
    )?;
    sync_submission_dates(conn, sub_id)?;
    Ok(())
}

/// Journal manuscript number and revision suffix are stored per attempt.
pub fn update_submission_identifiers(paths: &Paths, sub_id: &str, values: &Value) -> LResult<Value> {
    let conn = open(paths)?;
    let row = crate::require_row(&conn, "submission", "id", sub_id, "Submission not found")?;
    let pick = |key: &str, label: &str, limit: usize| -> LResult<String> {
        match values.get(key) {
            None | Some(Value::Null) => Ok(s(&row, key).to_string()),
            Some(Value::String(text)) => attempt_field(Some(text), label, limit),
            Some(_) => Err(LabError::bad(format!("{label} must be text."))),
        }
    };
    let number = pick("manuscript_number", "Journal manuscript number", 128)?;
    let suffix = pick("revision_suffix", "Revision suffix", 32)?;
    conn.execute(
        "UPDATE submission SET manuscript_number=?, revision_suffix=?, updated_at=? WHERE id=?",
        rusqlite::params![number, suffix, now_iso(), sub_id],
    )?;
    drop(conn);
    get_submission(paths, sub_id)
}

/// Correct the latest transition state with an audit note; prior states stay
/// visible through the submission_correction trail.
pub fn correct_last_transition(paths: &Paths, sub_id: &str, values: &Value) -> LResult<Value> {
    let new_state = s(values, "to_state").to_string();
    let note = values.get("audit_note").and_then(Value::as_str).unwrap_or("").trim();
    if note.is_empty() {
        return Err(LabError::bad("An audit note is required to correct the last transition."));
    }
    if note.chars().count() > 2000 {
        return Err(LabError::bad("The audit note must be 2000 characters or fewer."));
    }
    if note.chars().any(|c| ((c as u32) < 32 && c != '\n' && c != '\t') || c as u32 == 127) {
        return Err(LabError::bad("The audit note contains an unsupported control character."));
    }
    let mut conn = open(paths)?;
    let row = crate::require_row(&conn, "submission", "id", sub_id, "Submission not found")?;
    let current_state = s(&row, "current_state").to_string();
    let events: Vec<Value> = {
        let mut stmt = conn.prepare("SELECT * FROM submission_transition WHERE submission_id=? ORDER BY id")?;
        let rows = stmt.query_map([sub_id], row_to_json)?.collect::<Result<Vec<_>, _>>()?;
        rows
    };
    let last = events
        .last()
        .ok_or_else(|| LabError::bad("This submission has no transition to correct."))?;
    if current_state != s(last, "to_state") {
        return Err(LabError::bad(
            "Only the latest transition can be corrected; refresh the submission and try again.",
        ));
    }
    if s(last, "to_state") == "published" || current_state == "published" {
        return Err(LabError::bad(
            "Published records cannot be corrected here; update the publication record instead.",
        ));
    }
    if new_state == s(last, "to_state") {
        return Err(LabError::bad("Choose a different state for the corrected transition."));
    }
    if new_state == "published" {
        return Err(LabError::bad("Use Record publication to record a published paper."));
    }
    if VALID_TRANSITIONS.iter().all(|(k, _)| *k != new_state.as_str()) {
        return Err(LabError::bad("Choose a valid workflow stage."));
    }
    let from_state = last["from_state"].as_str().map(str::to_string);
    if events.len() > 1 && s(&events[events.len() - 2], "to_state") != from_state.as_deref().unwrap_or("") {
        return Err(LabError::bad("The transition history is inconsistent; no correction was saved."));
    }
    if let Some(from) = &from_state {
        if !allowed_from(from).contains(&new_state.as_str()) {
            return Err(LabError::bad(format!(
                "The last transition cannot be corrected from '{from}' to '{new_state}'."
            )));
        }
    }
    if new_state == "resubmitted" {
        let full = get_submission(paths, sub_id)?;
        let pending = full["workflow"]["pending"].as_i64().unwrap_or(0);
        let round = full["workflow"]["round"].as_i64().unwrap_or(1);
        if pending > 0 {
            return Err(LabError::bad(format!(
                "Address all {pending} remaining reviewer comment(s) in round {round} before resubmitting."
            )));
        }
    }
    let flat: Vec<(String, Option<String>)> = events
        .iter()
        .map(|e| (s(e, "to_state").to_string(), e["occurred_on"].as_str().map(str::to_string)))
        .collect();
    validate_event_dates(&flat)?;
    let last_id = last["id"].as_i64().unwrap_or(0);
    let old_state = s(last, "to_state").to_string();
    let now = now_iso();
    let tx = conn.transaction()?;
    tx.execute(
        "UPDATE submission_transition SET to_state=?,rejection_reason=NULL WHERE id=? AND submission_id=?",
        rusqlite::params![new_state, last_id, sub_id],
    )?;
    tx.execute(
        "UPDATE submission SET current_state=?, updated_at=? WHERE id=?",
        rusqlite::params![new_state, now, sub_id],
    )?;
    tx.execute(
        "INSERT INTO submission_correction (submission_id,transition_id,previous_to_state,corrected_to_state,audit_note,corrected_at)
         VALUES (?,?,?,?,?,?)",
        rusqlite::params![sub_id, last_id, old_state, new_state, note, now],
    )?;
    let has_submitted = exists(
        &tx,
        "SELECT 1 FROM submission_transition WHERE submission_id=? AND to_state='submitted' LIMIT 1",
        &[&sub_id],
    )?;
    if has_submitted {
        sync_submission_dates(&tx, sub_id)?;
    } else {
        tx.execute("UPDATE submission SET submitted_at=NULL WHERE id=?", [sub_id])?;
    }
    tx.commit()?;
    drop(conn);
    get_submission(paths, sub_id)
}

/// Publication recording (date + DOI/link/PDF-reference), as used by Accepted →
/// Published in the Python UI.
pub fn record_publication(paths: &Paths, sub_id: &str, values: &Value) -> LResult<Value> {
    record_publication_inner(paths, sub_id, values, None)
}

/// Only the upload handler may supply a storage path; JSON callers cannot
/// attach an arbitrary local file by passing additional fields.
pub fn record_publication_pdf(paths: &Paths, sub_id: &str, values: &Value, relative: &str, name: &str) -> LResult<Value> {
    record_publication_inner(paths, sub_id, values, Some((relative, name)))
}

fn record_publication_inner(paths: &Paths, sub_id: &str, values: &Value, pdf: Option<(&str, &str)>) -> LResult<Value> {
    let mut db = open(paths)?;
    let conn = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let row = crate::require_row(&conn, "submission", "id", sub_id, "Submission not found")?;
    let state = s(&row, "current_state");
    if !["accepted", "proofs", "published"].contains(&state) {
        return Err(LabError::bad(
            "Record the journal acceptance before adding the published paper.",
        ));
    }
    let date = crate::day(values.get("publication_date"), "Publication date", true)?
        .ok_or_else(|| LabError::bad("Enter a valid publication date."))?;
    let mut doi = s(values, "doi").trim().to_string();
    for prefix in ["https://doi.org/", "http://doi.org/", "https://dx.doi.org/", "http://dx.doi.org/"] {
        if let Some(rest) = doi.strip_prefix(prefix) {
            doi = rest.to_string();
            break;
        }
    }
    if !doi.is_empty() && (doi.len() > 512 || !valid_doi(&doi)) {
        return Err(LabError::bad(
            "Enter a DOI such as 10.1234/example, or leave it blank.",
        ));
    }
    let url = s(values, "url").trim().to_string();
    if !url.is_empty() {
        let invalid = url.len() > 2048
            || !crate::equipment::valid_http_url(&url)
            || url.chars().any(|c| c.is_whitespace() || (c as u32) < 32);
        if invalid {
            return Err(LabError::bad(
                "The publication link must be an http:// or https:// address without embedded credentials.",
            ));
        }
    }
    let has_pdf = pdf.is_some() || !s(&row, "publication_pdf").is_empty();
    if doi.is_empty() && url.is_empty() && !has_pdf {
        return Err(LabError::bad(
            "Add a DOI, publication link, or final PDF so the published paper can be found.",
        ));
    }
    let now = now_iso();
    conn.execute(
        "UPDATE submission SET publication_date=?, publication_doi=?, publication_url=?,
         publication_pdf=COALESCE(?,publication_pdf),publication_pdf_name=COALESCE(?,publication_pdf_name),updated_at=? WHERE id=?",
        rusqlite::params![
            date,
            doi,
            url,
            pdf.map(|p| p.0),
            pdf.map(|p| p.1),
            now,
            sub_id
        ],
    )?;
    if state != "published" {
        transition_in(
            &conn,
            sub_id,
            &json!({"to_state": "published", "notes": crate::opt_s(values, "notes")}),
        )?;
    } else {
        // Already published: correct the recorded publication date.
        let published_id: Option<i64> = conn
            .query_row(
                "SELECT id FROM submission_transition WHERE submission_id=? AND to_state='published' ORDER BY id DESC LIMIT 1",
                [sub_id],
                |r| r.get(0),
            )
            .ok();
        if let Some(pid) = published_id {
            let mut dates = std::collections::HashMap::new();
            dates.insert(pid, Some(date));
            update_timeline_dates(&conn, sub_id, &dates)?;
        }
    }
    conn.commit()?;
    get_submission(paths, sub_id)
}

/// Python `update_timeline_dates`: edit actual event dates atomically.
pub fn update_timeline_dates(
    conn: &Connection,
    sub_id: &str,
    dates: &std::collections::HashMap<i64, Option<String>>,
) -> LResult<()> {
    edit_dates(conn, sub_id, dates, &Default::default())
}

fn edit_dates(
    conn: &Connection,
    sub_id: &str,
    dates: &std::collections::HashMap<i64, Option<String>>,
    estimates: &std::collections::HashMap<i64, bool>,
) -> LResult<()> {
    let mut events: Vec<Value> = {
        let mut stmt =
            conn.prepare("SELECT * FROM submission_transition WHERE submission_id=? ORDER BY id")?;
        let rows: Vec<Value> = stmt
            .query_map([sub_id], row_to_json)?
            .collect::<Result<_, _>>()?;
        rows
    };
    if events.is_empty() && !exists(conn, "SELECT 1 FROM submission WHERE id=?", &[&sub_id])? {
        return Err(LabError::missing("Submission not found"));
    }
    let ids: std::collections::HashSet<i64> = events
        .iter()
        .filter_map(|e| e.get("id").and_then(Value::as_i64))
        .collect();
    if dates.keys().any(|k| !ids.contains(k)) {
        return Err(LabError::bad("Timeline event not found in this submission"));
    }
    for event in events.iter_mut() {
        let id = event.get("id").and_then(Value::as_i64).unwrap_or(0);
        if let Some(new_date) = dates.get(&id) {
            let parsed = event_date(new_date.as_ref().map(|d| json!(d)).as_ref())?;
            if s(event, "to_state") == "published" && parsed.is_none() {
                return Err(LabError::bad(
                    "A published paper needs its publication date. Enter the correct date instead of clearing it.",
                ));
            }
            let estimate = parsed.is_some() && estimates.get(&id).copied().unwrap_or(event["date_estimated"] == 1);
            if s(event,"to_state") == "published" && (estimate || parsed.as_ref().is_some_and(|d| d.len() == 7)) {
                return Err(LabError::bad("Enter the full publication date."));
            }
            event["date_estimated"] = json!(estimate);
            event["occurred_on"] = parsed.map(Value::String).unwrap_or(Value::Null);
        }
    }
    let flat: Vec<(String, Option<String>)> = events
        .iter()
        .map(|e| {
            (
                s(e, "to_state").to_string(),
                e.get("occurred_on")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            )
        })
        .collect();
    validate_event_dates(&flat)?;
    for event in &events {
        let id = event.get("id").and_then(Value::as_i64).unwrap_or(0);
        if dates.contains_key(&id) {
            conn.execute(
                "UPDATE submission_transition SET occurred_on=?,date_estimated=? WHERE id=? AND submission_id=?",
                rusqlite::params![
                    event.get("occurred_on").and_then(Value::as_str),
                    event["date_estimated"] == true,
                    id,
                    sub_id
                ],
            )?;
        }
    }
    sync_submission_dates(conn, sub_id)?;
    conn.execute(
        "UPDATE submission SET updated_at=? WHERE id=?",
        rusqlite::params![now_iso(), sub_id],
    )?;
    Ok(())
}

pub fn patch_timeline(paths: &Paths, sub_id: &str, values: &Value) -> LResult<Value> {
    let mut db = open(paths)?;
    let conn = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let list = values
        .get("dates")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut dates = std::collections::HashMap::new();
    let mut estimates = std::collections::HashMap::new();
    for item in list {
        let Some(id) = item.get("transition_id").and_then(Value::as_i64) else {
            return Err(LabError::bad("Provide each timeline event once."));
        };
        if dates.contains_key(&id) {
            return Err(LabError::bad("Provide each timeline event once."));
        }
        if let Some(value) = item.get("date_estimated") {
            estimates.insert(id, value.as_bool().ok_or_else(|| LabError::bad("Invalid estimate flag."))?);
        }
        if !matches!(item.get("occurred_on"), Some(Value::Null | Value::String(_))) {
            return Err(LabError::bad("Enter a date or leave it blank."));
        }
        let occurred = item
            .get("occurred_on")
            .and_then(Value::as_str)
            .map(str::to_string);
        dates.insert(id, occurred);
    }
    edit_dates(&conn, sub_id, &dates, &estimates)?;
    conn.commit()?;
    get_submission(paths, sub_id)
}

// ── Reviewer comments ───────────────────────────────────────────────────────

pub fn add_reviewer_comment(
    paths: &Paths,
    sub_id: &str,
    reviewer_number: i64,
    comment_text: &str,
    round: i64,
    received_at: Option<&str>,
) -> LResult<Value> {
    let conn = open(paths)?;
    if !exists(&conn, "SELECT 1 FROM submission WHERE id=?", &[&sub_id])? {
        return Err(LabError::missing("Submission not found"));
    }
    let sub = get_submission(paths, sub_id)?;
    let max_round = sub
        .get("workflow")
        .and_then(|w| w.get("round"))
        .and_then(Value::as_i64)
        .unwrap_or(1);
    if round < 1 || round > max_round || reviewer_number < 1 || comment_text.trim().is_empty() {
        return Err(LabError::bad(
            "Use an existing review round, a positive reviewer number, and a nonempty comment.",
        ));
    }
    conn.execute(
        "INSERT INTO reviewer_comment (submission_id,round,reviewer_number,comment_text,received_at)
         VALUES (?,?,?,?,?)",
        rusqlite::params![
            sub_id,
            round,
            reviewer_number,
            comment_text,
            received_at.map(str::to_string).unwrap_or_else(now_iso)
        ],
    )?;
    let id = conn.last_insert_rowid();
    let mut stmt = conn.prepare("SELECT * FROM reviewer_comment WHERE id=?")?;
    let row = stmt.query_row([id], row_to_json)?;
    Ok(row)
}

pub fn update_reviewer_comment(
    paths: &Paths,
    sub_id: &str,
    comment_id: i64,
    values: &Value,
) -> LResult<Value> {
    let conn = open(paths)?;
    let original: Option<Value> = {
        let mut stmt = conn.prepare("SELECT * FROM reviewer_comment WHERE id=?")?;
        let row = stmt.query_row([comment_id], row_to_json).optional()?;
        row
    };
    let Some(original) = original else {
        return Err(LabError::missing("Reviewer comment not found in this submission"));
    };
    if s(&original, "submission_id") != sub_id {
        return Err(LabError::missing("Reviewer comment not found in this submission"));
    }
    let sub = get_submission(paths, sub_id)?;
    let max_round = sub
        .get("workflow")
        .and_then(|w| w.get("round"))
        .and_then(Value::as_i64)
        .unwrap_or(1);
    let mut fields: Vec<String> = Vec::new();
    let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
    if let Some(round) = values.get("round").and_then(Value::as_i64) {
        if !(1..=max_round).contains(&round) {
            return Err(LabError::bad("Choose an existing review round."));
        }
        fields.push("round=?".into());
        params.push(Box::new(round));
    }
    if let Some(n) = values.get("reviewer_number").and_then(Value::as_i64) {
        if n < 1 {
            return Err(LabError::bad("Reviewer number must be at least 1."));
        }
        fields.push("reviewer_number=?".into());
        params.push(Box::new(n));
    }
    if let Some(text) = values.get("comment_text").and_then(Value::as_str) {
        if text.trim().is_empty() {
            return Err(LabError::bad("Reviewer comment cannot be empty."));
        }
        fields.push("comment_text=?".into());
        params.push(Box::new(text.to_string()));
    }
    if let Some(text) = values.get("response_text").and_then(Value::as_str) {
        fields.push("response_text=?".into());
        params.push(Box::new(text.to_string()));
    }
    if let Some(text) = values.get("received_at").and_then(Value::as_str) {
        fields.push("received_at=?".into());
        params.push(Box::new(text.to_string()));
    }
    let addressed = values
        .get("is_addressed")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| original.get("is_addressed").and_then(Value::as_i64).unwrap_or(0) != 0);
    let response = values
        .get("response_text")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| original.get("response_text").and_then(Value::as_str).map(str::to_string));
    if addressed && response.as_deref().map(str::trim).unwrap_or("").is_empty() {
        return Err(LabError::bad(
            "Write a response before marking this comment addressed.",
        ));
    }
    if values.get("is_addressed").is_some() {
        fields.push("is_addressed=?".into());
        params.push(Box::new(if addressed { 1i64 } else { 0 }));
    }
    if !fields.is_empty() {
        params.push(Box::new(comment_id));
        conn.execute(
            &format!(
                "UPDATE reviewer_comment SET {} WHERE id=?",
                fields.join(",")
            ),
            rusqlite::params_from_iter(params.iter().map(|b| b.as_ref())),
        )?;
    }
    let mut stmt = conn.prepare("SELECT * FROM reviewer_comment WHERE id=?")?;
    let row = stmt.query_row([comment_id], row_to_json)?;
    Ok(row)
}

pub fn list_publications(paths: &Paths) -> LResult<Vec<Value>> {
    let conn = open(paths)?;
    let mut stmt = conn.prepare(
        "SELECT s.*, m.title AS manuscript_title, j.name AS journal_name
         FROM submission s JOIN manuscript m ON m.id=s.manuscript_id JOIN journal j ON j.id=s.journal_id
         WHERE s.current_state='published' ORDER BY s.publication_date DESC,s.updated_at DESC",
    )?;
    let rows: Vec<Value> = stmt.query_map([], row_to_json)?.collect::<Result<_, _>>()?;
    Ok(rows)
}

/// Python `json.dumps` default formatting (`, ` and `: `), used for columns
/// that are compared byte-for-byte with the Python engine.
fn py_json(value: &Value) -> String {
    crate::py_json(value)
}

fn valid_doi(doi: &str) -> bool {
    let rest = match doi.strip_prefix("10.") {
        Some(r) => r,
        None => return false,
    };
    let Some((registrant, suffix)) = rest.split_once('/') else {
        return false;
    };
    (4..=9).contains(&registrant.len())
        && registrant.chars().all(|c| c.is_ascii_digit())
        && !suffix.is_empty()
        && !suffix.chars().any(char::is_whitespace)
}

/// Create or update a manuscript record (used by writing → JFR push and the
/// manuscript API). Returns `(id, created)`.
pub fn upsert_manuscript(
    paths: &Paths,
    title: &str,
    abstract_md: &str,
    principal_claim: &str,
    techniques: &[String],
    bibtex_key: Option<&str>,
    ms_id: Option<&str>,
) -> LResult<(String, bool)> {
    let conn = open(paths)?;
    upsert_manuscript_in(&conn, title, abstract_md, principal_claim, techniques, bibtex_key, ms_id)
}

pub fn upsert_manuscript_in(
    conn: &rusqlite::Connection,
    title: &str,
    abstract_md: &str,
    principal_claim: &str,
    techniques: &[String],
    bibtex_key: Option<&str>,
    ms_id: Option<&str>,
) -> LResult<(String, bool)> {
    let now = now_iso();
    if let Some(id) = ms_id.filter(|m| !m.is_empty()) {
        if exists(&conn, "SELECT 1 FROM manuscript WHERE id=?", &[&id])? {
            conn.execute(
                "UPDATE manuscript SET title=?, abstract=?, principal_claim=?, techniques_json=?, bibtex_key=COALESCE(?, bibtex_key), updated_at=? WHERE id=?",
                rusqlite::params![
                    title,
                    abstract_md,
                    principal_claim,
                    crate::py_json(&json!(techniques)),
                    bibtex_key,
                    now,
                    id
                ],
            )?;
            return Ok((id.to_string(), false));
        }
    }
    let new_id = match ms_id.filter(|m| !m.is_empty()) {
        Some(id) => id.to_string(),
        None => gen_id("ms"),
    };
    conn.execute(
        "INSERT INTO manuscript
         (id,title,abstract,abstract_format,principal_claim,techniques_json,figures_json,bibtex_key,created_at,updated_at)
         VALUES (?,?,?,?,?,?,?,?,?,?)",
        rusqlite::params![
            new_id,
            title,
            abstract_md,
            Option::<String>::None,
            principal_claim,
            crate::py_json(&json!(techniques)),
            "[]",
            bibtex_key,
            now,
            now
        ],
    )?;
    Ok((new_id, true))
}
