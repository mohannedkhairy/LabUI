//! Draft audit — port of the skill bundle's `scripts/audit_draft.py`.
//!
//! The report shape and thresholds are kept identical so the writing page can
//! show the same flags the Python app shows. Rates are per 1,000 words; a flag
//! means "justify this", not "delete it".

use std::sync::OnceLock;

use fancy_regex::Regex;
use serde_json::{json, Value};
use unicode_normalization::UnicodeNormalization;

type Bound = Option<f64>;

struct Marker {
    label: &'static str,
    pattern: &'static str,
    low: Bound,
    high: Bound,
}

const GLOBAL: &[Marker] = &[
    Marker { label: "However", pattern: r"\bhowever\b", low: Some(0.6), high: Some(2.6) },
    Marker { label: "Thus/Therefore/Hence", pattern: r"\b(thus|therefore|hence)\b", low: Some(0.8), high: Some(3.6) },
    Marker { label: "Moreover", pattern: r"\bmoreover\b", low: Some(0.0), high: Some(0.7) },
    Marker { label: "Furthermore", pattern: r"\bfurthermore\b", low: Some(0.0), high: Some(0.7) },
    Marker { label: "Additionally", pattern: r"\badditionally\b", low: Some(0.0), high: Some(0.10) },
    Marker { label: "Notably", pattern: r"\bnotably\b", low: Some(0.0), high: Some(0.12) },
    Marker { label: "Importantly", pattern: r"\bimportantly\b", low: Some(0.0), high: Some(0.10) },
    Marker { label: "It is worth/important to note", pattern: r"it (is|should be) (worth|important to) (not|ment)", low: Some(0.0), high: Some(0.10) },
    Marker { label: "Interestingly", pattern: r"\binterestingly\b", low: Some(0.0), high: Some(0.30) },
    Marker { label: "em dash", pattern: "\u{2014}", low: Some(0.0), high: Some(0.15) },
    Marker { label: "semicolon", pattern: ";", low: Some(0.2), high: Some(2.0) },
    Marker { label: "may/might/could", pattern: r"\b(may|might|could)\b", low: Some(1.0), high: Some(4.0) },
    Marker { label: "suggest*", pattern: r"\bsuggest", low: Some(0.2), high: Some(1.8) },
    Marker { label: "indicat*", pattern: r"\bindicat", low: Some(0.2), high: Some(1.6) },
    Marker { label: "demonstrat*", pattern: r"\bdemonstrat", low: Some(0.0), high: Some(0.9) },
    Marker { label: "confirm*", pattern: r"\bconfirm", low: Some(0.0), high: Some(0.8) },
    Marker { label: "we/our", pattern: r"\b(we|our)\b", low: Some(1.0), high: Some(8.0) },
    Marker { label: "was/were + participle", pattern: r"\bw(as|ere)\s+\w+ed\b", low: Some(1.0), high: None },
    Marker { label: "significant(ly)", pattern: r"\bsignificant", low: Some(0.0), high: Some(1.3) },
    Marker { label: "crucial/critical/essential", pattern: r"\b(crucial|critical|essential)\b", low: Some(0.0), high: Some(1.0) },
    Marker { label: "novel", pattern: r"\bnovel\b", low: Some(0.0), high: Some(0.25) },
];

const HARD_PATTERNS: &[(&str, &str)] = &[
    (
        "banned vocabulary",
        r"\b(robust|delve|delving|realm|landscape|tapestry|testament|showcase|showcasing|multifaceted|intricate|meticulous|pivotal|underscore|underscores|underscoring|holistic|seamless|myriad|plethora|burgeoning|utilize|utilizing|elucidate|leverage|leveraging|groundbreaking|cutting-edge|transformative|paradigm shift)\b",
    ),
    (
        "vague attribution",
        r"\b(studies (have )?show|research suggests|experts (believe|agree)|it is widely (accepted|believed|known)|many researchers)\b",
    ),
    (
        "participial tail",
        r",\s+(highlighting|underscoring|reflecting|showcasing|emphasizing|demonstrating|illustrating|revealing|providing|offering)\b",
    ),
    (
        "false contrast",
        r"\b(not (just|merely|simply|only) [^.;]{0,60}?(\bbut\b|,\s*(it|they|this|these|that)\s+\w+))",
    ),
    (
        "throat-clearing opener",
        r"(in recent years|in today's|with the advent of|when it comes to|at its core|it is well known that)",
    ),
];

