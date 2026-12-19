//! Equipment inventory — port of `submission_strategy/jfr/equipment.py`.

use std::path::PathBuf;

use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::{
    choice, day, exists, now_iso, open, row_to_json, s, text, today_iso, LabError, LResult, Paths,
};

pub const STATUSES: [&str; 5] = ["operational", "in_use", "maintenance", "out_of_service", "retired"];
pub const MAINTENANCE_KINDS: [&str; 4] = ["service", "repair", "calibration", "inspection"];
pub const MAINTENANCE_STATUSES: [&str; 4] = ["planned", "in_progress", "completed", "cancelled"];
pub const CHANNELS: [&str; 6] = ["email", "phone", "meeting", "visit", "portal", "other"];
pub const DATE_FIELDS: [(&str, &str); 5] = [
    ("purchased_on", "Purchased"),
    ("commissioned_on", "Commissioned"),
    ("warranty_until", "Warranty ends"),
    ("calibration_due_on", "Calibration due"),
    ("next_maintenance_on", "Maintenance due"),
];
const TEXT_FIELDS: [&str; 15] = [
    "name",
    "description",
    "category",
    "manufacturer",
    "model",
    "serial_number",
    "asset_tag",
    "location",
    "owner",
    "vendor_name",
    "vendor_contact",
    "vendor_email",
    "vendor_phone",
    "vendor_url",
    "notes",
];
const MAX_PHOTO: usize = 10 * 1024 * 1024;
const MAX_DOCUMENT: usize = 20 * 1024 * 1024;

const INVENTORY_QUERY: &str = "SELECT e.*,
 (SELECT MIN(due_on) FROM (
   SELECT e.next_maintenance_on AS due_on UNION ALL SELECT e.calibration_due_on
   UNION ALL SELECT scheduled_for FROM equipment_maintenance WHERE equipment_id=e.id AND status IN ('planned','in_progress')
   UNION ALL SELECT follow_up_on FROM equipment_interaction WHERE equipment_id=e.id AND status='open'
 )) AS due_on,
 (SELECT id FROM equipment_file WHERE equipment_id=e.id AND kind='photo' ORDER BY created_at,id LIMIT 1) AS photo_id,
 (SELECT MAX(completed_on) FROM equipment_maintenance WHERE equipment_id=e.id AND status='completed') AS last_maintenance_on
 FROM equipment e";

fn label(field: &str) -> String {
    let mut chars = field.replace('_', " ").chars().collect::<Vec<_>>();
    if let Some(c) = chars.first_mut() {
        c.make_ascii_uppercase();
    }
    chars.into_iter().collect()
}

