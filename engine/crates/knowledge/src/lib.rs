//! Research map (knowledge.db) — port of retrieval/knowledge.py.
//! Fingerprint/claim-id hashing uses Python-compatible canonical JSON
//! (sort_keys, ensure_ascii, ", "/": " separators) so digests match the
//! Python engine exactly and incremental skips work across engines.

pub mod findings;
pub mod map;

use serde_json::Value;

pub const VERSION: &str = "research-map-v1";

pub fn category_colors() -> Vec<(&'static str, &'static str)> {
    vec![
        ("System", "#6c83da"),
        ("Gas & chemistry", "#269e81"),
        ("Conditions", "#bd8842"),
        ("Properties", "#c16d8e"),
        ("Characterization", "#4b9db8"),
        ("Generation", "#9375c1"),
        ("Modeling", "#799c4c"),
        ("Applications", "#d17d58"),
        ("Paper", "#8894a8"),
    ]
}

pub fn color(category: &str) -> &'static str {
    category_colors()
        .into_iter()
        .find(|(c, _)| *c == category)
        .map(|(_, hex)| hex)
        .unwrap_or("#8894a8")
}

/// Topics as Python TOPICS tuples: [id, name, category, aliases].
pub fn topics_tuples() -> Vec<Value> {
    let v: Value = serde_json::from_str(include_str!("../../retrieval/topics.json")).unwrap();
    v.as_array()
        .unwrap()
        .iter()
        .map(|t| {
            serde_json::json!([
                t["id"], t["name"], t["category"], t["aliases"]
            ])
        })
        .collect()
}

pub fn topic_by_id() -> std::collections::HashMap<String, Value> {
    let v: Value = serde_json::from_str(include_str!("../../retrieval/topics.json")).unwrap();
    v.as_array()
        .unwrap()
        .iter()
        .map(|t| {
            (
                t["id"].as_str().unwrap().to_string(),
                serde_json::json!({"id": t["id"], "name": t["name"], "category": t["category"], "aliases": t["aliases"]}),
            )
        })
        .collect()
}

/// json.dumps(value, sort_keys=True) with default ensure_ascii=True and
/// separators (", ", ": ") — byte-identical to Python for hashing parity.
pub fn py_json(v: &Value) -> String {
    let mut out = String::new();
    write_py(v, &mut out);
    out
}

fn write_py(v: &Value, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::String(s) => write_py_str(s, out),
        Value::Array(a) => {
            out.push('[');
            for (i, item) in a.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_py(item, out);
            }
            out.push(']');
        }
        Value::Object(m) => {
            out.push('{');
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            for (i, k) in keys.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_py_str(k, out);
                out.push_str(": ");
                write_py(&m[*k], out);
            }
            out.push('}');
        }
    }
}

fn write_py_str(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c if (c as u32) < 0x7f => out.push(c),
            c => {
                let o = c as u32;
                if o > 0xffff {
                    let v = o - 0x10000;
                    out.push_str(&format!("\\u{:04x}\\u{:04x}", 0xd800 + (v >> 10), 0xdc00 + (v & 0x3ff)));
                } else {
                    out.push_str(&format!("\\u{:04x}", o));
                }
            }
        }
    }
    out.push('"');
}

pub fn sha256_hex(s: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(s.as_bytes()))
}

/// citations._author_family + make_key (author-year-v1).
pub fn author_family(authors: &str) -> String {
    let re = fancy_regex::Regex::new(r"(?i)\s*(?:;|\band\b|\|)\s*").unwrap();
    let first = re.split(authors).next().and_then(|r| r.ok()).unwrap_or("").trim().to_string();
    let re_et = fancy_regex::Regex::new(r"(?i)\s+et\s+al\.?$").unwrap();
    let first = re_et.replace(&first, "").trim().to_string();
    let first = if first.contains(',') {
        first.split(',').next().unwrap_or("").to_string()
    } else {
        first.split_whitespace().last().unwrap_or("").to_string()
    };
    let norm = map::normalize(&first).replace(' ', "");
    norm.chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

pub fn make_key(title: &str, authors: &str, year: Option<i64>) -> String {
    let _ = title;
    let family = {
        let f = author_family(authors);
        if f.is_empty() { "anon".to_string() } else { f }
    };
    let y = match year {
        Some(y) if (1000..=2999).contains(&y) => y.to_string(),
        _ => "nd".to_string(),
    };
    format!("{family}{y}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn py_json_matches_python_dumps() {
        // python: json.dumps({"b":1,"a":"é"}, sort_keys=True) == '{"a": "\\u00e9", "b": 1}'
        assert_eq!(py_json(&json!({"b":1,"a":"é"})), "{\"a\": \"\\u00e9\", \"b\": 1}");
        assert_eq!(py_json(&json!([1, "x", null])), "[1, \"x\", null]");
    }

    #[test]
    fn make_key_author_year() {
        assert_eq!(make_key("T", "Cai, X.; Other, Y.", Some(2024)), "cai2024");
        assert_eq!(make_key("T", "", None), "anonnd");
    }
}