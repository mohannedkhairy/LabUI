//! Layout clusters → ordered sections (port of parse_pdfs._extract_structured
//! semantics over ONNX detections + mupdf text lines).
//!
//! Reading order: docling's postprocessor orders clusters column-aware; we
//! reproduce the essential behavior: per page, detect two-column layout from
//! cluster widths/positions, then order (column, y, x). Deviations recorded in
//! DEVIATIONS.md; the M2 quality gate benchmarks against docling.

use crate::chunk::Section;
use crate::layout::Detection;
use crate::pdf::TextLine;
use fancy_regex::Regex;

const CONTENT_LABELS: &[&str] = &["text", "paragraph", "list_item", "formula", "caption", "code"];
const SKIP_LABELS: &[&str] = &["page_header", "page_footer", "picture", "table", "footnote"];

fn ref_head_re() -> Regex {
    Regex::new(
        r"(?i)^\s*(references?|bibliography|acknowledg(e?ment)?s?|supporting\s+information|supplementary(\s+(materials?|information|data))?|conflicts?\s+of\s+interest|declaration\s+of\s+competing\s+interest|author\s+contributions?|funding|data\s+availability|references\s+and\s+notes)\b",
    )
    .unwrap()
}

struct Cluster<'a> {
    det: &'a Detection,
    lines: Vec<&'a TextLine>,
}

pub struct Extracted {
    pub title: Option<String>,
    pub sections: Vec<Section>,
    pub references_raw: String,
}

pub fn extract(dets: &[Detection], lines: &[TextLine], page_widths: &[(usize, f32)]) -> Extracted {
    // Assign each text line to the smallest containing content cluster.
    let mut clusters: Vec<Cluster> = dets
        .iter()
        .map(|det| Cluster { det, lines: Vec::new() })
        .collect();
    for line in lines {
        let cx = (line.x0 + line.x1) / 2.0;
        let cy = (line.y0 + line.y1) / 2.0;
        let mut best: Option<usize> = None;
        let mut best_area = f32::MAX;
        for (i, c) in clusters.iter().enumerate() {
            let d = c.det;
            if d.page != line.page {
                continue;
            }
            if cx >= d.x0 && cx <= d.x1 && cy >= d.y0 && cy <= d.y1 {
                let area = (d.x1 - d.x0) * (d.y1 - d.y0);
                if area < best_area {
                    best_area = area;
                    best = Some(i);
                }
            }
        }
        if let Some(i) = best {
            clusters[i].lines.push(line);
        }
    }

    // Reading order per page: column-aware.
    let mut ordered:Vec<&Cluster>=Vec::new();
    let mut pages=clusters.iter().map(|c|c.det.page).collect::<Vec<_>>();
    pages.sort_unstable();pages.dedup();
    for page in pages{
        let width=page_widths.iter().find(|(p,_)|*p==page).map(|(_,w)|*w).unwrap_or(600.0);
        let mut blocks=clusters.iter().filter(|c|c.det.page==page&&!c.lines.is_empty()).collect::<Vec<_>>();
        let wide=|c:&&Cluster|(c.det.x1-c.det.x0)>=width*0.62;
        let mut anchors=blocks.iter().copied().filter(wide).collect::<Vec<_>>();
        anchors.sort_by(|a,b|a.det.y0.total_cmp(&b.det.y0));
        let sort_band=|band:&mut Vec<&Cluster>|{
            let two_columns=band.iter().any(|c|(c.det.x0+c.det.x1)/2.0>width*0.56)&&
                band.iter().any(|c|(c.det.x0+c.det.x1)/2.0<width*0.44);
            band.sort_by(|a,b|{
                let col=|c:&Cluster|if two_columns&&(c.det.x0+c.det.x1)/2.0>width*0.5{1}else{0};
                col(a).cmp(&col(b)).then(a.det.y0.total_cmp(&b.det.y0)).then(a.det.x0.total_cmp(&b.det.x0))
            });
        };
        // Full-width titles/abstracts divide the page into reading-order bands,
        // rather than being incorrectly appended after both columns.
        for anchor in anchors{
            let mut before=blocks.iter().copied().filter(|c|!std::ptr::eq(*c,anchor)&&(c.det.y0+c.det.y1)/2.0<anchor.det.y0).collect::<Vec<_>>();
            sort_band(&mut before);ordered.extend(before.iter().copied());ordered.push(anchor);
            blocks.retain(|c|!std::ptr::eq(*c,anchor)&&!before.iter().any(|b|std::ptr::eq(*b,*c)));
        }
        sort_band(&mut blocks);ordered.extend(blocks);
    }

    let mut title: Option<String> = None;
    let mut sections: Vec<Section> = Vec::new();
    let mut refs: Vec<String> = Vec::new();
    let mut cur: Option<(String, Vec<String>, i64, i64)> = None;

    let flush = |cur: &mut Option<(String, Vec<String>, i64, i64)>, sections: &mut Vec<Section>, refs: &mut Vec<String>| {
        if let Some((name, parts, ps, pe)) = cur.take() {
            let text = parts.join("\n").trim().to_string();
            if text.is_empty() {
                return;
            }
            if ref_head_re().is_match(&name).unwrap_or(false) {
                refs.push(text);
            } else {
                sections.push(Section {
                    name: if name.is_empty() { "Body".into() } else { name },
                    text,
                    page_start: ps,
                    page_end: pe,
                });
            }
        }
    };

    for c in ordered {
        if SKIP_LABELS.contains(&c.det.label.as_str()){continue;}
        let text: String = c.lines.iter().map(|l| l.text.trim()).collect::<Vec<_>>().join(" ");
        let text = text.trim().to_string();
        if text.is_empty() {
            continue;
        }
        let page = c.det.page as i64;
        match c.det.label.as_str() {
            "title" => {
                if title.is_none() {
                    title = Some(text);
                }
            }
            "section_header" | "section-header" => {
                flush(&mut cur, &mut sections, &mut refs);
                cur = Some((text, Vec::new(), page, page));
            }
            l if CONTENT_LABELS.contains(&l) => {
                let entry = cur.get_or_insert_with(|| ("Body".to_string(), Vec::new(), page, page));
                entry.1.push(text);
                entry.3 = page;
            }
            _ => {}
        }
    }
    flush(&mut cur, &mut sections, &mut refs);

    if sections.is_empty() {
        // flat fallback like _extract_with_fallback
        let all: String = lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
        if !all.trim().is_empty() {
            sections.push(Section { name: "Body".into(), text: all.trim().to_string(), page_start: 1, page_end: 1 });
        }
    }
    Extracted { title, sections, references_raw: refs.join("\n").trim().to_string() }
}

