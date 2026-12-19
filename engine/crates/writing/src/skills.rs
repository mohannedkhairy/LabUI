//! Progressive skill loader — port of `Local_Rag/rag/skills/loader.py`.
//!
//! Skills are folders of markdown (`SKILL.md`, `references/*.md`,
//! `scripts/audit_draft.py`). The brief builder assembles a compact, budgeted
//! slice for the writing agent; nothing loads a whole skill.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use fancy_regex::Regex;
use serde_json::{json, Value};

use crate::Paths;

pub const DEFAULT_SKILL: &str = "nanobubble-paper-writer";
pub const DEFAULT_BUDGET_CHARS: usize = 14_000;

pub struct SectionSpec {
    pub id: &'static str,
    pub guide: &'static str,
    pub bank: &'static str,
    pub label: &'static str,
}

pub const SECTION_MAP: &[SectionSpec] = &[
    SectionSpec { id: "intro", guide: "introduction.md", bank: "2. Introduction", label: "Introduction" },
    SectionSpec { id: "methods", guide: "methods.md", bank: "3. Methods", label: "Methods" },
    SectionSpec { id: "results", guide: "results.md", bank: "4. Results", label: "Results" },
    SectionSpec { id: "discussion", guide: "discussion.md", bank: "5. Discussion", label: "Discussion" },
    SectionSpec { id: "conclusion", guide: "conclusions.md", bank: "7. Conclusions", label: "Conclusions" },
    SectionSpec { id: "abstract", guide: "conclusions.md", bank: "8. Abstract", label: "Abstract" },
    SectionSpec { id: "reviewer", guide: "journal-conventions.md", bank: "9. Response to reviewers", label: "Response to reviewers" },
];

pub fn section_ids() -> Vec<&'static str> {
    SECTION_MAP.iter().map(|s| s.id).collect()
}

fn spec(section: &str) -> Option<&'static SectionSpec> {
    SECTION_MAP.iter().find(|s| s.id == section)
}

pub fn skill_dir(paths: &Paths, skill: &str) -> PathBuf {
    paths.skills_dir.join(skill)
}

pub fn is_installed(paths: &Paths, skill: &str) -> bool {
    skill_dir(paths, skill).join("SKILL.md").is_file()
}

fn read(paths: &Paths, skill: &str, relpath: &str) -> String {
    std::fs::read_to_string(skill_dir(paths, skill).join(relpath)).unwrap_or_default()
}

fn frontmatter(md: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(rest) = md.strip_prefix("---\n") {
        if let Some(end) = rest.find("\n---\n") {
            for line in rest[..end].split('\n') {
                if line.starts_with(' ') || line.starts_with('\t') || line.starts_with('-') {
                    continue;
                }
                if let Some((k, v)) = line.split_once(':') {
                    out.push((k.trim().to_string(), v.trim().to_string()));
                }
            }
        }
    }
    out
}

fn blocks_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?m)^## (?!#)(.+?)\s*$").unwrap())
}

fn blocks(md: &str) -> Vec<(String, String)> {
    let re = blocks_re();
    let marks: Vec<_> = re.captures_iter(md).flatten().collect();
    let mut out = Vec::new();
    for (i, cap) in marks.iter().enumerate() {
        let Some(whole) = cap.get(0) else { continue };
        let heading = cap.get(1).map(|m| m.as_str().trim().to_string()).unwrap_or_default();
        let end = marks.get(i + 1).and_then(|c| c.get(0)).map(|m| m.start()).unwrap_or(md.len());
        out.push((heading, md[whole.end()..end].trim().to_string()));
    }
    out
}

fn find<'a>(blocks: &'a [(String, String)], prefix: &str) -> &'a str {
    let p = prefix.to_lowercase();
    for (k, v) in blocks {
        if k.to_lowercase().starts_with(&p) {
            return v;
        }
    }
    ""
}