pub fn validate_equipment(values: &Value) -> LResult<Vec<(&'static str, Value)>> {
    let mut out: Vec<(&'static str, Value)> = Vec::new();
    for field in TEXT_FIELDS {
        let maximum = if field == "description" || field == "notes" { 30_000 } else { 300 };
        let v = text(values.get(field), &label(field), field == "name", maximum)?;
        out.push((field, Value::String(v)));
    }
    // Python defaults only when the key is absent; an empty string is invalid.
    let status = match values.get("status") {
        None => "operational",
        Some(v) => v.as_str().unwrap_or(""),
    };
    choice(status, &STATUSES, "equipment status")?;
    for (field, value) in out.iter_mut() {
        if *field == "asset_tag" && value.as_str() == Some("") {
            *value = Value::Null;
        }
    }
    out.push(("status", Value::String(status.to_string())));

    for (field, field_label) in DATE_FIELDS {
        match day(values.get(field), field_label, false)? {
            Some(d) => out.push((field, Value::String(d))),
            None => out.push((field, Value::Null)),
        }
    }

    let email = out
        .iter()
        .find(|(f, _)| *f == "vendor_email")
        .and_then(|(_, v)| v.as_str())
        .unwrap_or("")
        .to_string();
    if !email.is_empty() && !valid_email(&email) {
        return Err(LabError::bad("Enter a valid vendor email address."));
    }
    let url = out
        .iter()
        .find(|(f, _)| *f == "vendor_url")
        .and_then(|(_, v)| v.as_str())
        .unwrap_or("")
        .to_string();
    if !url.is_empty() && !valid_http_url(&url) {
        return Err(LabError::bad(
            "Vendor website must be an http or https URL without credentials.",
        ));
    }
    Ok(out)
}

pub fn valid_email(value: &str) -> bool {
    let parts: Vec<&str> = value.split('@').collect();
    if parts.len() != 2 {
        return false;
    }
    let (local, domain) = (parts[0], parts[1]);
    !local.is_empty()
        && !local.chars().any(|c| c.is_whitespace())
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.chars().any(|c| c.is_whitespace())
}

pub fn valid_http_url(value: &str) -> bool {
    let rest = if let Some(r) = value.strip_prefix("https://") {
        r
    } else if let Some(r) = value.strip_prefix("http://") {
        r
    } else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let host = authority.split(':').next().unwrap_or("");
    if host.is_empty() {
        return false;
    }
    if authority.contains(':') {
        let port = authority.rsplit(':').next().unwrap_or("");
        if port.parse::<u16>().is_err() {
            return false;
        }
    }
    true
}

pub fn require(conn: &Connection, equipment_id: &str) -> LResult<Value> {
    crate::require_row(conn, "equipment", "id", equipment_id, "Equipment not found.")
}

pub fn save_equipment(paths: &Paths, values: &Value, equipment_id: Option<&str>) -> LResult<Value> {
    let conn = open(paths)?;
    let existing = match equipment_id {
        Some(id) => require(&conn, id)?,
        None => Value::Null,
    };
    // Python merges existing values first so PATCH-style partial updates work.
    let mut full = if existing.is_object() { existing.clone() } else { json!({}) };
    if let (Some(base), Some(extra)) = (full.as_object_mut(), values.as_object()) {
        for (k, v) in extra {
            base.insert(k.clone(), v.clone());
        }
    }
    let data = validate_equipment(&full)?;
    let timestamp = now_iso();
    let id = match equipment_id {
        Some(id) => {
            if !paths.read_only {
                let sets: Vec<String> = data
                    .iter()
                    .map(|(k, _)| format!("{k}=?"))
                    .chain(std::iter::once("updated_at=?".to_string()))
                    .collect();
                let sql = format!("UPDATE equipment SET {} WHERE id=?", sets.join(","));
                let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
                for (_, v) in &data {
                    params.push(Box::new(sql_value(v)));
                }
                params.push(Box::new(timestamp));
                params.push(Box::new(id.to_string()));
                conn.execute(&sql, rusqlite::params_from_iter(params.iter().map(|b| b.as_ref())))
                    .map_err(asset_tag_error)?;
            }
            id.to_string()
        }
        None => {
            let new_id = crate::uuid_hex();
            let mut cols: Vec<String> = data.iter().map(|(k, _)| (*k).to_string()).collect();
            cols.push("id".into());
            cols.push("created_at".into());
            cols.push("updated_at".into());
            let sql = format!(
                "INSERT INTO equipment ({}) VALUES ({})",
                cols.join(","),
                vec!["?"; cols.len()].join(",")
            );
            let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
            for (_, v) in &data {
                params.push(Box::new(sql_value(v)));
            }
            params.push(Box::new(new_id.clone()));
            params.push(Box::new(timestamp.clone()));
            params.push(Box::new(timestamp.clone()));
            conn.execute(&sql, rusqlite::params_from_iter(params.iter().map(|b| b.as_ref())))
                .map_err(asset_tag_error)?;
            new_id
        }
    };
    require(&conn, &id)
}

/// Python turns the unique-asset-tag constraint into a friendly message.
fn asset_tag_error(e: rusqlite::Error) -> LabError {
    if e.to_string().contains("equipment.asset_tag") {
        LabError::bad("That asset tag is already assigned to another item.")
    } else {
        LabError::from(e)
    }
}

fn sql_value(v: &Value) -> rusqlite::types::Value {
    match v {
        Value::Null => rusqlite::types::Value::Null,
        Value::Bool(b) => rusqlite::types::Value::Integer(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                rusqlite::types::Value::Integer(i)
            } else {
                rusqlite::types::Value::Real(n.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(s) => rusqlite::types::Value::Text(s.clone()),
        other => rusqlite::types::Value::Text(other.to_string()),
    }
}

pub fn summary(conn: &Connection) -> rusqlite::Result<Value> {
    let today = today_iso();
    let soon = crate::days_from_today(30);
    let sql = format!(
        "WITH inventory AS ({INVENTORY_QUERY}) SELECT count(*) AS total,
         COALESCE(SUM(status!='retired'),0) AS active,
         COALESCE(SUM(status!='retired' AND due_on<=?),0) AS attention,
         COALESCE(SUM(status!='retired' AND due_on<=?),0) AS due_soon FROM inventory"
    );
    let mut stmt = conn.prepare(&sql)?;
    let row = stmt.query_row([today, soon], row_to_json)?;
    Ok(row)
}

pub fn list_equipment(
    paths: &Paths,
    q: &str,
    status: &str,
    due: &str,
    limit: usize,
    offset: usize,
) -> LResult<Value> {
    let conn = open(paths)?;
    let mut terms: Vec<String> = Vec::new();
    let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();

    if !q.trim().is_empty() {
        let escaped = q.trim().replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        let like = format!("%{escaped}%");
        let fields = [
            "name",
            "description",
            "category",
            "manufacturer",
            "model",
            "serial_number",
            "asset_tag",
            "location",
            "vendor_name",
        ];
        terms.push(format!(
            "({})",
            fields
                .iter()
                .map(|f| format!("{f} LIKE ? ESCAPE '\\'"))
                .collect::<Vec<_>>()
                .join(" OR ")
        ));
        for _ in 0..fields.len() {
            params.push(Box::new(like.clone()));
        }
    }
    if !status.is_empty() {
        choice(status, &STATUSES, "equipment status")?;
        terms.push("status=?".into());
        params.push(Box::new(status.to_string()));
    }
    if !due.is_empty() {
        let when = match due {
            "overdue" => "< ?",
            "now" | "soon" => "<= ?",
            other => {
                return Err(LabError::bad(format!("Choose a valid date filter ({other}).")));
            }
        };
        terms.push(format!("status!='retired' AND due_on {when}"));
        params.push(Box::new(if due == "soon" {
            crate::days_from_today(30)
        } else {
            today_iso()
        }));
    }
    let where_clause = if terms.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", terms.join(" AND "))
    };
    let cte = format!("WITH inventory AS ({INVENTORY_QUERY}) ");
    let mut params: Vec<Box<dyn rusqlite::ToSql>> = params;
    let total: i64 = {
        let mut stmt = conn.prepare(&format!("{cte}SELECT count(*) FROM inventory{where_clause}"))?;
        stmt.query_row(rusqlite::params_from_iter(params.iter().map(|b| b.as_ref())), |r| r.get(0))?
    };
    params.push(Box::new(limit as i64));
    params.push(Box::new(offset as i64));
    let sql = format!(
        "{cte}SELECT * FROM inventory{where_clause} \
         ORDER BY (status='retired'),name COLLATE NOCASE,id LIMIT ? OFFSET ?"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows: Vec<Value> = stmt
        .query_map(
            rusqlite::params_from_iter(params.iter().map(|b| b.as_ref())),
            row_to_json,
        )?
        .collect::<Result<_, _>>()?;
    let today = today_iso();
    let items: Vec<Value> = rows
        .into_iter()
        .map(|mut r| {
            let overdue = r.get("due_on").and_then(Value::as_str).map(|d| d < today.as_str()).unwrap_or(false)
                && s(&r, "status") != "retired";
            r["overdue"] = json!(overdue);
            r
        })
        .collect();
    Ok(json!({
        "items": items,
        "today": today,
        "total": total,
        "limit": limit,
        "offset": offset,
        "summary": summary(&conn)?
    }))
}

pub fn record_data(kind: &str, values: &Value) -> LResult<Vec<(&'static str, Value)>> {
    let mut out: Vec<(&'static str, Value)> = Vec::new();
    match kind {
        "maintenance" => {
            out.push(("title", Value::String(text(values.get("title"), "Maintenance title", true, 300)?)));
            let k = match values.get("kind") {
                None => "service",
                Some(v) => v.as_str().unwrap_or(""),
            };
            out.push(("kind", Value::String(choice(k, &MAINTENANCE_KINDS, "maintenance type")?.to_string())));
            let st = match values.get("status") {
                None => "planned",
                Some(v) => v.as_str().unwrap_or(""),
            };
            out.push((
                "status",
                Value::String(choice(st, &MAINTENANCE_STATUSES, "maintenance status")?.to_string()),
            ));
            let scheduled = day(values.get("scheduled_for"), "Scheduled date", true)?;
            out.push(("scheduled_for", scheduled.map(Value::String).unwrap_or(Value::Null)));
            let completed = day(values.get("completed_on"), "Completion date", false)?;
            out.push((
                "completed_on",
                completed.clone().map(Value::String).unwrap_or(Value::Null),
            ));
            out.push((
                "performed_by",
                Value::String(text(values.get("performed_by"), "Performed by", false, 300)?),
            ));
            let next_due = day(values.get("next_due_on"), "Next due date", false)?;
            out.push((
                "next_due_on",
                next_due.clone().map(Value::String).unwrap_or(Value::Null),
            ));
            let status = st;
            if status == "completed" {
                if completed.is_none() {
                    return Err(LabError::bad("Completed maintenance needs a completion date."));
                }
                if completed.as_deref().unwrap_or("") > today_iso().as_str() {
                    return Err(LabError::bad("A completion date cannot be in the future."));
                }
            } else if completed.is_some() {
                return Err(LabError::bad(
                    "Set the status to Completed to record a completion date.",
                ));
            }
            if let (Some(nd), Some(cd)) = (&next_due, &completed) {
                if nd <= cd {
                    return Err(LabError::bad("Next due date must be after the completion date."));
                }
            }
        }
        "interaction" => {
            out.push(("subject", Value::String(text(values.get("subject"), "Subject", true, 300)?)));
            out.push((
                "occurred_on",
                day(values.get("occurred_on"), "Interaction date", true)?
                    .map(Value::String)
                    .unwrap_or(Value::Null),
            ));
            let ch = match values.get("channel") {
                None => "email",
                Some(v) => v.as_str().unwrap_or(""),
            };
            out.push(("channel", Value::String(choice(ch, &CHANNELS, "contact channel")?.into())));
            out.push(("contact", Value::String(text(values.get("contact"), "Contact", false, 300)?)));
            out.push(("reference", Value::String(text(values.get("reference"), "Reference", false, 300)?)));
            out.push((
                "follow_up_on",
                day(values.get("follow_up_on"), "Follow-up date", false)?
                    .map(Value::String)
                    .unwrap_or(Value::Null),
            ));
            let st = match values.get("status") {
                None => "open",
                Some(v) => v.as_str().unwrap_or(""),
            };
            out.push(("status", Value::String(choice(st, &["open", "closed"], "follow-up status")?.into())));
        }
        "milestone" => {
            out.push(("title", Value::String(text(values.get("title"), "Date label", true, 300)?)));
            out.push((
                "occurs_on",
                day(values.get("occurs_on"), "Important date", true)?
                    .map(Value::String)
                    .unwrap_or(Value::Null),
            ));
        }
        _ => return Err(LabError::bad("Unknown record type.")),
    }
    out.push(("notes", Value::String(text(values.get("notes"), "Notes", false, 50_000)?)));
    Ok(out)
}

pub fn save_record(
    paths: &Paths,
    equipment_id: &str,
    kind: &str,
    values: &Value,
    record_id: Option<&str>,
) -> LResult<Value> {
    let conn = open(paths)?;
    require(&conn, equipment_id)?;
    let table = match choice(kind, &["maintenance", "interaction", "milestone"], "record type")? {
        "maintenance" => "equipment_maintenance",
        "interaction" => "equipment_interaction",
        _ => "equipment_milestone",
    };
    let existing = match record_id {
        Some(id) => {
            let mut stmt = conn.prepare(&format!(
                "SELECT * FROM {table} WHERE id=? AND equipment_id=?"
            ))?;
            let row = stmt
                .query_row(rusqlite::params![id, equipment_id], row_to_json)
                .optional()?;
            row.ok_or_else(|| LabError::missing("Record not found for this equipment."))?
        }
        None => Value::Null,
    };
    let mut merged = if existing.is_object() { existing.clone() } else { json!({}) };
    if let (Some(base), Some(extra)) = (merged.as_object_mut(), values.as_object()) {
        for (k, v) in extra {
            base.insert(k.clone(), v.clone());
        }
    }
    let data = record_data(kind, &merged)?;
    let timestamp = now_iso();
    let id = match record_id {
        Some(id) => {
            if !paths.read_only {
                let sets: Vec<String> = data
                    .iter()
                    .map(|(k, _)| format!("{k}=?"))
                    .chain(std::iter::once("updated_at=?".to_string()))
                    .collect();
                let sql = format!("UPDATE {table} SET {} WHERE id=?", sets.join(","));
                let mut params: Vec<Box<dyn rusqlite::ToSql>> = data
                    .iter()
                    .map(|(_, v)| -> Box<dyn rusqlite::ToSql> { Box::new(sql_value(v)) })
                    .collect();
                params.push(Box::new(timestamp.clone()));
                params.push(Box::new(id.to_string()));
                conn.execute(&sql, rusqlite::params_from_iter(params.iter().map(|b| b.as_ref())))
                    .map_err(asset_tag_error)?;
            }
            id.to_string()
        }
        None => {
            let new_id = crate::uuid_hex();
            let mut cols: Vec<String> = data.iter().map(|(k, _)| (*k).to_string()).collect();
            cols.extend(["id".to_string(), "equipment_id".to_string(), "created_at".to_string(), "updated_at".to_string()]);
            let sql = format!(
                "INSERT INTO {table} ({}) VALUES ({})",
                cols.join(","),
                vec!["?"; cols.len()].join(",")
            );
            let mut params: Vec<Box<dyn rusqlite::ToSql>> = data
                .iter()
                .map(|(_, v)| -> Box<dyn rusqlite::ToSql> { Box::new(sql_value(v)) })
                .collect();
            params.push(Box::new(new_id.clone()));
            params.push(Box::new(equipment_id.to_string()));
            params.push(Box::new(timestamp.clone()));
            params.push(Box::new(timestamp.clone()));
            conn.execute(&sql, rusqlite::params_from_iter(params.iter().map(|b| b.as_ref())))
                .map_err(asset_tag_error)?;
            new_id
        }
    };

    if !paths.read_only && kind == "maintenance" {
        // Roll a completed service/calibration forward onto the equipment row.
        let row = {
            let mut stmt = conn.prepare(&format!("SELECT * FROM {table} WHERE id=?"))?;
            stmt.query_row([&id], row_to_json)?
        };
        let status = s(&row, "status");
        let completion_changed = existing.is_null()
            || ["status", "kind", "completed_on", "next_due_on"]
                .iter()
                .any(|k| existing.get(*k) != row.get(*k));
        if status == "completed" && completion_changed {
            let kind_value = s(&row, "kind");
            let field = if kind_value == "calibration" {
                "calibration_due_on"
            } else {
                "next_maintenance_on"
            };
            let comparison = if kind_value == "calibration" {
                "kind='calibration'"
            } else {
                "kind!='calibration'"
            };
            let previous: Option<String> = conn
                .query_row(
                    &format!("SELECT {field} FROM equipment WHERE id=?"),
                    [equipment_id],
                    |r| r.get(0),
                )
                .optional()?
                .flatten();
            let latest: Option<String> = conn.query_row(
                &format!(
                    "SELECT MAX(completed_on) FROM equipment_maintenance \
                     WHERE equipment_id=? AND status='completed' AND {comparison}"
                ),
                [equipment_id],
                |r| r.get(0),
            )?;
            let completed_on = s(&row, "completed_on");
            let next_due = opt_value(&row, "next_due_on");
            let roll = latest.as_deref() == Some(completed_on)
                && (next_due.is_some() || previous.as_deref().map(|p| p <= completed_on).unwrap_or(false));
            if roll {
                conn.execute(
                    &format!("UPDATE equipment SET {field}=?,updated_at=? WHERE id=?"),
                    rusqlite::params![opt_value(&row, "next_due_on"), timestamp, equipment_id],
                )?;
            }
        }
    }
    if !paths.read_only {
        conn.execute(
            "UPDATE equipment SET updated_at=? WHERE id=?",
            rusqlite::params![now_iso(), equipment_id],
        )?;
    }
    let mut stmt = conn.prepare(&format!("SELECT * FROM {table} WHERE id=?"))?;
    Ok(stmt.query_row([&id], row_to_json)?)
}

fn opt_value(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_string)
}

pub fn detail(paths: &Paths, equipment_id: &str) -> LResult<Value> {
    let conn = open(paths)?;
    let mut equipment = require(&conn, equipment_id)?;
    for (kind, order, key) in [
        ("maintenance", "scheduled_for", "maintenance"),
        ("interaction", "occurred_on", "interactions"),
        ("milestone", "occurs_on", "milestones"),
        ("file", "created_at", "files"),
    ] {
        let mut stmt = conn.prepare(&format!(
            "SELECT * FROM equipment_{kind} WHERE equipment_id=? ORDER BY {order} DESC,created_at DESC"
        ))?;
        let rows: Vec<Value> = stmt
            .query_map([equipment_id], row_to_json)?
            .collect::<Result<_, _>>()?;
        equipment[key] = Value::Array(rows);
    }
    let mut dates: Vec<Value> = Vec::new();
    for (field, label) in DATE_FIELDS {
        let value = equipment.get(field).and_then(Value::as_str).unwrap_or("");
        if !value.is_empty() {
            dates.push(json!({"title": label, "date": value}));
        }
    }
    if let Some(milestones) = equipment.get("milestones").and_then(Value::as_array) {
        for m in milestones {
            dates.push(json!({
                "title": s(m, "title"),
                "date": s(m, "occurs_on"),
                "notes": s(m, "notes")
            }));
        }
    }
    dates.sort_by(|a, b| s(a, "date").cmp(s(b, "date")));
    equipment["dates"] = Value::Array(dates);
    Ok(equipment)
}

// ── Files ───────────────────────────────────────────────────────────────────

fn sniff_image(data: &[u8]) -> Option<(&'static str, &'static str)> {
    if data.len() > 4 && data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some(("image/jpeg", ".jpg"));
    }
    if data.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        return Some(("image/png", ".png"));
    }
    if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        return Some(("image/gif", ".gif"));
    }
    if data.len() > 12 && data.starts_with(b"RIFF") && &data[8..12] == b"WEBP" {
        return Some(("image/webp", ".webp"));
    }
    None
}