fn compact(value: &str) -> String {
    unicode_normalization::UnicodeNormalization::nfkc(value)
        .collect::<String>()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

fn normalize_words(value: &str) -> String {
    Regex::new(r"[^\w]+")
        .unwrap()
        .replace_all(value.to_lowercase().as_str(), " ")
        .trim()
        .to_string()
}

fn is_placeholder(title: &str, paper_id: &str, source_pdf: &str) -> bool {
    let title = title.trim();
    let path = std::path::Path::new(source_pdf);
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let name = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    if title.is_empty()
        || normalize_words(title) == normalize_words(paper_id)
        || normalize_words(title) == normalize_words(&stem)
        || normalize_words(title) == normalize_words(&name)
    {
        return true;
    }
    let numeric = Regex::new(r"(?i)^(?:paper[\s_-]*)?\d+(?:\.pdf)?$").unwrap();
    if numeric.is_match(title).unwrap_or(false) || title.to_lowercase().ends_with(".pdf") {
        return true;
    }
    if Regex::new(r"(?i)^(?:doi\s*:|pii\s*:|10\.\d{4,9}/|untitled\b|microsoft\s+(?:word|powerpoint)\b)")
        .unwrap()
        .is_match(title)
        .unwrap_or(false)
    {
        return true;
    }
    const RESERVED: &[&str] = &[
        "document",
        "article",
        "paper",
        "accepted manuscript",
        "abstract",
        "introduction",
        "regular article",
        "research article",
        "rapid communication",
        "supporting information",
        "university of alberta",
    ];
    if RESERVED.contains(&title.to_lowercase().as_str()) {
        return true;
    }
    Regex::new(r"\bVol\.\s*\d+.*\bNo\.\s*\d+.*\b(?:19|20)\d{2}\b")
        .unwrap()
        .is_match(title)
        .unwrap_or(false)
}

fn usable_title(title: &str, paper_id: &str, source_pdf: &str) -> bool {
    title.trim().chars().count() >= 6 && !is_placeholder(title, paper_id, source_pdf)
}

fn affiliation_re() -> Regex {
    Regex::new(
        r"(?i)\b(university|college|department|school|institute|laboratory|facility|academy|abstract|keywords|highlights|received|corresponding|copyright|faculty|centre|center|progress|report|generated|constants|atmospheric|evaluation|nanobubbles|regular article|rapid communication|supporting information)\b|@|https?://",
    )
    .unwrap()
}

fn all_upper(value: &str) -> bool {
    let mut cased = false;
    for c in value.chars() {
        if c.is_lowercase() {
            return false;
        }
        if c.is_uppercase() {
            cased = true;
        }
    }
    cased
}

#[derive(Clone)]
struct Row {
    text: String,
    size: f32,
    y0: f32,
    y1: f32,
}

fn metadata_text(text: &str) -> String {
    Regex::new(r"\p{C}").unwrap().replace_all(text, "")
        .split_whitespace().collect::<Vec<_>>().join(" ")
}

fn page_rows(page_lines: &[&TextLine], clean: bool) -> Vec<Row> {
    let sanitized: Vec<TextLine> = page_lines.iter().filter(|l| l.horizontal)
        .filter_map(|line| {
            let mut line = (*line).clone();
            line.text = metadata_text(if clean { &line.clean } else { &line.text });
            line.y0 = line.metadata_y0;
            line.y1 = line.metadata_y1;
            (!line.text.is_empty()).then_some(line)
        }).collect();
    let mut sorted: Vec<&TextLine> = sanitized.iter().collect();
    sorted.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    let mut groups: Vec<Vec<&TextLine>> = Vec::new();
    for line in sorted {
        if let Some(last) = groups.last_mut() {
            if (last[0].y0 - line.y0).abs() <= 2.5f32.max(line.size * 0.25) {
                last.push(line);
                continue;
            }
        }
        groups.push(vec![line]);
    }
    groups
        .into_iter()
        .map(|mut group| {
            group.sort_by(|a, b| a.x0.total_cmp(&b.x0));
            Row {
                text: group
                    .iter()
                    .map(|l| l.text.trim())
                    .filter(|t| !t.is_empty())
                    .collect::<Vec<_>>()
                    .join(" "),
                size: group.iter().map(|l| l.size).fold(0f32, f32::max),
                y0: group.iter().map(|l| l.y0).fold(f32::INFINITY, f32::min),
                y1: group.iter().map(|l| l.y1).fold(f32::NEG_INFINITY, f32::max),
            }
        })
        .collect()
}

fn median(mut values: Vec<f32>) -> f32 {
    values.sort_by(f32::total_cmp);
    let n = values.len();
    if n % 2 == 1 {
        values[n / 2]
    } else {
        (values[n / 2 - 1] + values[n / 2]) / 2.0
    }
}

/// Port of paper_titles._byline_names: split a visible author line and reject
/// anything that still looks like an affiliation or prose fragment.
fn byline_names(text: &str) -> Vec<String> {
    let mut value = metadata_text(text);
    value = Regex::new(r"\s*[（(][^()（）]*[\u{3400}-\u{9fff}][^()（）]*[)）]")
        .unwrap()
        .replace_all(&value, "")
        .into_owned();
    value = Regex::new(r"[*†‡⁎∗♭✉]").unwrap().replace_all(&value, " ").into_owned();
    value = Regex::new(r"(?i)^by\s+").unwrap().replace(&value, "").into_owned();
    value = Regex::new(r",\s*SPE(?=\s*[,;]|$)").unwrap().replace_all(&value, "").into_owned();
    value = value.replace('·', ",");
    for (mark, combining) in [('¨', '\u{0308}'), ('´', '\u{0301}'), ('`', '\u{0300}'), ('ˆ', '\u{0302}')] {
        value = Regex::new(&format!("{mark}([a-zA-Z])")).unwrap()
            .replace_all(&value, |caps: &fancy_regex::Captures| {
                unicode_normalization::UnicodeNormalization::nfc(
                    format!("{}{combining}", &caps[1]).as_str()
                ).collect::<String>()
            }).into_owned();
    }
    value = unicode_normalization::UnicodeNormalization::nfkc(value.as_str()).collect();
    value = Regex::new(r"(?<=[A-Za-z])[0-9]+(?=[,;\s]|$)").unwrap().replace_all(&value, "").into_owned();
    value = Regex::new(r"\b([A-ZÀ-ÖØ-Þ]{2,})\s+(?=[A-Z][a-z])")
        .unwrap()
        .replace_all(&value, "$1; ")
        .into_owned();
    value = Regex::new(r"\s+[a-z](?:\s*,\s*[a-z])*(?=\s*,|$)").unwrap().replace_all(&value, "").into_owned();
    value = Regex::new(r"\s+[a-f]{2,3}(?=\s*[,;]|\s+and\b|$)").unwrap().replace_all(&value, "").into_owned();
    value = Regex::new(r",\s*(?:[0-9]+\s*,\s*)+(?=[A-Z])").unwrap().replace_all(&value, ", ").into_owned();
    value = Regex::new(r",\s+(?=,)").unwrap().replace_all(&value, "").into_owned();
    if Regex::new(r"\band\s*$").unwrap().is_match(&value).unwrap_or(false) {
        return Vec::new();
    }
    let particles = ["de", "del", "da", "di", "van", "von", "der", "den", "la", "le", "al", "bin"];
    let mut names: Vec<String> = Vec::new();
    for part in Regex::new(r"\s*[,;]\s*|\s+(?:and|&)\s+").unwrap().split(&value).flatten() {
        let mut name = part.split_whitespace().collect::<Vec<_>>().join(" ");
        name = name.trim_matches(|c| c == '\'' || c == ' ').to_string();
        if name.is_empty() {
            continue;
        }
        name = Regex::new(r"(?i)^(?:and|&)\s+").unwrap().replace(&name, "").into_owned();
        name = Regex::new(r"\s+[a-z]$").unwrap().replace(&name, "").into_owned();
        let words: Vec<&str> = name.split_whitespace().collect();
        if !(2..=5).contains(&words.len()) || affiliation_re().is_match(&name).unwrap_or(false) {
            return Vec::new();
        }
        if name.chars().any(|c| !(c.is_alphabetic() || " .'-’‐‑–".contains(c))) {
            return Vec::new();
        }
        if words.iter().any(|word| {
            !word.chars().next().is_some_and(|c| c.is_uppercase()) && !particles.contains(&word.to_lowercase().as_str())
        }) {
            return Vec::new();
        }
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

fn title_page_numbers(page_texts: &std::collections::HashMap<usize, String>) -> Vec<usize> {
    let mut pages = vec![1usize];
    let cover = page_texts.get(&1).map(|s| s.to_lowercase()).unwrap_or_default();
    const MARKERS: &[&str] = &[
        "accepted manuscript",
        "complete list of authors",
        "this is a repository copy",
        "this is the accepted",
        "provided by",
        "to cite this article",
        "articles you may be interested",
        "accepted article",
        "you may also like",
        "prism repository",
    ];
    if MARKERS.iter().any(|marker| cover.contains(marker)) {
        let last = page_texts.keys().copied().max().unwrap_or(1);
        for page in 2..=last.min(3) {
            pages.push(page);
        }
    }
    pages
}

fn visible_title(page_lines: &[&TextLine], page_height: f32) -> Option<String> {
    let rows = page_rows(page_lines, false);
    let clean_rows = page_rows(page_lines, true);
    let sizes: Vec<f32> = rows.iter().filter(|r| r.text.chars().count() >= 15).map(|r| r.size).collect();
    if sizes.is_empty() {
        return None;
    }
    let body_size = median(sizes);
    let mut i = 0usize;
    while i < rows.len() {
        let first = rows[i].clone();
        i += 1;
        if first.y0 > page_height * 0.55 || first.size < body_size * 1.15 {
            continue;
        }
        let mut group: Vec<Row> = vec![first.clone()];
        while i < rows.len()
            && rows[i].size / first.size >= 0.95
            && rows[i].size / first.size <= 1.05
            && rows[i].y0 - group.last().unwrap().y1 <= first.size * 1.5
        {
            group.push(rows[i].clone());
            i += 1;
        }
        if i < rows.len()
            && all_upper(&first.text)
            && all_upper(&rows[i].text)
            && rows[i].size >= body_size * 1.15
            && rows[i].y0 - group.last().unwrap().y1 < first.size
        {
            group.push(rows[i].clone());
            i += 1;
        }
        let mut candidate = group.iter().map(|r| r.text.as_str()).collect::<Vec<_>>().join(" ");
        candidate = Regex::new(r"(?<=-)\s+(?=[a-z])").unwrap().replace_all(&candidate, "").into_owned();
        let candidate = candidate.trim().to_string();
        if !(20..=500).contains(&candidate.chars().count()) || candidate.split_whitespace().count() < 4 {
            continue;
        }
        if Regex::new(r"(?i)^(journal\b|research article\b|articles you may|science\s*direct\b|download)")
            .unwrap()
            .is_match(&candidate)
            .unwrap_or(false)
        {
            continue;
        }
        let bottom = group.last().unwrap().y1;
        let following: Vec<&Row> = clean_rows.iter().filter(|r| r.y0 >= bottom - 1.0).collect();
        if following.is_empty() || following[0].y0 - bottom > 60.0 {
            continue;
        }
        let mut names: Vec<String> = Vec::new();
        for row in following.iter().take(4) {
            let found = byline_names(&row.text);
            if found.is_empty() {
                break;
            }
            names.extend(found);
        }
        if !names.is_empty()
            && (names.len() >= 2
                || following.iter().skip(1).take(4).any(|r| {
                    Regex::new(r"(?i)\b(abstract|university|institute|department|dated|australia)\b|@")
                        .unwrap().is_match(&r.text).unwrap_or(false)
                }))
        {
            return Some(candidate.trim_end_matches(|c| c == '*' || c == '†' || c == '‡' || c == ' ').to_string());
        }
    }
    None
}

/// Faithful port of paper_titles.verified_pdf_title.
pub fn verified_title(
    meta_title: &str,
    lines: &[TextLine],
    page_heights: &[(usize, f32)],
    paper_id: &str,
    source_pdf: &str,
) -> Option<String> {
    let title = meta_title.split_whitespace().collect::<Vec<_>>().join(" ");
    let generic = !usable_title(&title, paper_id, source_pdf)
        || matches!(title.to_lowercase().as_str(), "untitled" | "document" | "microsoft word" | "article" | "paper")
        || Regex::new(r"(?i)^(microsoft\s+(word|powerpoint)\b|untitled\b|doi\s*:|10\.\d{4,9}/)")
            .unwrap()
            .is_match(&title)
            .unwrap_or(false);
    let mut page_texts: std::collections::HashMap<usize, String> = std::collections::HashMap::new();
    for line in lines {
        page_texts.entry(line.page).or_default().push_str(&line.text);
        page_texts.entry(line.page).or_default().push(' ');
    }
    for page in title_page_numbers(&page_texts) {
        let page_lines: Vec<&TextLine> = lines.iter().filter(|l| l.page == page).collect();
        let height = page_heights.iter().find(|(p, _)| *p == page).map(|(_, h)| *h).unwrap_or(792.0);
        let visible = visible_title(&page_lines, height);
        if !generic && compact(&page_texts.get(&page).cloned().unwrap_or_default()).contains(&compact(&title)) {
            if let Some(v) = &visible {
                if compact(v).starts_with(&compact(&title)) {
                    return Some(v.clone());
                }
            }
            return Some(title);
        }
        if visible.is_some() {
            return visible;
        }
    }
    None
}

/// Port of verified_pdf_authors: locate the title row, then accept only a
/// clearly delimited byline above the affiliation/abstract block.
pub fn verified_authors(
    lines: &[TextLine],
    title: &str,
    meta_author: &str,
) -> Vec<String> {
    if compact(title).chars().count() < 6 {
        return Vec::new();
    }
    let mut page_texts: std::collections::HashMap<usize, String> = std::collections::HashMap::new();
    for line in lines {
        page_texts.entry(line.page).or_default().push_str(&line.text);
        page_texts.entry(line.page).or_default().push(' ');
    }
    let page = title_page_numbers(&page_texts)
        .into_iter()
        .find(|p| compact(&page_texts.get(p).cloned().unwrap_or_default()).contains(&compact(title)));
    let Some(page) = page else { return Vec::new() };
    let page_lines: Vec<&TextLine> = lines.iter().filter(|l| l.page == page).collect();
    let rows = page_rows(&page_lines, false);
    let target = compact(title);
    let mut matches: Vec<f32> = Vec::new();
    for start in 0..rows.len() {
        for end in start..(start + 8).min(rows.len()) {
            let joined = rows[start..=end].iter().map(|r| r.text.as_str()).collect::<Vec<_>>().join(" ");
            if compact(&joined).contains(&target) {
                matches.push(rows[end].y1);
                break;
            }
        }
    }
    if matches.is_empty() {
        return Vec::new();
    }
    let title_bottom = matches.iter().copied().fold(f32::INFINITY, f32::min);
    let author_lines: Vec<TextLine> = page_lines.iter().filter(|l| l.metadata_y0 >= title_bottom - 1.0)
        .filter_map(|l| {
            let mut line = (*l).clone();
            line.text = metadata_text(&line.byline);
            line.y0 = line.metadata_y0;
            line.y1 = line.metadata_y1;
            (!line.text.is_empty()).then_some(line)
        }).collect();
    let mut byline_rows: Vec<Vec<&TextLine>> = Vec::new();
    let mut sorted = author_lines.iter().collect::<Vec<_>>();
    sorted.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    for line in sorted {
        if let Some(last) = byline_rows.last_mut() {
            if (last[0].y0 - line.y0).abs() <= 2f32.max(line.size * 0.3) {
                last.push(line);
                continue;
            }
        }
        byline_rows.push(vec![line]);
    }
    let mut byline: Vec<String> = Vec::new();
    let mut font_size: Option<f32> = None;
    let mut previous_bottom = title_bottom;
    for row in &mut byline_rows {
        row.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        let text = row.iter().map(|l| l.text.trim()).collect::<Vec<_>>().join(" ");
        let size = row.iter().map(|l| l.size).fold(0f32, f32::max);
        let top = row.iter().map(|l| l.y0).fold(f32::INFINITY, f32::min);
        let bottom = row.iter().map(|l| l.y1).fold(f32::NEG_INFINITY, f32::max);
        if top - previous_bottom > font_size.map(|f| f * 1.8).unwrap_or(36.0) {
            break;
        }
        if font_size.is_some_and(|f| size < f * 0.85) || affiliation_re().is_match(&text).unwrap_or(false) {
            break;
        }
        byline.push(text);
        font_size = font_size.or(Some(size));
        previous_bottom = bottom;
    }
    let authors = byline_names(&byline.join(" "));
    let hint = meta_author.trim();
    let hinted = if hint.is_empty() { Vec::new() } else { byline_names(hint) };
    let joined = authors.join("; ");
    if hinted.iter().any(|name| !compact(&joined).contains(&compact(name))) {
        return Vec::new();
    }
    if hint.is_empty() && authors.len() == 1 {
        let anchored = author_lines.iter().take(6).any(|line| {
            affiliation_re().is_match(&line.text).unwrap_or(false)
                || line.text.to_lowercase().contains("australia")
        });
        if !anchored {
            return Vec::new();
        }
    }
    if authors.len() == 1 {
        if let Some(font) = font_size {
            for later in byline_rows.iter().skip(byline.len()).take(12) {
                let later_text = later.iter().map(|l| l.text.trim()).collect::<Vec<_>>().join(" ");
                if Regex::new(r"(?i)\b(abstract|received|published|introduction)\b")
                    .unwrap()
                    .is_match(&later_text)
                    .unwrap_or(false)
                {
                    break;
                }
                let later_size = later.iter().map(|l| l.size).fold(0f32, f32::max);
                if (later_size - font).abs() < font * 0.1 && !byline_names(&later_text).is_empty() {
                    return Vec::new();
                }
            }
        }
    }
    authors
}

/// Port of parse_pdfs._is_junk_title.
pub fn junk_title(t: &str) -> bool {
    let t = t.trim();
    if t.chars().count() < 6 {
        return true;
    }
    let re = Regex::new(
        r"(?i)(view\s+article\s+online|^\s*$|licensed\s+under|downloaded|^\s*issn|doi\.org|http|this\s+article|^\s*see\s+paper\s*$|is\s+an?\s+international\s+journal|^\s*proceedings\b|repository|^\s*(?:doi|pii)[\s_:./-]*\d|^\s*10\.\d{4,9}/)",
    )
    .unwrap();
    if re.is_match(t).unwrap_or(false) {
        return true;
    }
    crate::garbled::garbage_ratio(t) >= 0.25
}

/// Port of paper_years.pdf_text: the front-matter pages that may carry a
/// printed publication year.
pub fn front_text(lines: &[TextLine], page_count: usize, source_pdf: &str, sections: &[Section]) -> String {
    let mut page_texts: std::collections::HashMap<usize, String> = std::collections::HashMap::new();
    for line in lines {
        let entry = page_texts.entry(line.page).or_default();
        if !entry.is_empty() {
            entry.push('\n');
        }
        entry.push_str(line.text.trim());
    }
    let mut pages = title_page_numbers(&page_texts);
    let front = page_texts.get(&1).cloned().unwrap_or_default();
    if front.to_lowercase().contains("this is an accepted manuscript") && pages.len() > 1 {
        pages.remove(0);
    }
    let title_pages = pages.clone();
    let lower_path = source_pdf.to_lowercase();
    if lower_path.contains("thesis") || lower_path.contains("dissertation") || front.to_lowercase().contains("research thesis") {
        pages = (1..=page_count.min(6))
            .filter(|p| {
                let t = page_texts.get(p).map(|s| s.to_lowercase()).unwrap_or_default();
                Regex::new(r"\bdegree\s+of\b|\bdoctor\s+of\s+philosophy\b")
                    .unwrap()
                    .is_match(&t)
                    .unwrap_or(false)
            })
            .collect();
        if pages.is_empty() {
            pages = title_pages;
        }
    } else if front.trim().chars().count() > 0
        && front.trim().chars().count() < 100
        && page_count > 20
    {
        for p in 2..=page_count.min(6) {
            let t = page_texts.get(&p).map(|s| s.to_lowercase()).unwrap_or_default();
            if t.contains("copyright") || t.contains("first published") || t.contains("isbn") {
                pages.push(p);
            }
        }
    }
    let mut texts = pages
        .into_iter()
        .map(|p| page_texts.get(&p).cloned().unwrap_or_default())
        .collect::<Vec<_>>();
    // Python uses parsed/OCR front matter when embedded text is absent.
    if !texts.iter().any(|t| t.trim().chars().count() > 100) {
        texts.push(sections.iter().filter(|s| s.page_start == 1)
            .map(|s| format!("{}\n{}", s.name, s.text))
            .collect::<Vec<_>>().join("\n").chars().take(16000).collect());
    }
    texts.join("\n")
}

fn valid_year(value: i64) -> Option<i64> {
    use chrono::Datelike;
    let current = chrono::Local::now().year() as i64;
    (1800..=current + 1).contains(&value).then_some(value)
}

fn first_year(caps: &fancy_regex::Captures) -> Option<i64> {
    caps.get(1).and_then(|m| m.as_str().parse::<i64>().ok()).and_then(valid_year)
}

/// Port of paper_years.text_year: cite headers and labeled dates only.
pub fn text_year(text: &str, strong_only: bool) -> Option<i64> {
    let text: String = unicode_normalization::UnicodeNormalization::nfkc(text).collect();
    let text = Regex::new(r"(?i)Articles You May|You may also like|\n\s*(?:References|Bibliography)\s*\n")
        .unwrap()
        .split(&text)
        .flatten()
        .next()
        .unwrap_or("")
        .to_string();
    let lines: Vec<String> = text.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
    let journal = Regex::new(r"(?i)\b(journal|j\.|phys\.?|langmuir|colloids|materials|matter|science|sci|adv|chem\.?|energy|fuels|engineering|environ|review|technol|fluid|nanomedicine|physica|process|membrane|water|aiche|acta)\b").unwrap();
    let mut strong: Vec<(Option<i64>, String)> = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if Regex::new(r"(?i)\b(received|accepted|revised|downloaded|copyright)\b|©")
            .unwrap()
            .is_match(line)
            .unwrap_or(false)
        {
            continue;
        }
        if journal.is_match(line).unwrap_or(false) {
            let mut citation = lines[index..(index + 4).min(lines.len())].join(" ");
            citation = citation.chars().take(500).collect();
            citation = Regex::new(r"(?i)https?://\S+|\bdoi:\S+")
                .unwrap()
                .replace_all(&citation, "")
                .into_owned();
            if Regex::new(r"(?i)\bet\s+al\.")
                .unwrap()
                .is_match(&citation)
                .unwrap_or(false)
                && !Regex::new(r"(?i)\bCite|\bCitation|\bSci\.\s+Adv\.")
                    .unwrap()
                    .is_match(&citation)
                    .unwrap_or(false)
            {
                continue;
            }
            const PATTERNS: &[&str] = &[
                r"\b\d{1,4}\s*\(\s*((?:18|19|20)\d{2})\s*\)\s*[,;:]?\s*\d",
                r"\b\d{1,4}\s+((?:18|19|20)\d{2})\s+\d+\s*[–-]",
                r"\b((?:18|19|20)\d{2})\s*[,;:]\s*\d{1,4}\s*[,;:.]",
                r"\b((?:18|19|20)\d{2})\s*[;,]\s*\d+(?:\([^)]*\))?\s*:",
                r"\b\d+\s*,\s*\d+\s*\(\s*((?:18|19|20)\d{2})\s*\)",
                r"\b((?:18|19|20)\d{2})\)?\s*[,;]?\s*vol\.?\s*\w",
            ];
            for pattern in PATTERNS {
                for caps in Regex::new(&format!("(?i){pattern}")).unwrap().captures_iter(&citation).flatten() {
                    strong.push((first_year(&caps), citation.clone()));
                }
            }
            if Regex::new(
                r"(?i)\b(?:19|20)\d{2}\s+SPE\b|\b(?:Jan(?:uary)?|Feb(?:ruary)?|March|April|May|June|July|Aug(?:ust)?|Sept(?:ember)?|Oct(?:ober)?|Nov(?:ember)?|Dec(?:ember)?)\s+(?:18|19|20)\d{2}",
            )
            .unwrap()
            .is_match(line)
            .unwrap_or(false)
            {
                let years: std::collections::BTreeSet<i64> = Regex::new(r"(?:18|19|20)\d{2}")
                    .unwrap()
                    .find_iter(line)
                    .flatten()
                    .filter_map(|m| m.as_str().parse().ok())
                    .collect();
                if years.len() == 1 {
                    strong.push((years.iter().next().copied().and_then(valid_year), line.clone()));
                }
            }
        }
        if Regex::new(r"(?i)\bVol(?:ume)?\.?\s+\d+")
            .unwrap()
            .is_match(line)
            .unwrap_or(false)
        {
            let mut block = lines[index.saturating_sub(1)..(index + 3).min(lines.len())].join(" ");
            block = Regex::new(r"(?i)https?://|\bdoi:|\bPublished|\bDownloaded")
                .unwrap()
                .split(&block)
                .flatten()
                .next()
                .unwrap_or("")
                .to_string();
            let year = r"((?:18|19|20)\d{2})";
            for pattern in [
                format!(r"\b{year}\)?\s*[,;]?\s*Vol(?:ume)?\.?\s+\d+"),
                format!(r"\bVol(?:ume)?\.?\s+\d+[^\n]{{0,100}}?\b{year}\b"),
            ] {
                if let Some(caps) = Regex::new(&format!("(?i){pattern}"))
                    .unwrap()
                    .captures(&block)
                    .ok()
                    .flatten()
                {
                    strong.push((first_year(&caps), block.clone()));
                }
            }
        }
    }
    let unique: std::collections::BTreeSet<i64> = strong.iter().filter_map(|(y, _)| *y).collect();
    if unique.len() == 1 {
        return unique.iter().next().copied();
    }
    if !unique.is_empty() || strong_only {
        return None;
    }
    const FALLBACKS: &[&str] = &[
        r"(?i)\barXiv\s*:\s*(?:\d{4}\.\d{4,5}|[a-z.-]+/\d{7})(?:v\d+)?\s*(?:\[[^\]]+\])?\s*\d{1,2}\s+[a-z]+\s+((?:18|19|20)\d{2})\b",
        r"(?i)\b(?:first\s+published(?:\s+online)?|published\s+online|publication\s+date|date\s+of\s+publication|date\s+of\s+patent)\b[^\n]{0,80}?\b((?:18|19|20)\d{2})\b",
        r"(?i)(?:©|\(c\)|copyright(?:\s*©)?)\s*(?:by[^\n]{0,90}?,\s*)?((?:18|19|20)\d{2})\b",
    ];
    for pattern in FALLBACKS {
        let years: std::collections::BTreeSet<i64> = Regex::new(pattern)
            .unwrap()
            .captures_iter(&text)
            .flatten()
            .filter_map(|caps| first_year(&caps))
            .collect();
        if years.len() == 1 {
            return years.iter().next().copied();
        }
    }
    if Regex::new(r"(?i)\bdegree\s+of\b|\bdoctor\s+of\s+philosophy\b")
        .unwrap()
        .is_match(&text)
        .unwrap_or(false)
    {
        let years: std::collections::BTreeSet<i64> = Regex::new(
            r"(?i)\b(?:January|February|March|April|May|June|July|August|September|October|November|December|Spring|Summer|Fall|Autumn|Winter)\s+((?:18|19|20)\d{2})\b",
        )
        .unwrap()
        .captures_iter(&text)
        .flatten()
        .filter_map(|caps| first_year(&caps))
        .collect();
        if years.len() == 1 {
            return years.iter().next().copied();
        }
    }
    None
}

/// Public placeholder check used by the pipeline's title fallback chain.
pub fn placeholder_title(title: &str, paper_id: &str, source_pdf: &str) -> bool {
    is_placeholder(title, paper_id, source_pdf)
}

/// Port of paper_titles.parsed_header: recover a title that Docling labelled as
/// a section heading when a real byline follows it inside the section text.
pub fn parsed_header(sections: &[Section]) -> Option<(String, Vec<String>)> {
    for section in sections.iter().take(6) {
        let name = section.name.trim().trim_end_matches(|c: char| matches!(c, '†' | '‡' | '*' | ' '));
        if matches!(name.to_lowercase().as_str(), "abstract" | "introduction" | "1. introduction" | "references") {
            break;
        }
        if !(15..=500).contains(&name.chars().count())
            || name.split_whitespace().count() < 3
            || !usable_title(name, "", "")
        {
            continue;
        }
        let lower = name.to_lowercase();
        if matches!(lower.as_str(), "body" | "communication" | "research article")
            || Regex::new(r"(?i)^(?:\d+[. ]|united states patent|journal\b|available online)")
                .unwrap()
                .is_match(name)
                .unwrap_or(false)
        {
            continue;
        }
        if section.page_start > 3 {
            continue;
        }
        let mut byline: Vec<String> = Vec::new();
        let mut names: Vec<String> = Vec::new();
        for line in section.text.lines().take(5) {
            if affiliation_re().is_match(line).unwrap_or(false) {
                break;
            }
            byline.push(line.to_string());
            let candidate = byline_names(&byline.join(" "));
            if !candidate.is_empty() {
                names = candidate;
            } else if !names.is_empty() {
                break;
            }
        }
        if names.len() >= 2 {
            return Some((name.split_whitespace().collect::<Vec<_>>().join(" "), names));
        }
    }
    None
}

/// Layout clusters can split an ORCID-separated byline across sections. For a
/// placeholder title only, verify an early heading against the embedded PDF
/// title/byline geometry instead of accepting a partial parsed author list.
pub fn embedded_header(sections: &[Section], lines: &[TextLine], meta_author: &str) -> Option<(String, Vec<String>)> {
    for section in sections.iter().take(6) {
        if matches!(section.name.trim().to_lowercase().as_str(), "abstract" | "introduction" | "1. introduction" | "references") {
            break;
        }
        let target = compact(&section.name);
        let anchor = lines.iter().filter(|line| {
            let text = compact(&line.text);
            line.page == section.page_start as usize && text.len() >= 12 && target.contains(&text)
        }).max_by_key(|line| compact(&line.text).len());
        let Some(anchor) = anchor else { continue };
        // Publisher citation sidebars can share the title/byline's y range.
        // Keep the heading's column, so a small citation at its left does not
        // become the first supposed author row.
        let column = lines.iter().filter(|line|
            line.page == anchor.page && line.x0 >= anchor.x0 - 3.0
        ).cloned().collect::<Vec<_>>();
        let authors = verified_authors(&column, &section.name, meta_author);
        if authors.len() < 2 { continue; }
        let candidate = Section {
            name: section.name.clone(), text: authors.join(", "),
            page_start: section.page_start, page_end: section.page_end,
        };
        if let Some(header) = parsed_header(&[candidate]) { return Some(header); }
    }
    None
}
/// Publication year from printed front matter, matching Python's strong-first
/// then labeled-date fallback.
pub fn recovered_year(lines: &[TextLine], page_count: usize, source_pdf: &str, sections: &[Section]) -> Option<i64> {
    let text = front_text(lines, page_count, source_pdf, sections);
    text_year(&text, true).or_else(|| text_year(&text, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, clean: &str, y: f32, size: f32) -> TextLine {
        TextLine { text: text.into(), clean: clean.into(), horizontal: true,
                   byline: clean.into(), metadata_y0: y, metadata_y1: y + size,
                   page: 1, x0: 20.0, y0: y, x1: 400.0, y1: y + size, size }
    }

    #[test]
    fn visible_title_uses_clean_byline_not_superscript_markers() {
        let title = "Interfacial nanobubbles under varying pressure fields";
        let lines = [
            line(title, title, 30.0, 20.0),
            line("Alice Smith 1 and Bob Jones 2", "Alice Smith and Bob Jones", 65.0, 10.0),
            line("Department of Chemical Engineering", "Department of Chemical Engineering", 80.0, 10.0),
            line("Abstract: measurements of nanobubble dynamics", "Abstract: measurements of nanobubble dynamics", 110.0, 10.0),
            line("Body text long enough to determine its typical font size", "Body text long enough to determine its typical font size", 150.0, 10.0),
        ];
        let refs = lines.iter().collect::<Vec<_>>();
        assert_eq!(visible_title(&refs, 792.0).as_deref(), Some(title));
        assert_eq!(verified_authors(&lines, title, ""), ["Alice Smith", "Bob Jones"]);
        let sections = [Section { name: title.into(), text: "and Bob Jones\nAbstract: body text".into(),
                                  page_start: 1, page_end: 1 }];
        assert!(parsed_header(&sections).is_none());
        assert_eq!(embedded_header(&sections, &lines, "").unwrap(),
                   (title.into(), vec!["Alice Smith".into(), "Bob Jones".into()]));
        let mut sidebar_lines = lines.to_vec();
        for line in &mut sidebar_lines { line.x0 += 180.0; line.x1 += 180.0; }
        let mut citation = line("8, 3493", "8, 3493", 55.0, 8.0);
        citation.x1 = 80.0;
        sidebar_lines.push(citation);
        assert!(verified_authors(&sidebar_lines, title, "").is_empty());
        assert_eq!(embedded_header(&sections, &sidebar_lines, "").unwrap().1,
                   ["Alice Smith", "Bob Jones"]);
    }

    #[test]
    fn copyright_is_not_an_institutional_anchor_for_a_single_name() {
        let title = "Water from interfaces to the bulk";
        let lines = [
            line(title, title, 30.0, 20.0),
            line("Introductory Lecture Papers", "Introductory Lecture Papers", 65.0, 10.0),
            line("Copyright 2009 all rights reserved", "Copyright 2009 all rights reserved", 80.0, 10.0),
            line("Further body text in this article", "Further body text in this article", 110.0, 10.0),
        ];
        assert!(visible_title(&lines.iter().collect::<Vec<_>>(), 792.0).is_none());
    }

    #[test]
    fn metadata_rows_drop_rotated_text_and_publisher_icons() {
        let mut rotated = line("Downloaded by Library", "Downloaded by Library", 20.0, 12.0);
        rotated.horizontal = false;
        let normal = line("Alice Smith\u{e923}", "Alice Smith\u{e923}", 40.0, 12.0);
        let rows = page_rows(&[&rotated, &normal], true);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].text, "Alice Smith");
        assert_eq!(byline_names("Alice Smith\u{e923}"), ["Alice Smith"]);
        assert_eq!(byline_names("S. Bl´azquez, Bob Jones"), ["S. Blázquez", "Bob Jones"]);
    }

    #[test]
    fn year_fallback_does_not_read_bibliography_or_recommendations() {
        assert_eq!(text_year("Title\nReferences\nCopyright 2019", false), None);
        assert_eq!(text_year("Title\nArticles You May\nCopyright 2019", false), None);
        assert_eq!(text_year("ARXIV:2401.12345v2 [physics] 10 JAN 2024", false), Some(2024));
        assert_eq!(text_year("Journal of Physics 2024 Vol. 10", true), Some(2024));
        assert_eq!(text_year("J. Phys. 2023, 10, 1\nJ. Phys. 2024, 10, 1", false), None);
    }

    #[test]
    fn scanned_front_matter_can_supply_a_printed_year() {
        let sections = [Section { name: "Body".into(),
            text: "ENVIRONMENTAL ENGINEERING SCIENCE\nVolume 35, Number 11, 2018".into(),
            page_start: 1, page_end: 1 }];
        assert_eq!(recovered_year(&[], 12, "scanned.pdf", &sections), Some(2018));
        assert!(verified_title("Some metadata title", &[], &[(1, 792.0)], "", "scanned.pdf").is_none());
    }

    #[test]
    fn valid_year_uses_the_current_calendar_year() {
        use chrono::Datelike;
        let year = chrono::Local::now().year() as i64;
        assert_eq!(valid_year(year + 1), Some(year + 1));
        assert_eq!(valid_year(year + 2), None);
        assert_eq!(valid_year(1799), None);
    }

    #[test]
    fn byline_splits_and_and_filters_affiliations() {
        let names = byline_names("Kalyani Agarwal, Mohit Trivedi, Claus-Dieter Ohl, and Neelkanth Nirmalkar*");
        assert_eq!(names, ["Kalyani Agarwal", "Mohit Trivedi", "Claus-Dieter Ohl", "Neelkanth Nirmalkar"]);
        assert!(byline_names("Department of Chemical Engineering, University of Alberta").is_empty());
    }

    #[test]
    fn title_placeholder_rules_match_python() {
        assert!(is_placeholder("12345678", "12345678", ""));
        assert!(is_placeholder("paper_12.pdf", "", ""));
        assert!(is_placeholder("untitled manuscript", "", ""));
        assert!(is_placeholder("Accepted Manuscript", "", ""));
        assert!(!is_placeholder("Dynamics of interfacial nanobubbles", "", ""));
        assert!(usable_title("On Nanobubble Dynamics", "", ""));
        assert!(!usable_title("Short", "", ""));
    }

    #[test]
    fn printed_citation_year_requires_one_unique_year() {
        assert_eq!(text_year("Langmuir 2023, 39, 5250-5262", true), Some(2023));
        assert_eq!(text_year("Received: November 11, 2022", true), None);
        assert_eq!(text_year("Copyright 2019 American Chemical Society", false), Some(2019));
    }
}
