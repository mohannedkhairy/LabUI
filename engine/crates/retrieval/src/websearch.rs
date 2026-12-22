//! Web search augmentation (port of retrieval/web_search.py semantics).
//! Python uses ddgs multi-backend; the Rust engine queries DuckDuckGo's HTML
//! and Lite endpoints directly (plain query, no site: filter — the lesson of
//! the 2026-12-04 fix), fetches 3x candidates, ranks academic domains first,
//! and takes one paced retry. Live results differ by backend by nature; the
//! contract (index/title/url/snippet + ranking rules) is identical.

use anyhow::Result;
use serde_json::{json, Value};

const BLOCKLIST: &[&str] = &[
    "linkedin.com", "facebook.com", "twitter.com", "x.com", "instagram.com", "reddit.com",
    "quora.com", "pinterest.com", "youtube.com", "tiktok.com", "amazon.com", "ebay.com",
];

const ACADEMIC_DOMAINS: &[&str] = &[
    "arxiv.org", "pubmed.ncbi.nlm.nih.gov", "ncbi.nlm.nih.gov", "scholar.google.com",
    "semanticscholar.org", "sciencedirect.com", "springer.com", "wiley.com", "nature.com",
    "science.org", "acs.org", "rsc.org", "mdpi.com", "frontiersin.org", "tandfonline.com",
    "pubs.acs.org", "iopscience.iop.org", "researchgate.net", "academia.edu", "ssrn.com",
];

fn domain(url: &str) -> String {
    let netloc = url
        .split("://")
        .nth(1)
        .unwrap_or(url)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("");
    let netloc = netloc.split('@').next_back().unwrap_or(netloc);
    let netloc = netloc.split(':').next().unwrap_or(netloc);
    netloc.strip_prefix("www.").unwrap_or(netloc).to_string()
}

fn score(url: &str) -> u8 {
    let dom = domain(url);
    if ACADEMIC_DOMAINS.contains(&dom.as_str()) {
        2
    } else if ACADEMIC_DOMAINS.iter().any(|a| dom.ends_with(a)) {
        1
    } else {
        0
    }
}

/// Decode DDG redirect hrefs (/l/?uddg=<urlencoded>) to the target URL.
fn resolve_href(href: &str) -> String {
    if let Some(pos) = href.find("uddg=") {
        let enc = &href[pos + 5..];
        let enc = enc.split('&').next().unwrap_or(enc);
        return urldecode(enc);
    }
    href.to_string()
}

fn urldecode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                if let Ok(b) = u8::from_str_radix(hex, 16) {
                    out.push(b);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn strip_tags(s: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#x27;", "'")
        .replace("&nbsp;", " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

struct RawResult {
    title: String,
    href: String,
    body: String,
}

fn parse_html(html: &str) -> Vec<RawResult> {
    let link_re = fancy_regex::Regex::new(
        r#"<a[^>]*class="result__a"[^>]*href="([^"]+)"[^>]*>(.*?)</a>"#,
    )
    .unwrap();
    let snip_re =
        fancy_regex::Regex::new(r#"<a[^>]*class="result__snippet"[^>]*>(.*?)</a>"#).unwrap();
    let links: Vec<(String, String)> = link_re
        .captures_iter(html)
        .flatten()
        .map(|c| {
            (
                resolve_href(&c[1]),
                strip_tags(&c[2]),
            )
        })
        .collect();
    let snippets: Vec<String> = snip_re
        .captures_iter(html)
        .flatten()
        .map(|c| strip_tags(&c[1]))
        .collect();
    links
        .into_iter()
        .enumerate()
        .map(|(i, (href, title))| RawResult {
            title,
            href,
            body: snippets.get(i).cloned().unwrap_or_default(),
        })
        .collect()
}

fn parse_lite(html: &str) -> Vec<RawResult> {
    // Lite layout: result links are <a rel="nofollow" href="..."> in table rows,
    // snippets follow in the next row's <td class="result-snippet">.
    let link_re =
        fancy_regex::Regex::new(r#"<a rel="nofollow" href="([^"]+)"[^>]*>(.*?)</a>"#).unwrap();
    let snip_re =
        fancy_regex::Regex::new(r#"<td class="result-snippet"[^>]*>(.*?)</td>"#).unwrap();
    let links: Vec<(String, String)> = link_re
        .captures_iter(html)
        .flatten()
        .map(|c| (resolve_href(&c[1]), strip_tags(&c[2])))
        .collect();
    let snippets: Vec<String> = snip_re
        .captures_iter(html)
        .flatten()
        .map(|c| strip_tags(&c[1]))
        .collect();
    links
        .into_iter()
        .enumerate()
        .map(|(i, (href, title))| RawResult {
            title,
            href,
            body: snippets.get(i).cloned().unwrap_or_default(),
        })
        .collect()
}

pub async fn web_search(query: &str, max_results: usize) -> Result<Vec<Value>> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .user_agent("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0 Safari/537.36")
        .build()?;
    let mut raw: Vec<RawResult> = Vec::new();
    for attempt in 0..2 {
        let url = if attempt == 0 {
            format!("https://html.duckduckgo.com/html/?q={}", urlencode(query))
        } else {
            format!("https://lite.duckduckgo.com/lite/?q={}", urlencode(query))
        };
        match client.get(&url).send().await {
            Ok(resp) if resp.status().is_success() => {
                let text = resp.text().await.unwrap_or_default();
                raw = if attempt == 0 { parse_html(&text) } else { parse_lite(&text) };
                if !raw.is_empty() {
                    break;
                }
            }
            Ok(resp) => tracing::warn!("web search attempt {attempt}: HTTP {}", resp.status()),
            Err(e) => tracing::warn!("web search attempt {attempt} failed: {e}"),
        }
        if attempt == 0 {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
    }
    if raw.is_empty() {
        tracing::error!("web search returned no results for {query:?}");
        return Ok(vec![]);
    }
    let mut filtered: Vec<RawResult> = raw
        .into_iter()
        // Some engines return a redirect path of their own instead of an address.
        .filter(|r| r.href.trim().starts_with("https://") || r.href.trim().starts_with("http://"))
        .filter(|r| !BLOCKLIST.contains(&domain(&r.href).as_str()))
        .collect();
    // Stable sort desc by academic score, like Python's list.sort(key, reverse).
    filtered.sort_by(|a, b| score(&b.href).cmp(&score(&a.href)));
    Ok(filtered
        .into_iter()
        .take(max_results)
        .enumerate()
        .map(|(i, r)| {
            json!({
                "index": i + 1,
                "title": r.title.trim(),
                "url": r.href.trim(),
                "snippet": r.body.trim(),
            })
        })
        .collect())
}

fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_strips_www_without_mangling() {
        assert_eq!(domain("https://www.wiley.com/x"), "wiley.com");
        assert_eq!(domain("https://pubs.acs.org/doi/1"), "pubs.acs.org");
    }

    #[test]
    fn academic_ranking_prefers_exact_then_subdomain() {
        assert_eq!(score("https://arxiv.org/abs/1"), 2);
        // www. is stripped before matching (Python _domain), so exact hit = 2.
        assert_eq!(score("https://www.nature.com/articles/x"), 2);
        assert_eq!(score("https://link.springer.com/article/x"), 1);
        assert_eq!(score("https://example.com"), 0);
    }

    #[test]
    fn uddg_redirect_decodes() {
        assert_eq!(
            resolve_href("//duckduckgo.com/l/?uddg=https%3A%2F%2Farxiv.org%2Fabs%2F1234&rut=x"),
            "https://arxiv.org/abs/1234"
        );
    }
}