const SPLIT_PATTERN: &str = concat!(
    r"(?<!\bet al)(?<!\bFig)(?<!\bEq)(?<!\bRef)(?<!\be\.g)(?<!\bi\.e)",
    r"(?<!\bcf)(?<!\bvs)(?<!\bapprox)(?<!\bca)(?<!\bNo)",
    r#"(?<=[.!?])["')\]]?\s+(?=[A-Z("'])"#
);

fn cached(cell: &'static OnceLock<Regex>, pattern: &str, case_insensitive: bool) -> &'static Regex {
    cell.get_or_init(|| {
        let pat = if case_insensitive { format!("(?i){pattern}") } else { pattern.to_string() };
        Regex::new(&pat).expect("valid audit regex")
    })
}

fn split_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    cached(&R, SPLIT_PATTERN, false)
}
fn words_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    cached(&R, r"\b[A-Za-z][A-Za-z'-]*\b", false)
}

fn para_split_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    cached(&R, r"\n\s*\n", false)
}
fn whitespace_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    cached(&R, r"\s+", false)
}

fn count(pattern: &str, text: &str) -> usize {
    Regex::new(&format!("(?i){pattern}"))
        .map(|r| r.find_iter(text).filter_map(Result::ok).count())
        .unwrap_or(0)
}

fn sentence_words(s: &str) -> usize {
    s.split_whitespace().count()
}

pub fn sentences(text: &str) -> Vec<String> {
    split_re()
        .split(text)
        .filter_map(Result::ok)
        .map(|s| s.trim().to_string())
        .filter(|s| sentence_words(s) >= 3)
        .collect()
}

pub fn paragraphs(text: &str) -> Vec<String> {
    para_split_re()
        .split(text)
        .filter_map(Result::ok)
        .map(|p| p.trim().to_string())
        .filter(|p| sentence_words(p) >= 15)
        .collect()
}

fn verdict(value: f64, low: Bound, high: Bound) -> &'static str {
    if let Some(l) = low {
        if value < l {
            return "low";
        }
    }
    if let Some(h) = high {
        if value > h {
            return "high";
        }
    }
    "ok"
}

/// Python `round()` — half to even.
fn py_round(x: f64, digits: u32) -> f64 {
    let m = 10f64.powi(digits as i32);
    let scaled = x * m;
    let f = scaled.floor();
    let diff = scaled - f;
    let rounded = if (diff - 0.5).abs() < 1e-9 {
        if (f as i64) % 2 == 0 { f } else { f + 1.0 }
    } else {
        scaled.round()
    };
    rounded / m
}

fn median(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut v = values.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mid = v.len() / 2;
    if v.len() % 2 == 0 {
        (v[mid - 1] + v[mid]) / 2.0
    } else {
        v[mid]
    }
}

/// `statistics.quantiles(method="exclusive")`.
fn quantiles_exclusive(values: &[f64], n: usize) -> Vec<f64> {
    let mut data = values.to_vec();
    data.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let ld = data.len();
    if ld < 2 {
        return Vec::new();
    }
    let m = ld + 1;
    let mut out = Vec::new();
    for i in 1..n {
        let mut j = i * m / n;
        if j < 1 {
            j = 1;
        }
        if j > ld - 1 {
            j = ld - 1;
        }
        let delta = (i * m) as f64 - (j * n) as f64;
        let interpolated = (data[j - 1] * (n as f64 - delta) + data[j] * delta) / n as f64;
        out.push(interpolated);
    }
    out
}

fn truncate_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

fn context_around(text: &str, start: usize, end: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let a = start.saturating_sub(45).min(len);
    let b = (end + 45).min(len);
    let context: String = chars[a..b].iter().collect();
    whitespace_re()
        .replace_all(context.trim(), " ")
        .to_string()
}

