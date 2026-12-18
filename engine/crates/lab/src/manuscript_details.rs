//! Optional tracker metadata. Omitted fields survive older clients and Writing pushes.
use crate::{py_json, s, LResult, LabError};
use serde_json::{json, Value};

#[derive(Default)]
pub(crate) struct Details {
    pub authors_json: Option<String>,
    pub corresponding_author: Option<String>,
    pub target_journal: Option<String>,
    pub file_links_json: Option<String>,
}

fn line(value: &Value) -> LResult<&str> {
    value.as_str()
        .filter(|v| !v.chars().any(|c| c.is_ascii_control()))
        .map(str::trim)
        .ok_or_else(|| LabError::bad("Enter each name, journal or link on a single line."))
}

fn lines(value: &Value) -> LResult<Vec<&str>> {
    let items = value.as_array().ok_or_else(|| LabError::bad("Enter a list of names or links."))?;
    let mut result = Vec::new();
    for item in items {
        let text = line(item)?;
        if !text.is_empty() {
            result.push(text);
        }
    }
    Ok(result)
}

pub(crate) fn parse(values: &Value, current: &Value) -> LResult<Details> {
    let mut details = Details::default();
    if let Some(value) = values.get("authors") {
        details.authors_json = Some(py_json(&json!(lines(value)?)));
    }
    if let Some(value) = values.get("corresponding_author") {
        details.corresponding_author = Some(line(value)?.to_owned());
    }
    if details.authors_json.is_some() || details.corresponding_author.is_some() {
        let authors: Vec<String> = serde_json::from_str(details.authors_json.as_deref()
            .or_else(|| current["authors_json"].as_str()).unwrap_or("[]"))?;
        let contact = details.corresponding_author.as_deref()
            .unwrap_or_else(|| s(current, "corresponding_author"));
        if !contact.is_empty() && !authors.is_empty() && !authors.iter().any(|name| name == contact) {
            return Err(LabError::bad("Use the corresponding author’s name exactly as it appears in Authors."));
        }
    }
    if let Some(value) = values.get("target_journal") {
        details.target_journal = Some(line(value)?.to_owned());
    }
    if let Some(value) = values.get("file_links") {
        let links = lines(value)?;
        if !links.iter().all(|link| crate::valid_web_url(link)) {
            return Err(LabError::bad("Use one HTTP or HTTPS file link per line, without credentials or spaces."));
        }
        details.file_links_json = Some(py_json(&json!(links)));
    }
    Ok(details)
}
