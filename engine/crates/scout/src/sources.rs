//! Public metadata adapters; dates retain source precision, never invented days.
use anyhow::{bail, Result};
use chrono::NaiveDate;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::LazyLock;

pub const SOURCES: [&str; 3] = ["Crossref", "Europe PMC", "arXiv"];
pub const DEFAULT_TERMS: [&str; 4] = ["nanobubble", "nano bubbles", "ultrafine bubbles", "ultra fine bubbles"];
static TOPIC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(?:nano(?:[\s\-‐‑–—]+gas[\s\-‐‑–—]+|[\s\-‐‑–—]*)|ultra[\s\-‐‑–—]*fine[\s\-‐‑–—]+(?:gas[\s\-‐‑–—]+)?)bubbles?\b").unwrap());

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Paper {
    pub source: String,
    pub source_id: String,
    pub title: String,
    pub authors: Vec<String>,
    pub abstract_text: String,
    pub journal: String,
    pub published: String,
    pub doi: String,
    pub url: String,
    pub kind: String,
}

impl Paper {
    pub fn relevant(&self) -> bool {
        !self.title.trim().is_empty() && (TOPIC.is_match(&self.title) || TOPIC.is_match(&self.abstract_text))
    }
    pub fn relevant_for(&self, terms: &[String]) -> bool {
        if default_terms(terms) { return self.relevant(); }
        if self.title.trim().is_empty() { return false; }
        terms.iter().any(|term| {
            let words = term.split_whitespace().map(regex::escape).collect::<Vec<_>>().join(r"[\s\-‐‑–—]+");
            Regex::new(&format!(r"(?i)(?:^|[^\p{{L}}\p{{N}}]){words}(?:$|[^\p{{L}}\p{{N}}])"))
                .is_ok_and(|pattern| pattern.is_match(&self.title) || pattern.is_match(&self.abstract_text))
        })
    }
}

pub fn default_terms(terms: &[String]) -> bool {
    terms.iter().map(String::as_str).eq(DEFAULT_TERMS)
}
/// Treat user entries as literal phrases, never executable source query syntax.
pub fn validate_terms(terms: Vec<String>) -> Result<Vec<String>> {
    anyhow::ensure!((1..=12).contains(&terms.len()), "Enter 1–12 scout search phrases");
    let mut clean = Vec::new();
    for term in terms {
        anyhow::ensure!(!term.chars().any(char::is_control), "Search phrases must not contain control characters");
        let term = term.split_whitespace().collect::<Vec<_>>().join(" ");
        anyhow::ensure!((1..=120).contains(&term.chars().count())
            && term.chars().any(char::is_alphanumeric)
            && term.chars().all(|c| c.is_alphanumeric() || c == ' ' || "-+&/.'".contains(c)),
            "Use short literal phrases (1–120 characters), not query operators, quotes or wildcards");
        if !clean.iter().any(|old: &String| old.to_lowercase() == term.to_lowercase()) { clean.push(term); }
    }
    Ok(clean)
}
pub fn pmc_query(terms: &[String], since: &str, until: &str) -> String {
    let expression = if default_terms(terms) {
        r#"nanobubble* OR "nano bubbles" OR "ultrafine bubbles" OR "ultra fine bubbles""#.to_string()
    } else { terms.iter().map(|t| format!("\"{t}\"")).collect::<Vec<_>>().join(" OR ") };
    format!("({expression}) AND FIRST_PDATE:[{since} TO {until}]")
}
pub fn arxiv_query(terms: &[String], since: &str, until: &str) -> String {
    let expression = if default_terms(terms) {
        r#"all:nanobubble OR all:nanobubbles OR all:"nano bubbles" OR all:"ultrafine bubbles" OR all:"ultra fine bubbles""#.to_string()
    } else { terms.iter().map(|t| format!("all:\"{t}\"")).collect::<Vec<_>>().join(" OR ") };
    format!("({expression}) AND submittedDate:[{}0000 TO {}2359]", since.replace('-', ""), until.replace('-', ""))
}