/// Resolve against the exact same catalog, IDs and aliases used by export.
/// Count occurrences for density, while listing each missing key only once.
pub fn audit_draft(paths: &crate::Paths, text: &str, section: Option<&str>) -> crate::WResult<Value> {
    let tokens = crate::citation_tokens(text);
    let mut missing = std::collections::BTreeSet::new();
    let mut resolved = 0;
    if !tokens.is_empty() {
        let (_, numbers) = crate::catalog::bibliography(paths, std::iter::once(text))?;
        for (_, key) in tokens {
            if numbers.contains_key(key) { resolved += 1; } else { missing.insert(key); }
        }
    }
    let mut report = audit_with_keys(text, section, resolved);
    report["resolved_citations"] = json!(resolved);
    report["unresolved_keys"] = json!(missing);
    Ok(report)
}

pub fn audit_text(text: &str, section: Option<&str>) -> Value {
    audit_with_keys(text, section, crate::citation_tokens(text).len())
}

fn audit_with_keys(text: &str, section: Option<&str>, keys: usize) -> Value {
    let text: String = text.nfkc().collect();
    let words = words_re().find_iter(&text).filter_map(Result::ok).count();
    if words < 80 {
        return json!({
            "ok": false,
            "words": words,
            "error": format!("too short to audit ({words} words; need 80+)")
        });
    }

    let s = sentences(&text);
    let p = paragraphs(&text);
    let lengths: Vec<f64> = s.iter().map(|x| sentence_words(x) as f64).collect();
    let lengths = if lengths.is_empty() { vec![0.0] } else { lengths };
    let para_lengths: Vec<f64> = p.iter().map(|x| sentence_words(x) as f64).collect();

    let (q25, q50, q75, p90);
    if lengths.len() > 3 {
        let q = quantiles_exclusive(&lengths, 4);
        q25 = q[0];
        q50 = q[1];
        q75 = q[2];
    } else {
        q25 = lengths[0];
        q50 = median(&lengths);
        q75 = lengths[0];
    }
    if lengths.len() > 9 {
        p90 = quantiles_exclusive(&lengths, 10)[8];
    } else {
        p90 = lengths.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    }
    let pct_short = py_round(100.0 * lengths.iter().filter(|x| **x < 15.0).count() as f64 / lengths.len() as f64, 0);
    let pct_long = py_round(100.0 * lengths.iter().filter(|x| **x > 30.0).count() as f64 / lengths.len() as f64, 0);

    let mut notes: Vec<&str> = Vec::new();
    if pct_short < 8.0 {
        notes.push("Too few short sentences — the rhythm is uniform. Break some long ones.");
    }
    if pct_long < 12.0 {
        notes.push("Too few long sentences — the argument may be under-subordinated.");
    }
    if q75 - q25 < 10.0 {
        notes.push("Sentence lengths cluster too tightly (IQR < 10). This is the strongest single tell.");
    }

    let mut markers = Vec::new();
    for m in GLOBAL {
        let n = count(m.pattern, &text);
        let rate = py_round(1000.0 * n as f64 / words as f64, 2);
        markers.push(json!({
            "label": m.label,
            "n": n,
            "rate": rate,
            "low": m.low,
            "high": m.high,
            "verdict": verdict(rate, m.low, m.high)
        }));
    }

    let section_block = section.and_then(section_targets).map(|(name, rows)| {
        let mut out = Vec::new();
        let mut note: Option<&str> = None;
        for (label, pattern, lo, hi) in rows {
            let n = count(pattern, &text) + if label == "citations [n]" { keys } else { 0 };
            let rate = py_round(1000.0 * n as f64 / words as f64, 2);
            if label == "citations [n]" && n == 0 && lo.unwrap_or(0.0) > 0.0 {
                note = Some("No matching citation keys, bracketed or author-date citations found. If this draft uses ACS superscripts or reference-manager field codes, ignore that row.");
            }
            out.push(json!({
                "label": label,
                "n": n,
                "rate": rate,
                "low": lo,
                "high": hi,
                "verdict": verdict(rate, lo, hi)
            }));
        }
        json!({"name": name, "rows": out, "note": note})
    });

    let mut hard = Vec::new();
    for (kind, pattern) in HARD_PATTERNS {
        let Ok(re) = Regex::new(&format!("(?i){pattern}")) else { continue };
        for m in re.find_iter(&text).filter_map(Result::ok) {
            hard.push(json!({
                "kind": kind,
                "match": m.as_str(),
                "context": context_around(&text, m.start(), m.end())
            }));
        }
    }

    let mut openers = Vec::new();
    for (i, para) in p.iter().enumerate() {
        let first = sentences(para);
        let text = first.first().cloned().unwrap_or_else(|| para.clone());
        openers.push(json!({"n": i + 1, "text": truncate_chars(&text, 160)}));
    }

    let mut off = markers.iter().filter(|m| m["verdict"] != "ok").count();
    if let Some(sec) = &section_block {
        if let Some(rows) = sec.get("rows").and_then(Value::as_array) {
            off += rows.iter().filter(|r| r["verdict"] != "ok").count();
        }
    }
    let summary = format!(
        "{words} words · {} sentences · {} paragraphs · {} hard flag(s) · {off} marker(s) outside range",
        s.len(),
        p.len(),
        hard.len()
    );

    json!({
        "ok": true,
        "words": words,
        "sentences": s.len(),
        "paragraphs": p.len(),
        "sentence_length": {
            "median": py_round(q50, 0),
            "p25": py_round(q25, 0),
            "p75": py_round(q75, 0),
            "p90": py_round(p90, 0),
            "pct_under_15": pct_short,
            "pct_over_30": pct_long,
            "notes": notes
        },
        "paragraph_length": {
            "median": py_round(median(&para_lengths), 0),
            "max": para_lengths.iter().cloned().fold(0.0, f64::max),
            "over_180": para_lengths.iter().filter(|x| **x > 180.0).count()
        },
        "markers": markers,
        "section": section_block,
        "hard_flags": hard,
        "openers": openers,
        "corpus": {
            "sentence_median": 23,
            "sentence_iqr": [17, 31],
            "sentence_p90": 40,
            "pct_under_15": 17,
            "pct_over_30": 26,
            "paragraph_median_words": 76,
            "paragraph_median_sentences": 4
        },
        "summary": summary
    })
}

