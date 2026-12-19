//! PDF text/geometry/render via mupdf (replaces PyMuPDF in the Python pipeline).

use anyhow::{Context, Result};
use std::path::Path;

/// Publication attachment validation, entirely local (no layout/model work).
pub fn readable_unencrypted_pdf(bytes: &[u8]) -> bool {
    mupdf::Document::from_bytes(bytes, "application/pdf").ok().is_some_and(|d|
        d.needs_password().ok() == Some(false) && d.page_count().is_ok_and(|n| n > 0))
}

/// Chat document attachment extraction only: no parsing models or library write.
pub fn attachment_text(bytes: &[u8], max_chars: usize) -> Result<String> {
    let doc = mupdf::Document::from_bytes(bytes, "application/pdf")?;
    anyhow::ensure!(!doc.needs_password()?, "PDF requires a password");
    let mut text = String::new();
    let mut remaining = max_chars;
    for i in 0..doc.page_count()? {
        if remaining == 0 { break; }
        if i > 0 { text.push('\n'); remaining -= 1; }
        let page = doc.load_page(i)?;
        let page = page.to_text_page(mupdf::text_page::TextPageFlags::empty())?.to_text()?;
        let page = page.chars().take(remaining).collect::<String>();
        remaining -= page.chars().count();
        text.push_str(&page);
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_text_removes_raised_glyphs_but_preserves_small_baseline_text() {
        let stream = "BT /F1 12 Tf 20 700 Td (Alice Smith) Tj /F1 7 Tf 5 Ts (1) Tj \
                      0 Ts /F1 12 Tf (, Bob Jones) Tj 0 -30 Td \
                      (Small ) Tj /F1 7 Tf (baseline) Tj 0 -30 Td \
                      /F1 12 Tf (Alan Burke) Tj /F1 7 Tf 5 Ts (2 ) Tj \
                      /F1 12 Tf 0 Ts (and Agata Exner) Tj ET";
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".into(),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
            format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
        ];
        let mut pdf = "%PDF-1.4\n".to_string();
        let mut offsets = vec![0];
        for (i, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", i + 1));
        }
        let xref = pdf.len();
        pdf.push_str("xref\n0 6\n0000000000 65535 f \n");
        for offset in &offsets[1..] {
            pdf.push_str(&format!("{offset:010} 00000 n \n"));
        }
        pdf.push_str(&format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF"));
        let doc = PdfDoc { doc: mupdf::Document::from_bytes(pdf.as_bytes(), "application/pdf").unwrap() };
        let lines = doc.text_lines().unwrap();
        assert!(lines[0].text.contains("Smith1"));
        assert!(lines[0].clean.contains("Smith, Bob"));
        assert!(!lines[0].clean.contains('1'));
        assert!(lines.iter().any(|l| l.clean.contains("baseline")));
        assert!(lines.iter().any(|l| l.byline.contains("Burke and Agata")));
    }
}

#[derive(Clone)]
pub struct TextLine {
    pub text: String,
    pub page: usize, // 1-based
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    /// Dominant glyph size in PDF points; used by verified title/byline layout.
    pub size: f32,
    /// Line text with raised-baseline glyphs removed, matching PyMuPDF's
    /// `include_superscripts=False` rows used for byline detection.
    pub clean: String,
    pub horizontal: bool,
    pub byline: String,
    /// PyMuPDF normalizes short font ascender/descender extents for metadata
    /// rows. Keep those bounds separate from native layout-assignment boxes.
    pub metadata_y0: f32,
    pub metadata_y1: f32,
}

pub struct PageImage {
    pub page: usize,
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

pub struct PdfDoc {
    doc: mupdf::Document,
}

impl PdfDoc {
    pub fn open(path: &Path) -> Result<Self> {
        let doc = mupdf::Document::open(path.to_str().context("non-utf8 path")?)
            .with_context(|| format!("open pdf {}", path.display()))?;
        Ok(Self { doc })
    }

    pub fn page_count(&self) -> Result<usize> {
        Ok(self.doc.page_count()? as usize)
    }

    pub fn metadata_title(&self) -> String {
        self.doc
            .metadata(mupdf::MetadataName::Title)
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn metadata_author(&self) -> String {
        self.doc
            .metadata(mupdf::MetadataName::Author)
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Page width and height in PDF points (1-based page number).
    pub fn page_size(&self, page: usize) -> Result<(f32, f32)> {
        let p = self.doc.load_page(page.saturating_sub(1) as i32)?;
        let b = p.bounds()?;
        Ok((b.x1 - b.x0, b.y1 - b.y0))
    }

    pub fn text_lines(&self) -> Result<Vec<TextLine>> {
        let mut out = Vec::new();
        for i in 0..self.page_count()? {
            let page = self.doc.load_page(i as i32)?;
            let tp = page.to_text_page(mupdf::text_page::TextPageFlags::PRESERVE_LIGATURES)?;
            for block in tp.blocks() {
                for line in block.lines() {
                    let b = line.bounds();
                    let mut text = String::new();
                    let mut size = 0f32;
                    for c in line.chars() {
                        if let Some(ch) = c.char() {
                            text.push(ch);
                            if ch.is_alphanumeric() {
                                size = size.max(c.size());
                            }
                        }
                    }
                    if text.trim().is_empty() {
                        continue;
                    }
                    let first = line.chars().next();
                    let baseline = first.as_ref().map(|c| c.origin().y).unwrap_or(0.0);
                    let horizontal = first.as_ref().is_some_and(|c| {
                        let q = c.quad();
                        (q.ur.y - q.ul.y).abs() < 0.01 && q.ur.x > q.ul.x
                    });
                    // PyMuPDF's detect_super_script compares glyph origins,
                    // not font sizes: small baseline text is not superscript.
                    let clean: String = line
                        .chars()
                        .filter_map(|c| {
                            let ch = c.char()?;
                            (!(horizontal && c.origin().y < baseline - c.size() * 0.1))
                                .then_some(ch)
                        })
                        .collect();
                    let glyphs = line.chars().filter_map(|c| {
                        Some((c.char()?, horizontal && c.origin().y < baseline - c.size() * 0.1))
                    }).collect::<Vec<_>>();
                    let mut byline = String::new();
                    let mut removed = false;
                    for (index, (ch, raised)) in glyphs.iter().enumerate() {
                        if *raised {
                            removed = true;
                            continue;
                        }
                        if removed && byline.chars().last().is_some_and(char::is_alphabetic) {
                            let next: String = glyphs[index..].iter().take(4).map(|(c, _)| c).collect();
                            if next.starts_with("and ") || next.starts_with('&') {
                                byline.push(' ');
                            }
                        }
                        byline.push(*ch);
                        removed = false;
                    }
                    let (mut metadata_y0, mut metadata_y1) = (b.y0, b.y1);
                    if horizontal && i < 3 {
                        metadata_y0 = f32::INFINITY;
                        metadata_y1 = f32::NEG_INFINITY;
                        for c in line.chars() {
                            let q = c.quad();
                            let mut y0 = q.ul.y.min(q.ur.y);
                            let mut y1 = q.ll.y.max(q.lr.y);
                            if let Some(font) = c.font() {
                                let (mut asc, mut desc) = (font.ascender(), font.descender());
                                if asc - desc + f32::EPSILON < 1.0 {
                                    if asc < 1e-3 { asc = 0.9; desc = -0.1; }
                                    let height = asc - desc;
                                    if height > 0.0 {
                                        y0 = c.origin().y - asc * c.size() / height;
                                        y1 = c.origin().y - desc * c.size() / height;
                                    }
                                }
                            }
                            metadata_y0 = metadata_y0.min(y0);
                            metadata_y1 = metadata_y1.max(y1);
                        }
                    }
                    out.push(TextLine {
                        text,
                        clean: if clean.trim().is_empty() { String::new() } else { clean },
                        horizontal,
                        byline,
                        metadata_y0,
                        metadata_y1,
                        page: i + 1,
                        x0: b.x0,
                        y0: b.y0,
                        x1: b.x1,
                        y1: b.y1,
                        size,
                    });
                }
            }
        }
        Ok(out)
    }

    /// Render pages at ~144 DPI (2x zoom), like the Python layout path.
    pub fn render_pages(&self, max_pages: usize) -> Result<Vec<PageImage>> {
        self.render_page_range(0,max_pages)
    }

    pub fn render_page_range(&self, start:usize, count:usize) -> Result<Vec<PageImage>> {
        let mut out = Vec::new();
        let n = self.page_count()?.min(start.saturating_add(count));
        for i in start..n {
            let page = self.doc.load_page(i as i32)?;
            let pix = page.to_pixmap(
                &mupdf::Matrix::new_scale(2.0, 2.0),
                &mupdf::Colorspace::device_rgb(),
                false,
                false,
            )?;
            out.push(PageImage {
                page: i + 1,
                width: pix.width() as u32,
                height: pix.height() as u32,
                rgb: pix.samples().to_vec(),
            });
        }
        Ok(out)
    }
}
