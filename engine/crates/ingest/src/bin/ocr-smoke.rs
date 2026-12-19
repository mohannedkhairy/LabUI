//! Development smoke test for native PP-OCRv6 inference on one PDF page.
use anyhow::{Context, Result};
use labui_ingest::pdf::PdfDoc;
use oar_ocr::oarocr::OAROCRBuilder;

fn main() -> Result<()> {
    let a = std::env::args().collect::<Vec<_>>();
    anyhow::ensure!(a.len() == 6, "usage: ocr-smoke DET REC DICT PDF PAGE");
    let page: usize = a[5].parse()?;
    let doc = PdfDoc::open(std::path::Path::new(&a[4]))?;
    let images = doc.render_page_range(page - 1, 1)?;
    let img = images.first().context("no rendered page")?;
    let rgb = image::RgbImage::from_raw(img.width, img.height, img.rgb.clone()).context("rgb")?;
    let ocr = OAROCRBuilder::new(a[1].as_str(), a[2].as_str(), a[3].as_str()).build().map_err(|e| anyhow::anyhow!("{e}"))?;
    let results = ocr.predict(vec![rgb]).map_err(|e| anyhow::anyhow!("{e}"))?;
    for r in &results {
        println!("regions={}", r.text_regions.len());
        for region in &r.text_regions {
            let (Some(text), Some(conf)) = (region.text.as_ref(), region.confidence) else { continue };
            let pts = &region.bounding_box.points;
            let x0 = pts.iter().map(|p| p.x).fold(f32::INFINITY, f32::min);
            let y0 = pts.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
            let x1 = pts.iter().map(|p| p.x).fold(f32::NEG_INFINITY, f32::max);
            let y1 = pts.iter().map(|p| p.y).fold(f32::NEG_INFINITY, f32::max);
            println!("{conf:.3}\t{x0:.1},{y0:.1},{x1:.1},{y1:.1}\t{text}");
        }
    }
    Ok(())
}
