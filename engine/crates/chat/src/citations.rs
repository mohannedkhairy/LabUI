//! ACS-style numbered citations for Markdown answers.

use std::collections::HashMap;

use fancy_regex::Regex;
use serde_json::Value;

const AUTHOR_PLACEHOLDERS: &[&str] = &["see paper", "unknown", "n/a", "na", "none", ""];

pub fn build_citation_map(chunks: &[Value]) -> HashMap<String, usize> {
    let mut mapping: HashMap<String, usize> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for c in chunks {
        if let Some(pid) = c["paper_id"].as_str() {
            if !pid.is_empty() && !mapping.contains_key(pid) {
                mapping.insert(pid.to_string(), mapping.len() + 1);
                order.push(pid.to_string());
            }
        }
    }
    let _ = order;
    mapping
}

fn first_meta_by_paper(chunks: &[Value]) -> HashMap<String, &Value> {
    let mut meta: HashMap<String, &Value> = HashMap::new();
    for c in chunks {
        if let Some(pid) = c["paper_id"].as_str() {
            if !pid.is_empty() {
                meta.entry(pid.to_string()).or_insert(c);
            }
        }
    }
    meta
}

fn clean_authors(authors: &Value) -> String {
    let s = match authors {
        Value::String(s) => s.trim().to_string(),
        Value::Null => return String::new(),
        other => other.to_string(),
    };
    if s.is_empty() || AUTHOR_PLACEHOLDERS.contains(&s.to_lowercase().as_str()) {
        return String::new();
    }
    let mut s = s;
    if let Ok(Value::Array(list)) = serde_json::from_str::<Value>(&s) {
        s = list
            .iter()
            .map(|x| match x {
                Value::String(t) => t.trim().to_string(),
                other => other.to_string(),
            })
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("; ");
    }
    // Drop affiliation markers, heal double commas, collapse spaces.
    let re = Regex::new(r"[\d\*†‡§]+").unwrap();
    let s = re.replace_all(&s, "").to_string();
    let re = Regex::new(r"(\s*,\s*){2,}").unwrap();
    let s = re.replace_all(&s, ", ").to_string();
    let re = Regex::new(r"\s{2,}").unwrap();
    let s = re.replace_all(&s, " ").to_string();
    s.trim_matches(|c| c == ' ' || c == ';' || c == ',').to_string()
}

pub fn format_reference(n: usize, c: &Value) -> String {
    let title = c["title"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| c["paper_id"].as_str())
        .unwrap_or("")
        .trim()
        .trim_end_matches('.')
        .to_string();
    let authors = clean_authors(&c["authors"]);
    let year = c["year"].as_i64();
    let mut parts: Vec<String> = Vec::new();
    if !authors.is_empty() {
        parts.push(authors);
    }
    if !title.is_empty() {
        parts.push(title);
    }
    if let Some(y) = year {
        parts.push(y.to_string());
    }
    let body = if parts.is_empty() {
        c["paper_id"].as_str().unwrap_or("untitled").to_string()
    } else {
        parts.join(". ")
    };
    let mut line = format!("[{n}] {body}.");
    let doi = c["doi"].as_str().unwrap_or("").trim().to_string();
    if !doi.is_empty() {
        line += &format!(" https://doi.org/{doi}");
    }
    line
}

// Use the same grammar for references and validation. Invalid
// groups never contribute partial ranges or cause unbounded expansion.
pub(crate) fn scan_citations(text: &str, max_n: usize) -> (Vec<usize>, Vec<String>) {
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, TextMergeStream};
    use std::sync::LazyLock;
    static GROUP: LazyLock<Regex> = LazyLock::new(||
        Regex::new(r"\[([0-9][0-9,\t –-]*)\]").unwrap());
    let mut numbers = Vec::new();
    let mut invalid = Vec::new();
    let mut skip = 0;
    let markdown = Parser::new_ext(text, Options::ENABLE_MATH | Options::ENABLE_TABLES);
    for event in TextMergeStream::new(markdown) {
        match event {
            Event::Start(Tag::CodeBlock(_) | Tag::Link { .. } | Tag::Image { .. }) => skip += 1,
            Event::End(TagEnd::CodeBlock | TagEnd::Link | TagEnd::Image) => skip -= 1,
            Event::Text(line) if skip == 0 => {
                for cap in GROUP.captures_iter(&line).flatten() {
                    let mut group = Vec::new();
                    let valid = cap[1].split(',').all(|part| {
                        let parse = |s: &str| s.trim().parse::<usize>().ok()
                            .filter(|n| (1..=max_n).contains(n));
                        let (a, b) = part.split_once(['-', '–']).unwrap_or((part, part));
                        let (Some(a), Some(b)) = (parse(a), parse(b)) else { return false; };
                        if b < a || b - a > 32 { return false; }
                        group.extend(a..=b);
                        true
                    });
                    if valid {
                        for n in group {
                            if !numbers.contains(&n) { numbers.push(n); }
                        }
                    } else {
                        invalid.push(cap[0].to_owned());
                    }
                }
            }
            _ => {}
        }
    }
    invalid.sort_unstable();
    invalid.dedup();
    (numbers, invalid)
}

