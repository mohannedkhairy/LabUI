//! Try both journal identifiers before declaring an article refresh empty.
use super::corpus;
use anyhow::{bail, ensure, Result};
use serde_json::Value;

fn normalize_issn(value: &str) -> Option<String> {
    let value = value.trim().to_ascii_uppercase();
    let bytes = value.as_bytes();
    if !(bytes.len() == 8 || (bytes.len() == 9 && bytes[4] == b'-')) {
        return None;
    }
    let digits = value.replace('-', "");
    if digits.len() != 8 || !digits.is_ascii() || !digits[..7].bytes().all(|v| v.is_ascii_digit())
        || !matches!(digits.as_bytes()[7], b'0'..=b'9' | b'X') {
        return None;
    }
    Some(format!("{}-{}", &digits[..4], &digits[4..]))
}

pub fn issns(journal: &Value) -> Vec<String> {
    let mut ids = ["issn_electronic", "issn_print"].iter()
        .filter_map(|key| normalize_issn(journal[key].as_str()?)).collect::<Vec<_>>();
    ids.dedup();
    ids
}

pub async fn recent_articles(
    http: &reqwest::Client, ids: &[String], source: &str, months: i64, limit: usize, last_refresh: Option<&str>,
) -> Result<(Vec<Value>, Vec<String>)> {
    ensure!(!ids.is_empty(), "No valid ISSN configured");
    let mut notes = vec![];
    let mut pending = vec![];
    let mut newest = String::new();
    if source != "crossref" {
        for issn in ids {
            let mut articles = match corpus::fetch_openalex(http, issn, months, limit, true).await {
                Ok(articles) => articles,
                Err(e) => {
                    notes.push(format!("OpenAlex {issn}: {e}"));
                    continue;
                }
            };
            let coverage = if articles.is_empty() { None } else {
                corpus::coverage(http, issn, months).await
            };
            if coverage.is_none_or(|v| v < 0.6) {
                match corpus::fetch_openalex(http, issn, months, limit, false).await {
                    Ok(more) if !more.is_empty() => {
                        let ratio = coverage.map(|v| format!("{:.0}%", v*100.))
                            .unwrap_or_else(|| "unknown".into());
                        notes.push(format!("OpenAlex abstract coverage {ratio}, included title-only results"));
                        articles.extend(more);
                    }
                    Ok(_) => (),
                    Err(e) => notes.push(format!("OpenAlex title-only lookup {issn}: {e}")),
                }
            }
            if !articles.is_empty() {
                // Keep older records while checking for newer publisher deposits.
                newest = articles.iter().filter_map(|a| a["published_date"].as_str())
                    .max().unwrap_or_default().to_owned();
                if last_refresh.and_then(|s| s.get(..10)).is_none_or(|date| newest.as_str() >= date) {
                    return Ok((articles, notes));
                }
                pending = articles;
                break;
            }
            notes.push(format!("OpenAlex {issn}: no recent articles"));
        }
    }
    for issn in ids {
        match corpus::fetch_crossref(http, issn, months, limit).await {
            Ok(articles) if !pending.is_empty() => {
                let count = pending.len();
                pending.extend(articles.into_iter().filter(|a|
                    a["published_date"].as_str().is_some_and(|date| date > newest.as_str())));
                if pending.len() > count {
                    notes.push(format!("Crossref supplied newer articles for {issn}"));
                    return Ok((pending, notes));
                }
            }
            Ok(articles) if !articles.is_empty() => {
                if !notes.is_empty() || source != "crossref" {
                    notes.push(format!("Used Crossref {issn}"));
                }
                return Ok((articles, notes));
            }
            Ok(_) => notes.push(format!("Crossref {issn}: no recent articles")),
            Err(e) => notes.push(format!("Crossref {issn}: {e}")),
        }
    }
    if !pending.is_empty() {
        return Ok((pending, notes));
    }
    bail!("{}", notes.join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn both_issns_normalized_and_deduplicated() {
        let mut journal = json!({"issn_electronic":" 1234567x ","issn_print":"0000-1111"});
        assert_eq!(issns(&journal), ["1234-567X", "0000-1111"]);
        journal["issn_electronic"] = json!("00001111");
        assert_eq!(issns(&journal), ["0000-1111"]);
        journal["issn_electronic"] = json!("bad");
        assert_eq!(issns(&journal), ["0000-1111"]);
    }
}