pub fn create_file(
    paths: &Paths,
    equipment_id: &str,
    data: &[u8],
    filename: &str,
    caption: &str,
    related: &str,
) -> LResult<Value> {
    let conn = open(paths)?;
    require(&conn, equipment_id)?;
    let name: String = filename
        .replace('\\', "/")
        .rsplit('/')
        .next()
        .unwrap_or("attachment")
        .trim()
        .chars()
        .take(240)
        .collect();
    let name = if name.is_empty() { "attachment".to_string() } else { name };
    if data.is_empty() {
        return Err(LabError::bad("Choose a nonempty photo or PDF."));
    }
    let (kind, mime, ext) = if data.starts_with(b"%PDF-") {
        if data.len() > MAX_DOCUMENT {
            return Err(LabError::bad("PDF files must be 20 MB or smaller."));
        }
        ("document", "application/pdf", ".pdf")
    } else {
        if data.len() > MAX_PHOTO {
            return Err(LabError::bad("Photos must be 10 MB or smaller."));
        }
        let Some((mime, ext)) = sniff_image(data) else {
            return Err(LabError::bad("Use a JPEG, PNG, WebP, or GIF photo, or a PDF document."));
        };
        ("photo", mime, ext)
    };
    let (mut maintenance_id, mut interaction_id): (Option<String>, Option<String>) = (None, None);
    if !related.is_empty() {
        let (table, related_id) = related
            .split_once(':')
            .ok_or_else(|| LabError::bad("Choose a valid related record."))?;
        if table != "maintenance" && table != "interaction" {
            return Err(LabError::bad("Choose a valid related record."));
        }
        if !exists(
            &conn,
            &format!("SELECT 1 FROM equipment_{table} WHERE id=? AND equipment_id=?"),
            &[&related_id, &equipment_id],
        )? {
            return Err(LabError::bad(
                "The related record belongs to different equipment or no longer exists.",
            ));
        }
        if table == "maintenance" {
            maintenance_id = Some(related_id.to_string());
        } else {
            interaction_id = Some(related_id.to_string());
        }
    }
    let caption = text(Some(&Value::String(caption.into())), "Caption", false, 2000)?;
    let file_id = crate::uuid_hex();
    let stored = format!("{file_id}{ext}");
    let dir = paths.equipment_root().join(equipment_id);
    std::fs::create_dir_all(&dir)?;
    let target: PathBuf = dir.join(&stored);
    std::fs::write(&target, data)?;
    let now = now_iso();
    conn.execute(
        "INSERT INTO equipment_file
         (id,equipment_id,kind,original_name,stored_name,mime_type,byte_size,caption,maintenance_id,interaction_id,created_at)
         VALUES(?,?,?,?,?,?,?,?,?,?,?)",
        rusqlite::params![
            file_id,
            equipment_id,
            kind,
            name,
            stored,
            mime,
            data.len() as i64,
            caption,
            maintenance_id,
            interaction_id,
            now
        ],
    )?;
    conn.execute(
        "UPDATE equipment SET updated_at=? WHERE id=?",
        rusqlite::params![now, equipment_id],
    )?;
    Ok(crate::require_row(&conn, "equipment_file", "id", &file_id, "Attachment not found.")?)
}