pub fn plain(s: &str) -> String {
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
    let stripped = TAG.replace_all(s, " ");
    let decoded = html_escape::decode_html_entities(&stripped);
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn safe_url(s: &str) -> String {
    reqwest::Url::parse(s).ok().filter(|u|
        matches!(u.scheme(), "http" | "https") && u.host_str().is_some()
            && u.username().is_empty() && u.password().is_none()
    ).map(|_| s.to_string()).unwrap_or_default()
}

pub fn normalize_doi(s: &str) -> String {
    static PREFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:https?://(?:dx\.)?doi\.org/|doi:\s*)").unwrap());
    static DOI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^10\.\d{4,9}/\S+$").unwrap());
    let s = percent_encoding::percent_decode_str(s).decode_utf8_lossy().trim().to_lowercase();
    let s = PREFIX.replace(&s, "");
    if DOI.is_match(&s) { s.into_owned() } else { String::new() }
}

pub fn source_date(s: &str) -> String {
    let s: String = s.chars().take(10).collect();
    let full = match s.len() {
        10 => s.clone(), 7 => format!("{s}-01"), 4 => format!("{s}-01-01"), _ => return String::new(),
    };
    if labui_lab::is_iso_day(&full) && NaiveDate::parse_from_str(&full,"%Y-%m-%d").is_ok() { s } else { String::new() }
}

fn string(v: &Value, key: &str) -> String { v[key].as_str().unwrap_or("").into() }
fn arr(v: &Value) -> &[Value] { v.as_array().map(Vec::as_slice).unwrap_or(&[]) }
fn doi_url(doi: &str) -> String {
    let encoded: String = doi.chars().map(|c| {
        if c.is_ascii_alphanumeric() || "-._~/".contains(c) { c.to_string() }
        else { c.to_string().as_bytes().iter().map(|b| format!("%{b:02X}")).collect() }
    }).collect();
    format!("https://doi.org/{encoded}")
}

pub fn crossref_paper(v: &Value) -> Option<Paper> {
    let kind = v["type"].as_str().unwrap_or("");
    if !["journal-article","proceedings-article","posted-content","book-chapter"].contains(&kind) { return None; }
    let published = ["published-online","posted","published","published-print","issued"].iter().find_map(|k| {
        let parts = v[k]["date-parts"][0].as_array()?;
        let year = parts.first()?.as_i64()?;
        let mut date = year.to_string();
        for p in parts.iter().skip(1).take(2) { date += &format!("-{:02}",p.as_i64()?); }
        let date = source_date(&date);
        (!date.is_empty()).then_some(date)
    }).unwrap_or_default();
    let doi = normalize_doi(&string(v,"DOI"));
    Some(Paper {
        source: "Crossref".into(), source_id: doi.clone(),
        title: plain(v["title"][0].as_str().unwrap_or("")),
        authors: arr(&v["author"]).iter().map(|a|
            plain(a["name"].as_str().unwrap_or(&format!("{} {}",string(a,"given"),string(a,"family"))))
        ).collect(),
        abstract_text: plain(&string(v,"abstract")),
        journal: plain(v["container-title"][0].as_str().unwrap_or("")),
        published, url: if doi.is_empty() { safe_url(&string(v,"URL")) } else { doi_url(&doi) },
        doi, kind: if kind == "posted-content" { "preprint" } else { kind }.into(),
    })
}

pub fn pmc_paper(v: &Value) -> Paper {
    let doi = normalize_doi(&string(v,"doi"));
    let source_id = format!("{}/{}",string(v,"source"),string(v,"id"));
    Paper {
        source: "Europe PMC".into(), source_id: source_id.clone(),
        title: plain(&string(v,"title")), abstract_text: plain(&string(v,"abstractText")),
        authors: arr(&v["authorList"]["author"]).iter().map(|a| plain(&string(a,"fullName"))).collect(),
        journal: plain(v["journalInfo"]["journal"]["title"].as_str().unwrap_or("")),
        published: source_date(&string(v,"firstPublicationDate")),
        url: if doi.is_empty() { format!("https://europepmc.org/article/{source_id}") } else { doi_url(&doi) },
        doi, kind: if v["source"] == "PPR" { "preprint" } else { "article" }.into(),
    }
}

#[derive(Deserialize)]
struct Feed {
    #[serde(rename = "totalResults")]
    total: usize,
    #[serde(rename = "entry", default)]
    entries: Vec<Entry>,
}
#[derive(Deserialize)]
struct Entry {
    id: String,
    #[serde(default)] title: String,
    #[serde(default)] summary: String,
    #[serde(default)] published: String,
    #[serde(rename = "author", default)] authors: Vec<Author>,
}
#[derive(Deserialize)]
struct Author { #[serde(default)] name: String }

pub fn arxiv_papers(xml: &str) -> Result<(usize, Vec<Paper>)> {
    let feed: Feed = quick_xml::de::from_str(xml)?;
    let mut papers = Vec::new();
    static VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"v\d+$").unwrap());
    for e in feed.entries {
        if e.id.contains("/api/errors") { bail!("arXiv returned an API error"); }
        let id = VERSION.replace(e.id.split("/abs/").last().unwrap_or(""), "").into_owned();
        papers.push(Paper { source: "arXiv".into(), source_id: id.clone(), title: plain(&e.title),
            abstract_text: plain(&e.summary), authors: e.authors.iter().map(|a| plain(&a.name)).collect(),
            published: source_date(&e.published), url: format!("https://arxiv.org/abs/{id}"), kind: "preprint".into(),
            ..Default::default() });
    }
    Ok((feed.total, papers))
}