pub fn extract_cited_numbers(text: &str, max_n: usize) -> Vec<usize> {
    scan_citations(text, max_n).0
}

fn model_ref_heading_re() -> Regex {
    Regex::new(
        r"(?i)\n[ \t]*(?:[-*_]{3,}[ \t]*\n[ \t]*)?(?:#{1,6}[ \t]*)?\**[ \t]*(?:references|reference list|cited papers|cited works|works cited|bibliography)\b[ \t:]*\**[ \t]*\n",
    )
    .unwrap()
}

pub fn strip_model_references(text: &str) -> String {
    let re = model_ref_heading_re();
    let matches: Vec<usize> = re.find_iter(text).flatten().map(|m| m.start()).collect();
    let Some(&cut) = matches.last() else {
        return text.to_string();
    };
    if text[..cut].chars().count() < (text.chars().count() as f64 * 0.4) as usize {
        return text.to_string();
    }
    let head = &text[..cut];
    head
        .trim_end()
        .trim_end_matches(|c| c == '-' || c == '—' || c == '_' || c == '*')
        .trim_end()
        .to_string()
}

pub fn build_references(chunks: &[Value], text: &str) -> String {
    let mapping = build_citation_map(chunks);
    if mapping.is_empty() {
        return String::new();
    }
    let mut cited = extract_cited_numbers(text, mapping.len());
    if cited.is_empty() {
        return String::new();
    }
    cited.sort_unstable();
    let meta = first_meta_by_paper(chunks);
    let inv: HashMap<usize, String> = mapping.into_iter().map(|(pid, n)| (n, pid)).collect();
    let lines: Vec<String> = cited
        .iter()
        .filter_map(|n| inv.get(n).and_then(|pid| meta.get(pid)).map(|c| format_reference(*n, c)))
        .collect();
    format!("\n\n## References\n\n{}", lines.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reference_omits_placeholder_authors_and_null_year() {
        let c = json!({"paper_id": "x", "title": "A Title.", "authors": "See paper", "year": null, "doi": "10.1/x"});
        assert_eq!(format_reference(1, &c), "[1] A Title. https://doi.org/10.1/x");
    }

    #[test]
    fn clean_authors_heals_superscripts_and_json_lists() {
        // Verbatim Python parity (verified against generation/citations.py):
        // the "; " join leftover is NOT healed by the double-comma rule.
        assert_eq!(
            clean_authors(&json!("[\"Ohmori1,2*\", \"Haruta3\"]")),
            "Ohmori,; Haruta"
        );
        assert_eq!(clean_authors(&json!("Ohmori,, Haruta")), "Ohmori, Haruta");
    }

    #[test]
    fn cited_numbers_handles_ranges_and_groups() {
        assert!(extract_cited_numbers("[2–999999999999]", 3).is_empty());
        let mut n = extract_cited_numbers("see [1,3] and [2–4] plus [9]", 5);
        n.sort_unstable();
        assert_eq!(n, vec![1, 2, 3, 4]);
    }

    #[test]
    fn strip_only_tail_reference_blocks() {
        let text = "Answer body here.\n\n## References\n\n[1] fake.";
        assert_eq!(strip_model_references(text), "Answer body here.");
        let mid = "## References\n\nmentioned early then a long answer body continues here.";
        assert_eq!(strip_model_references(mid), mid);
    }

    #[test]
    fn references_list_only_cited_sources() {
        let chunks = vec![
            json!({"paper_id": "a", "title": "TA", "authors": null, "year": 2020, "doi": null}),
            json!({"paper_id": "b", "title": "TB", "authors": null, "year": 2021, "doi": null}),
        ];
        let refs = build_references(&chunks, "claim [2]");
        assert!(refs.contains("[2] TB. 2021."));
        assert!(!refs.contains("TA"));
    }
}