pub fn attachment(paths: &Paths, equipment_id: &str, file_id: &str) -> LResult<(Value, PathBuf)> {
    let conn = open(paths)?;
    require(&conn, equipment_id)?;
    let mut stmt = conn.prepare("SELECT * FROM equipment_file WHERE id=? AND equipment_id=?")?;
    let row = stmt
        .query_row(rusqlite::params![file_id, equipment_id], row_to_json)
        .optional()?
        .ok_or_else(|| LabError::missing("Attachment not found."))?;
    let stored = s(&row, "stored_name");
    let Some(path) = crate::safe_join(&paths.equipment_root().join(equipment_id), stored) else {
        return Err(LabError::missing("Attachment not found."));
    };
    Ok((row, path))
}

pub fn delete_file(paths: &Paths, equipment_id: &str, file_id: &str) -> LResult<()> {
    let (_, path) = attachment(paths, equipment_id, file_id)?;
    let conn = open(paths)?;
    conn.execute(
        "DELETE FROM equipment_file WHERE id=? AND equipment_id=?",
        rusqlite::params![file_id, equipment_id],
    )?;
    std::fs::remove_file(path).ok();
    Ok(())
}

/// Shared lookup used by the API for gallery thumbnails.
pub fn photo_id(conn: &Connection, equipment_id: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT id FROM equipment_file WHERE equipment_id=? AND kind='photo' ORDER BY created_at,id LIMIT 1",
        [equipment_id],
        |r| r.get(0),
    )
    .optional()
}