pub struct SourceClient { pub http: reqwest::Client }
impl SourceClient {
    async fn get(&self, url: &str, params: &[(&str, String)], heartbeat: &impl Fn() -> Result<()>) -> Result<reqwest::Response> {
        for attempt in 0..3u32 {
            heartbeat()?;
            match self.http.get(url).query(params).send().await {
                Ok(r) => {
                    let retry = [429,500,502,503,504].contains(&r.status().as_u16());
                    if !retry || attempt == 2 { return Ok(r.error_for_status()?); }
                    let wait = r.headers().get("Retry-After").and_then(|v| v.to_str().ok())
                        .and_then(|s| s.parse::<f64>().ok()).unwrap_or((1 << attempt) as f64);
                    if !wait.is_finite() || wait > 30.0 { return Ok(r.error_for_status()?); }
                    tokio::time::sleep(std::time::Duration::from_secs_f64(wait.max(1.0))).await;
                }
                Err(e) => {
                    if attempt == 2 { return Err(e.into()); }
                    tokio::time::sleep(std::time::Duration::from_secs(1 << attempt)).await;
                }
            }
        }
        unreachable!()
    }

    /// Consume each page before fetching the next: partial source failures must
    /// not discard already-discovered papers.
    pub async fn scan(&self, source: &str, since: &str, until: &str,
        heartbeat: impl Fn() -> Result<()>, mut save: impl FnMut(Paper) -> Result<()>) -> Result<()> {
        self.scan_terms(source, since, until, &DEFAULT_TERMS.map(str::to_string), heartbeat, &mut save).await
    }
    pub async fn scan_terms(&self, source: &str, since: &str, until: &str, terms: &[String],
        heartbeat: impl Fn() -> Result<()>, mut save: impl FnMut(Paper) -> Result<()>) -> Result<()> {
        let terms = validate_terms(terms.to_vec())?;
        if source == "Crossref" {
            for term in &terms {
                let mut cursor = "*".to_string();
                let mut complete = false;
                for _ in 0..20 {
                    let v: Value = self.get("https://api.crossref.org/works", &[
                        ("query",term.clone()),("rows","100".into()),("cursor",cursor.clone()),
                        ("filter",format!("from-pub-date:{since},until-pub-date:{until}")),
                    ], &heartbeat).await?.json().await?;
                    let msg = &v["message"];
                    let items = msg["items"].as_array().ok_or_else(|| anyhow::anyhow!("Crossref response missing items"))?;
                    for item in items { if let Some(p) = crossref_paper(item) { save(p)?; } }
                    if items.len() < 100 { complete = true; break; }
                    let next = string(msg,"next-cursor");
                    if next.is_empty() || next == cursor { bail!("Crossref pagination stopped before all results were retrieved"); }
                    cursor = next;
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                }
                if !complete { bail!("Crossref page limit reached; coverage is incomplete"); }
            }
        } else if source == "Europe PMC" {
            let mut cursor = "*".to_string();
            let mut fetched = 0;
            for _ in 0..20 {
                let v: Value = self.get("https://www.ebi.ac.uk/europepmc/webservices/rest/search",&[
                    ("query",pmc_query(&terms,since,until)),
                    ("format","json".into()),("resultType","core".into()),("pageSize","100".into()),("cursorMark",cursor.clone()),
                ],&heartbeat).await?.json().await?;
                let items = v["resultList"]["result"].as_array().ok_or_else(|| anyhow::anyhow!("Europe PMC response missing results"))?;
                fetched += items.len();
                for item in items { save(pmc_paper(item))?; }
                let total = v["hitCount"].as_u64().or_else(|| v["hitCount"].as_str().and_then(|s| s.parse().ok()))
                    .ok_or_else(|| anyhow::anyhow!("Europe PMC response missing hitCount"))? as usize;
                if fetched >= total { return Ok(()); }
                let next = string(&v,"nextCursorMark");
                if items.is_empty() || next.is_empty() || next == cursor { bail!("Europe PMC pagination stopped before all results were retrieved"); }
                cursor = next;
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            }
            bail!("Europe PMC page limit reached; coverage is incomplete");
        } else if source == "arXiv" {
            for page in 0..20 {
                let xml = self.get("https://export.arxiv.org/api/query",&[
                    ("search_query",arxiv_query(&terms,since,until)),
                    ("start",(page * 100).to_string()),("max_results","100".into()),
                    ("sortBy","submittedDate".into()),("sortOrder","ascending".into()),
                ],&heartbeat).await?.text().await?;
                let (total,papers) = arxiv_papers(&xml)?;
                let empty = papers.is_empty();
                for paper in papers { save(paper)?; }
                if (page + 1)*100 >= total { return Ok(()); }
                if empty { bail!("arXiv pagination returned an empty page before completion"); }
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            }
            bail!("arXiv page limit reached; coverage is incomplete");
        } else { bail!("Unknown scout source"); }
        Ok(())
    }
}
