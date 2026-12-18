//! Development-only check of `verified_title` against a parse-quality manifest.
//! Runs only the text-layer title path (no layout/OCR), so it is fast enough to
//! diff against Python's `paper_titles.verified_pdf_title` for every document.
use anyhow::Result;
use labui_ingest::{chunk::Section, pdf::PdfDoc, sections};
use serde_json::json;
use std::path::Path;

fn main() -> Result<()> {
    let args = std::env::args().collect::<Vec<_>>();
    let manifest: Vec<serde_json::Value> = serde_json::from_str(&std::fs::read_to_string(
        args.get(1).expect("manifest"),
    )?)?;
    let mut out = Vec::new();
    for item in manifest {
        let path = item["pdf"].as_str().unwrap_or_default();
        let id = item["id"].as_str().unwrap_or_default();
        let doc = PdfDoc::open(Path::new(path))?;
        let lines = doc.text_lines()?;
        if args.iter().any(|a| a == "--lines") {
            for l in lines.iter().filter(|l| l.page == 1 && l.y0 < 230.0) {
                eprintln!("{id} y={:.2}..{:.2} size={:.2} text={:?} clean={:?}",
                          l.y0, l.y1, l.size, l.text, l.clean);
            }
        }
        let page_count = doc.page_count()?;
        let mut heights = Vec::new();
        for page in 1..=page_count {
            heights.push((page, doc.page_size(page)?.1));
        }
        let title = sections::verified_title(
            &doc.metadata_title(),
            &lines,
            &heights,
            id,
            path,
        );
        let reference: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(item["reference"].as_str().expect("reference"))?
        )?;
        let front = reference["sections"].as_array().expect("reference sections").iter()
            .map(|s| Section {
                name: s["name"].as_str().unwrap_or_default().to_string(),
                text: s["text"].as_str().unwrap_or_default().to_string(),
                page_start: s["page_start"].as_i64().unwrap_or(1),
                page_end: s["page_end"].as_i64().unwrap_or(1),
            }).collect::<Vec<_>>();
        let authors = sections::verified_authors(
            &lines,
            title.as_deref().unwrap_or(reference["title"].as_str().unwrap_or_default()),
            &doc.metadata_author(),
        );
        let year = sections::recovered_year(&lines, page_count, path, &front);
        out.push(json!({"id": id, "verified_title": title, "verified_authors": authors,
                       "year_from_reference_front": year}));
    }
    println!("{}", serde_json::to_string_pretty(&out)?);
    Ok(())
}
