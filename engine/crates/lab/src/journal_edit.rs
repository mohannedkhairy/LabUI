//! In-place registry edits. Never replace the journal or its linked records.
use crate::{open, require_row, LResult, LabError, Paths};
use chrono::{Datelike, Utc};
use rusqlite::{types::Value as Sql, Connection, TransactionBehavior};
use serde_json::{json, Value};
use std::collections::BTreeMap;

const TEXT: &[&str] = &[
    "name", "publisher", "publisher_family", "society_affiliation", "scope_statement",
    "submission_url", "issn_print", "issn_electronic", "abstract_format",
];

pub fn get(paths: &Paths, id: &str) -> LResult<Value> {
    snapshot(&open(paths)?, id)
}

fn snapshot(db: &Connection, id: &str) -> LResult<Value> {
    let row = require_row(db, "journal", "id", id, "Journal not found")?;
    // Ignore background corpus refreshes when checking for competing edits.
    let source: BTreeMap<_, _> = row.as_object().unwrap().iter()
        .filter(|(k, _)| k.as_str() != "last_corpus_refresh").collect();
    let meta: Value = serde_json::from_str(row["metadata_json"].as_str().unwrap_or("{}"))?;
    let access = if row["is_fully_oa"] == 1 { "full" }
        else if row["is_hybrid_oa"] == 1 { "hybrid" } else { "subscription" };
    let mut result = json!({
        "id": id, "revision": labui_core::content_revision(&serde_json::to_string(&source)?),
        "access_model": access, "impact_factor": row["impact_factor"], "inactive": meta["active"] == false
    });
    for &key in TEXT {
        result[key] = row[key].clone();
    }
    Ok(result)
}

fn text(key: &str, raw: &Value) -> LResult<Sql> {
    let value = match raw {
        Value::Null => "",
        Value::String(s) => s.trim(),
        _ => return Err(LabError::bad("Enter text for this field.")),
    };
    if value.is_empty() {
        if matches!(key, "name" | "publisher" | "publisher_family") {
            return Err(LabError::bad("Name, publisher and publisher family are required."));
        }
        return Ok(Sql::Null);
    }
    if value.chars().any(|c| c < ' ' && !(key == "scope_statement" && "\r\n\t".contains(c))) {
        return Err(LabError::bad("Remove control characters from this field."));
    }
    match key {
        "issn_print" | "issn_electronic" => {
            if !regex::Regex::new(r"^[0-9]{4}-?[0-9]{3}[0-9Xx]$").unwrap().is_match(value) {
                return Err(LabError::bad("Use an ISSN such as 1234-567X."));
            }
            return Ok(Sql::Text(format!("{}-{}", &value[..4], value[value.len()-4..].to_ascii_uppercase())));
        }
        "submission_url" if !crate::valid_web_url(value) =>
            return Err(LabError::bad("Enter an HTTP or HTTPS submission URL without credentials.")),
        "abstract_format" if !matches!(value, "flat" | "structured_hmf") =>
            return Err(LabError::bad("Choose a valid abstract format.")),
        _ => {}
    }
    Ok(Sql::Text(value.into()))
}

pub fn edit(paths: &Paths, id: &str, body: &Value) -> LResult<Value> {
    let base = body["base_revision"].as_str().filter(|s| !s.is_empty())
        .ok_or_else(|| LabError::bad("Reopen the journal before saving."))?;
    let mut updates = Vec::new();
    for (key, value) in body.as_object().unwrap() {
        match key.as_str() {
            "base_revision" | "jcr_year" => continue,
            "impact_factor" => {
                let n = match value {
                    Value::Null => Sql::Null,
                    _ => Sql::Real(value.as_f64().filter(|v| v.is_finite() && *v >= 0.)
                        .ok_or_else(|| LabError::bad("Impact factor must be a nonnegative number or blank."))?),
                };
                updates.push(("impact_factor", n));
            }
            "access_model" => {
                if !matches!(value.as_str(), Some("subscription" | "full" | "hybrid")) {
                    return Err(LabError::bad("Choose a valid access model."));
                }
                updates.push(("is_fully_oa", Sql::Integer((value == "full") as i64)));
                updates.push(("is_hybrid_oa", Sql::Integer((value == "hybrid") as i64)));
            }
            k if TEXT.contains(&k) => updates.push((k, text(k, value)?)),
            _ => return Err(LabError::bad("Only journal details can be edited.")),
        }
    }
    if updates.is_empty() {
        return Err(LabError::bad("No journal changes to save."));
    }
    let mut conn = open(paths)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if snapshot(&tx, id)?["revision"] != base {
        return Err(LabError::conflict("Another window changed this journal. Your edits are still here."));
    }
    if let Some(year) = body.get("jcr_year") {
        let year = year.as_i64().filter(|y| (1997..i64::from(Utc::now().year())).contains(y)
            && updates.len() == 1 && body["impact_factor"].is_number())
            .ok_or_else(|| LabError::bad("A JCR import requires a report year and a numeric IF."))?;
        if tx.execute("UPDATE journal SET metadata_json=json_set(metadata_json,'$.jcr_year',?)
            WHERE id=? AND json_extract(metadata_json,'$.active') IS NOT 0
            AND COALESCE(json_extract(metadata_json,'$.jcr_year'),0)<=?",
            rusqlite::params![year, id, year])? == 0 {
            return Err(LabError::bad("Journal inactive or already has a newer report."));
        }
    } else if ["impact_factor","issn_print","issn_electronic"].iter().any(|k| body.get(k).is_some()) {
        tx.execute("UPDATE journal SET metadata_json=json_remove(metadata_json,'$.jcr_year')
            WHERE id=? AND json_type(metadata_json,'$.jcr_year') IS NOT NULL", [id])?;
    }
    // Column names are allowlisted above. Only bind values for fields the user changed.
    let columns = updates.iter().map(|(k, _)| format!("{k}=?")).collect::<Vec<_>>().join(", ");
    let values = updates.into_iter().map(|(_, v)| v).chain([Sql::Text(id.into())]);
    tx.execute(&format!("UPDATE journal SET {columns} WHERE id=?"), rusqlite::params_from_iter(values))?;
    let result = snapshot(&tx, id)?;
    tx.commit()?;
    Ok(result)
}