fn strip_exemplars(md: &str) -> String {
    static EX: OnceLock<Regex> = OnceLock::new();
    static BLANKS: OnceLock<Regex> = OnceLock::new();
    let ex = EX.get_or_init(|| Regex::new(r#"(?m)^>\s*".*$"#).unwrap());
    let blanks = BLANKS.get_or_init(|| Regex::new(r"\n{3,}").unwrap());
    let stripped = ex.replace_all(md, "").to_string();
    blanks.replace_all(&stripped, "\n\n").trim().to_string()
}

fn trim(md: &str, limit: usize) -> String {
    static HORIZ: OnceLock<Regex> = OnceLock::new();
    let re = HORIZ.get_or_init(|| Regex::new(r"\n-{3,}\s*$").unwrap());
    let md = re.replace_all(md, "").trim_end().to_string();
    let len = md.chars().count();
    if len <= limit {
        return md;
    }
    let cut: String = md.chars().take(limit).collect();
    match cut.rfind('\n') {
        Some(nl) if nl as f64 > limit as f64 * 0.6 => {
            format!("{}\n…", cut[..nl].trim_end())
        }
        _ => format!("{}\n…", cut.trim_end()),
    }
}

pub fn connective_budget(paths: &Paths, skill: &str) -> String {
    trim(find(&blocks(&read(paths, skill, "references/phrase-bank.md")), "0. the connective budget"), 2200)
}
pub fn measured_targets(paths: &Paths, skill: &str) -> String {
    trim(find(&blocks(&read(paths, skill, "references/house-style.md")), "measured targets"), 1800)
}
pub fn banned_vocabulary(paths: &Paths, skill: &str) -> String {
    trim(find(&blocks(&read(paths, skill, "references/ai-tells.md")), "2. vocabulary: banned outright"), 1300)
}
pub fn predelivery_scan(paths: &Paths, skill: &str) -> String {
    trim(find(&blocks(&read(paths, skill, "references/ai-tells.md")), "9. pre-delivery scan"), 2600)
}
pub fn sentence_craft(paths: &Paths, skill: &str) -> String {
    let b = blocks(&read(paths, skill, "references/paragraph-and-sentence.md"));
    let para = trim(find(&b, "1. the paragraph"), 1100);
    let sent = trim(find(&b, "2. the sentence"), 1300);
    format!("{para}\n\n{sent}").trim().to_string()
}
pub fn section_anchors(paths: &Paths, section: &str, skill: &str) -> String {
    let Some(spec) = spec(section) else { return String::new() };
    trim(find(&blocks(&read(paths, skill, &format!("references/{}", spec.guide))), "corpus anchors"), 1800)
}
pub fn section_moves(paths: &Paths, section: &str, skill: &str, exemplars: bool) -> String {
    let Some(spec) = spec(section) else { return String::new() };
    let md = read(paths, skill, "references/phrase-bank.md");
    let b = blocks(&md);
    let body = find(&b, &spec.bank.to_lowercase());
    if body.is_empty() {
        return String::new();
    }
    trim(if exemplars { body.to_string() } else { strip_exemplars(body) }.as_str(), 3400)
}
pub fn general_moves(paths: &Paths, skill: &str, exemplars: bool) -> String {
    let md = read(paths, skill, "references/phrase-bank.md");
    let b = blocks(&md);
    let body = find(&b, "1. general logical moves");
    if body.is_empty() {
        return String::new();
    }
    trim(if exemplars { body.to_string() } else { strip_exemplars(body) }.as_str(), 2200)
}
pub fn house_signature(paths: &Paths, skill: &str) -> String {
    let b = blocks(&read(paths, skill, "references/house-style.md"));
    trim(&strip_exemplars(find(&b, "signature features")), 2400)
}
pub fn domain_primer(paths: &Paths, skill: &str) -> String {
    let b = blocks(&read(paths, skill, "references/nanobubble-domain.md"));
    let parts: Vec<&str> = ["2. the stability paradox", "3. stability mechanisms"]
        .iter()
        .map(|p| find(&b, p))
        .filter(|p| !p.is_empty())
        .collect();
    trim(&parts.join("\n\n"), 2000)
}

pub fn list_skills(paths: &Paths) -> Vec<Value> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(&paths.skills_dir) else { return out };
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.join("SKILL.md").is_file())
        .collect();
    dirs.sort();
    for d in dirs {
        let id = d.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let md = std::fs::read_to_string(d.join("SKILL.md")).unwrap_or_default();
        let meta = frontmatter(&md);
        let get = |k: &str| meta.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone()).unwrap_or_default();
        out.push(json!({
            "id": id,
            "name": if get("name").is_empty() { id.clone() } else { get("name") },
            "description": get("description"),
            "sections": section_ids(),
            "has_phrasebank": d.join("references/phrase-bank.md").is_file()
        }));
    }
    out
}

