//! Graph arm: topic vocabulary matching + kg_mentions candidate passages.
//! Port of retrieval/knowledge.py (normalize/_alias_expression/topic_matches/
//! candidate_chunks). Vocabulary exported from knowledge_topics.py TOPICS
//! (curated code data, not user data) into topics.json.

use std::collections::HashMap;
use std::path::Path;

use anyhow::Result;
use fancy_regex::Regex;
use labui_core::Config;
use rusqlite::Connection;
use serde::Deserialize;
use unicode_normalization::UnicodeNormalization;

#[derive(Deserialize)]
struct Topic {
    id: String,
    #[allow(dead_code)]
    name: String,
    #[allow(dead_code)]
    category: String,
    aliases: Vec<String>,
}

const TOPICS_JSON: &str = include_str!("../topics.json");

pub fn normalize(value: &str) -> String {
    let nfkc: String = value.nfkc().collect();
    let lower = nfkc.to_lowercase();
    let dashed: String = lower
        .chars()
        .map(|c| if matches!(c, '‐' | '‑' | '‒' | '–' | '—' | '−') { '-' } else { c })
        .collect();
    dashed.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Python re.escape equivalent for the characters Python escapes (incl. &~#
/// and whitespace), then space/hyphen become [\s-]+ like _alias_expression.
fn alias_expression(value: &str) -> String {
    let norm = normalize(value);
    let mut escaped = String::new();
    for c in norm.chars() {
        if "()[]{}?*+-|^$\\.&~# \t\n\r\u{b}\u{c}".contains(c) {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    escaped.replace("\\ ", "[\\s-]+").replace("\\-", "[\\s-]+")
}

pub struct TopicMatcher {
    combined: Regex,
    aliases: Vec<(Regex, Vec<String>)>,
}

impl TopicMatcher {
    pub fn new() -> Result<Self> {
        let topics: Vec<Topic> = serde_json::from_str(TOPICS_JSON)?;
        // expression -> topic ids, insertion-ordered like Python's defaultdict.
        let mut expr_ids: Vec<(String, Vec<String>)> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();
        for t in &topics {
            let mut names = t.aliases.clone();
            names.push(t.name.clone());
            for alias in names {
                let expr = alias_expression(&alias);
                match index.get(&expr) {
                    Some(&i) => {
                        if !expr_ids[i].1.contains(&t.id) {
                            expr_ids[i].1.push(t.id.clone());
                        }
                    }
                    None => {
                        index.insert(expr.clone(), expr_ids.len());
                        expr_ids.push((expr, vec![t.id.clone()]));
                    }
                }
            }
        }
        let mut sorted: Vec<&(String, Vec<String>)> = expr_ids.iter().collect();
        sorted.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
        let combined = Regex::new(&format!(
            r"(?<!\w)(?:{})(?!\w)",
            sorted.iter().map(|(e, _)| e.as_str()).collect::<Vec<_>>().join("|")
        ))?;
        let aliases = expr_ids
            .iter()
            .map(|(e, ids)| Ok((Regex::new(&format!("^(?:{e})$"))?, ids.clone())))
            .collect::<Result<Vec<_>>>()?;
        Ok(Self { combined, aliases })
    }

    /// extract_findings.canonical_label: replace alias matches with
    /// "{concept:<min topic id>}" so comparison keys join spellings.
    pub fn replace_concepts(&self, text: &str) -> String {
        self.combined
            .replace_all(text, |caps: &fancy_regex::Captures| {
                let matched = caps.get(0).unwrap().as_str();
                for (re, ids) in &self.aliases {
                    if re.is_match(matched).unwrap_or(false) {
                        let min = ids.iter().min().cloned().unwrap_or_default();
                        return format!("{{concept:{min}}}");
                    }
                }
                matched.to_string()
            })
            .to_string()
    }

    /// topic_id -> first match position (Python dict insertion order).
    pub fn topic_matches(&self, text: &str) -> Vec<(String, usize)> {
        let norm = normalize(text);
        let mut found: Vec<(String, usize)> = Vec::new();
        let mut seen: HashMap<String, usize> = HashMap::new();
        let (mut last, mut position) = (0, 0);
        for m in self.combined.find_iter(&norm).flatten() {
            // Regex offsets are UTF-8 bytes; the map and Python use characters.
            position += norm[last..m.start()].chars().count();
            last = m.start();
            let matched = m.as_str();
            for (re, ids) in &self.aliases {
                if re.is_match(matched).unwrap_or(false) {
                    for id in ids {
                        seen.entry(id.clone()).or_insert_with(|| {
                            found.push((id.clone(), position));
                            position
                        });
                    }
                    break;
                }
            }
        }
        found
    }
}

/// knowledge.candidate_chunks: bounded passages for matching topics, scoped
/// before the limit, per-paper cap 3, validated against the source index.
pub fn candidate_chunks(
    cfg: &Config,
    source: &Connection,
    query: &str,
    limit: usize,
    paper_ids: Option<&[String]>,
) -> Result<Vec<String>> {
    let matcher = TopicMatcher::new()?;
    let topics = matcher.topic_matches(query);
    let kpath = cfg.knowledge_db_path();
    if topics.is_empty() || !Path::new(&kpath).exists() {
        return Ok(vec![]);
    }
    let conn = labui_core::db::open_readonly(&kpath)?;
    let mut topic_ids: Vec<String> = topics.into_iter().map(|(id, _)| id).collect();
    topic_ids.sort();
    let mut sql = format!(
        "SELECT chunk_id,paper_id,COUNT(DISTINCT topic_id) matches,MAX(strength) score FROM kg_mentions WHERE topic_id IN ({}) AND chunk_id!=''",
        topic_ids.iter().map(|_| "?").collect::<Vec<_>>().join(",")
    );
    let mut params: Vec<Box<dyn rusqlite::types::ToSql>> =
        topic_ids.iter().map(|t| Box::new(t.clone()) as Box<dyn rusqlite::types::ToSql>).collect();
    if let Some(sel) = paper_ids {
        sql += &format!(" AND paper_id IN ({})", sel.iter().map(|_| "?").collect::<Vec<_>>().join(","));
        for id in sel {
            params.push(Box::new(id.clone()));
        }
    }
    sql += " GROUP BY chunk_id,paper_id ORDER BY matches DESC,score DESC,chunk_id LIMIT ?";
    params.push(Box::new((limit * 10).max(50) as i64));
    let mut stmt = conn.prepare(&sql)?;
    let refs: Vec<&dyn rusqlite::types::ToSql> = params.iter().map(|p| p.as_ref()).collect();
    let rows: Vec<(String, String)> = stmt
        .query_map(refs.as_slice(), |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<std::result::Result<Vec<_>, _>>()?;

    let mut ids: Vec<String> = Vec::new();
    let mut per_paper: HashMap<String, usize> = HashMap::new();
    for (chunk_id, paper_id) in rows {
        let n = per_paper.entry(paper_id).or_insert(0);
        if *n < 3 {
            ids.push(chunk_id);
            *n += 1;
            if ids.len() >= limit {
                break;
            }
        }
    }
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let sql = format!(
        "SELECT chunk_id FROM chunks WHERE chunk_id IN ({})",
        ids.iter().map(|_| "?").collect::<Vec<_>>().join(",")
    );
    let mut stmt = source.prepare(&sql)?;
    let refs: Vec<&dyn rusqlite::types::ToSql> = ids.iter().map(|s| s as &dyn rusqlite::types::ToSql).collect();
    let valid: std::collections::HashSet<String> = stmt
        .query_map(refs.as_slice(), |r| r.get::<_, String>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?
        .into_iter()
        .collect();
    Ok(ids.into_iter().filter(|id| valid.contains(id)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_matches_python_rules() {
        assert_eq!(normalize("  CO₂\t Nanobubbles – Stability "), "co2 nanobubbles - stability");
    }

    #[test]
    fn topic_match_finds_aliases_and_forms() {
        let m = TopicMatcher::new().unwrap();
        let hits = m.topic_matches("How does ionic strength affect bulk nanobubbles?");
        let ids: Vec<&str> = hits.iter().map(|(i, _)| i.as_str()).collect();
        assert!(ids.contains(&"electrolytes"), "{ids:?}");
        assert!(ids.contains(&"bulk-nanobubbles"), "{ids:?}");
    }

    #[test]
    fn no_match_on_unrelated_text() {
        let m = TopicMatcher::new().unwrap();
        assert!(m.topic_matches("quantum computing error correction").is_empty());
    }
}