fn section_targets(name: &str) -> Option<(&'static str, Vec<(&'static str, &'static str, Bound, Bound)>)> {
    let rows = match name {
        "intro" => vec![
            ("citations [n]", r"\[\d|\(\d{4}[a-z]?\)", Some(4.5), Some(10.0)),
            ("passive", r"\bw(as|ere)\s+\w+ed\b", Some(1.0), Some(5.0)),
            ("however", r"\bhowever\b", Some(0.8), Some(3.0)),
        ],
        "methods" => vec![
            ("citations [n]", r"\[\d|\(\d{4}[a-z]?\)", Some(1.5), Some(7.0)),
            ("passive", r"\bw(as|ere)\s+\w+ed\b", Some(15.0), None),
            ("however", r"\bhowever\b", Some(0.0), Some(0.6)),
        ],
        "results" => vec![
            ("citations [n]", r"\[\d|\(\d{4}[a-z]?\)", Some(2.5), Some(9.0)),
            ("passive", r"\bw(as|ere)\s+\w+ed\b", Some(1.0), Some(5.0)),
            ("fig/table refs", r"\b(Fig\.|Figure|Table|Fig )", Some(4.0), Some(22.0)),
        ],
        "discussion" => vec![
            ("citations [n]", r"\[\d|\(\d{4}[a-z]?\)", Some(2.5), Some(9.0)),
            ("passive", r"\bw(as|ere)\s+\w+ed\b", Some(1.0), Some(5.0)),
            ("however", r"\bhowever\b", Some(0.8), Some(3.0)),
        ],
        "conclusion" => vec![
            ("citations [n]", r"\[\d|\(\d{4}[a-z]?\)", Some(1.0), Some(6.0)),
            ("passive", r"\bw(as|ere)\s+\w+ed\b", Some(0.5), Some(5.0)),
            ("however", r"\bhowever\b", Some(0.8), Some(4.0)),
        ],
        "abstract" => vec![
            ("citations [n]", r"\[\d|\(\d{4}[a-z]?\)", Some(0.0), Some(0.5)),
            ("passive", r"\bw(as|ere)\s+\w+ed\b", Some(3.0), Some(12.0)),
        ],
        _ => return None,
    };
    let name = match name {
        "intro" => "intro",
        "methods" => "methods",
        "results" => "results",
        "discussion" => "discussion",
        "conclusion" => "conclusion",
        "abstract" => "abstract",
        _ => return None,
    };
    Some((name, rows))
}