pub fn build_writing_brief(
    paths: &Paths,
    section: Option<&str>,
    mode: &str,
    skill: &str,
    budget_chars: usize,
    include_domain: bool,
) -> String {
    if !is_installed(paths, skill) {
        return String::new();
    }
    let section = section.filter(|s| spec(s).is_some());
    let label = section.and_then(spec).map(|s| s.label);

    let mut slices: Vec<(String, String)> = vec![
        (
            "Measured register targets (hit these; they are counts from published prose, not style advice)".into(),
            measured_targets(paths, skill),
        ),
        ("Connective budget".into(), connective_budget(paths, skill)),
    ];
    if let Some(sec) = section {
        slices.push((format!("{}: measured corpus anchors", label.unwrap_or(sec)), section_anchors(paths, sec, skill)));
    }
    if mode == "revise" {
        slices.push(("Pre-delivery scan — run every step on the draft".into(), predelivery_scan(paths, skill)));
        slices.push(("Banned vocabulary".into(), banned_vocabulary(paths, skill)));
        if let Some(sec) = section {
            slices.push((format!("{}: rhetorical moves available", label.unwrap_or(sec)), section_moves(paths, sec, skill, false)));
        }
    } else {
        if let Some(sec) = section {
            slices.push((format!("{}: rhetorical moves and sentence frames", label.unwrap_or(sec)), section_moves(paths, sec, skill, false)));
        }
        slices.push(("General logical moves".into(), general_moves(paths, skill, false)));
        slices.push(("Banned vocabulary".into(), banned_vocabulary(paths, skill)));
    }
    slices.push(("Paragraph and sentence craft".into(), sentence_craft(paths, skill)));
    slices.push(("Signature features of the house register".into(), house_signature(paths, skill)));
    if include_domain {
        slices.push(("Domain primer: what is settled and what is disputed".into(), domain_primer(paths, skill)));
    }

    let head = "# Writing standard (from the nanobubble-paper-writer skill)\n\n\
        Every number below was measured from ~76,000 words of published prose in \
        this field. They are targets, not suggestions. Where a rate is given per \
        1,000 words, a draft that exceeds it reads as machine-written even when \
        each sentence is individually defensible.\n";

    let mut parts: Vec<String> = Vec::new();
    let mut total = head.chars().count();
    for (title, text) in slices {
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        let block = format!("## {title}\n\n{text}");
        let block_len = block.chars().count();
        if total + block_len > budget_chars {
            continue;
        }
        parts.push(block);
        total += block_len + 2;
    }
    if parts.is_empty() {
        return String::new();
    }
    format!("{head}\n\n{}", parts.join("\n\n")).trim_end().to_string()
}

pub fn brief_stats(paths: &Paths, section: Option<&str>, mode: &str, skill: &str) -> Value {
    let text = build_writing_brief(paths, section, mode, skill, DEFAULT_BUDGET_CHARS, false);
    let chars = text.chars().count();
    json!({
        "skill": skill,
        "section": section,
        "mode": mode,
        "chars": chars,
        "approx_tokens": chars / 4,
        "installed": is_installed(paths, skill)
    })
}

pub fn phrasebank_path(paths: &Paths, skill: &str) -> Option<PathBuf> {
    let p = skill_dir(paths, skill).join("phrase-bank.html");
    p.is_file().then_some(p)
}

pub fn skills_dir_exists(paths: &Paths) -> bool {
    paths.skills_dir.is_dir()
}

pub fn skill_root(paths: &Paths) -> &Path {
    &paths.skills_dir
}
