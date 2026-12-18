//! Check source numbering with the same Markdown parser used for references.
use serde_json::Value;
use crate::citations::{build_citation_map, scan_citations};

pub fn validate_citations(response_text: &str, chunks: &[Value], cite_required: bool) -> String {
    if !cite_required { return response_text.to_owned(); }
    let max_n = build_citation_map(chunks).len();
    let (numbers, invalid) = scan_citations(response_text, max_n);
    if !invalid.is_empty() {
        return format!("{response_text}\n\n---\n⚠️ Unverified citations (invalid or missing source numbers): {}", invalid.join(", "));
    }
    if max_n > 0 && numbers.is_empty() {
        return format!("{response_text}\n\n---\n⚠️ No matching inline citations were provided for the retrieved papers.");
    }
    response_text.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn flags_out_of_range_but_not_placeholders() {
        let chunks = vec![json!({"paper_id": "a"})];
        let out = validate_citations("claim [2] and [ref] and [web:3]", &chunks, true);
        assert!(out.contains("⚠️ Unverified citations"));
        assert!(out.contains("[2]"));
        assert!(!out.contains("[ref],"));
        let ok = validate_citations("claim [1]", &chunks, true);
        assert_eq!(ok, "claim [1]");
    }

    #[test]
    fn missing_citations_do_not_pass_as_verified_evidence() {
        let chunks = vec![json!({"paper_id":"a"})];
        assert!(validate_citations("No source [ref]", &chunks, true).contains("No matching inline"));
        assert_eq!(validate_citations("No library", &[], true), "No library");
    }

    #[test]
    fn references_and_warnings_agree_on_groups_and_markdown() {
        use crate::citations::{build_references, extract_cited_numbers};
        let chunks = vec![json!({"paper_id":"a"}), json!({"paper_id":"b"}), json!({"paper_id":"c"})];
        for text in ["[1–3]", "[1 – 3]", "[1 - 3]", "[1, 2–3]"] {
            assert_eq!(validate_citations(text, &chunks, true), text);
            assert!(build_references(&chunks, text).contains("[2] b."));
        }
        for text in ["[1 – 9]", "[3-1]", "[0]", "[1 2]", "[1,9]", "[1-9999999999999999999999]"] {
            assert!(validate_citations(text, &chunks, true).contains("Unverified"), "{text}");
            assert!(build_references(&chunks, text).is_empty());
        }
        let md = "See [1]. `a[2]` $x[3]$ [2](url)\n\n```\n[3]\n```";
        assert_eq!(extract_cited_numbers(md, 3), vec![1]);
    }

    #[test]
    fn cite_required_false_disables_check() {
        let out = validate_citations("draft [9]", &[], false);
        assert_eq!(out, "draft [9]");
    }
}
