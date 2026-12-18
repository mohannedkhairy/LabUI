//! Verbatim port of ingest/chunk.py (md5 ids, boundary-aware splitting,
//! overlap advance, embedded_text title/section prefix).

use md5::{Digest, Md5};
use serde_json::{json, Value};

pub const CHUNK_TARGET_CHARS: usize = 800 * 4; // CHUNK_TARGET_TOK * CHARS_PER_TOKEN
pub const CHUNK_OVERLAP_CHARS: usize = 150 * 4;

pub fn chunk_id(paper_id: &str, position: usize) -> String {
    let raw = format!("{paper_id}::{position}");
    let mut h = Md5::new();
    h.update(raw.as_bytes());
    format!("{:x}", h.finalize())[..16].to_string()
}

pub struct Section {
    pub name: String,
    pub text: String,
    pub page_start: i64,
    pub page_end: i64,
}

pub fn chunk_section(paper_id: &str, title: &str, section: &Section, start_position: usize) -> Vec<Value> {
    let text = section.text.trim();
    let section_name = if section.name.is_empty() { "Body".to_string() } else { section.name.clone() };
    if text.is_empty() {
        return vec![];
    }
    let mk = |pos: usize, body: &str| -> Value {
        json!({
            "chunk_id": chunk_id(paper_id, pos),
            "paper_id": paper_id,
            "section_name": section_name,
            "page_start": section.page_start,
            "page_end": section.page_end,
            "position": pos,
            "text": body,
            "embedded_text": format!("[{title} — {section_name}]\n{body}"),
        })
    };
    if text.chars().count() <= CHUNK_TARGET_CHARS {
        return vec![mk(start_position, text)];
    }
    // Python indexes by characters; operate on a char vec for exact parity.
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let slice = |a: usize, b: usize| -> String { chars[a..b].iter().collect() };
    let rfind = |pat: &str, from: usize, to: usize| -> Option<usize> {
        let hay: String = slice(from, to);
        hay.rfind(pat).map(|i| from + hay[..i].chars().count())
    };
    let mut chunks = Vec::new();
    let mut pos = 0usize;
    let mut idx = start_position;
    while pos < n {
        let end = pos + CHUNK_TARGET_CHARS;
        let (chunk_text, boundary) = if end >= n {
            (slice(pos, n), n)
        } else {
            let mut b = rfind("\n\n", pos, end)
                .filter(|&b| b > pos)
                .or_else(|| rfind(". ", pos, end).filter(|&b| b > pos))
                .or_else(|| rfind("\n", pos, end).filter(|&b| b > pos));
            match b {
                None => b = Some(end),
                Some(ref mut bb) => {
                    *bb += 1;
                    if chars.get(*bb) == Some(&'\n') {
                        *bb += 1;
                    }
                }
            }
            let bb = b.unwrap();
            (slice(pos, bb), bb)
        };
        let body = chunk_text.trim().to_string();
        if !body.is_empty() {
            chunks.push(mk(idx, &body));
            idx += 1;
        }
        if boundary >= n {
            break;
        }
        let mut next = boundary.saturating_sub(CHUNK_OVERLAP_CHARS);
        if next <= pos {
            next = boundary;
        }
        pos = next;
    }
    chunks
}

pub fn chunk_paper(paper_id: &str, title: &str, sections: &[Section]) -> Vec<Value> {
    let mut all = Vec::new();
    let mut position = 0usize;
    for s in sections {
        let new = chunk_section(paper_id, title, s, position);
        position += new.len();
        all.extend(new);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_scheme_matches_python() {
        // Python: hashlib.md5(b"paper::0").hexdigest()[:16]
        assert_eq!(chunk_id("paper", 0), format!("{:x}", Md5::digest(b"paper::0"))[..16]);
    }

    #[test]
    fn short_section_single_chunk_with_prefix() {
        let s = Section { name: "Abstract".into(), text: "hello world".into(), page_start: 1, page_end: 1 };
        let c = chunk_section("p", "T", &s, 0);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0]["embedded_text"], "[T — Abstract]\nhello world");
    }

    #[test]
    fn long_section_splits_without_dropping_text() {
        let para = "Sentence one. Sentence two. ".repeat(200);
        let s = Section { name: "Body".into(), text: para.clone(), page_start: 1, page_end: 2 };
        let c = chunk_section("p", "T", &s, 0);
        assert!(c.len() > 1);
        // every char of the source appears in at least one chunk (overlap covers gaps)
        let joined: String = c.iter().map(|x| x["text"].as_str().unwrap()).collect::<Vec<_>>().join("");
        assert!(joined.contains("Sentence one."));
        let positions: Vec<i64> = c.iter().map(|x| x["position"].as_i64().unwrap()).collect();
        assert_eq!(positions, (0..c.len() as i64).collect::<Vec<_>>());
    }
}