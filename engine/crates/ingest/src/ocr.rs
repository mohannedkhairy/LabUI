//! Native PP-OCRv6 inference for pages without a usable text layer.
//!
//! Uses the same ONNX model family as the Python app's Docling RapidOCR path,
//! through oar-ocr, so no Python runtime or system OCR binary is required.
use anyhow::{Context, Result};
use labui_core::Config;
use oar_ocr::oarocr::{OAROCRBuilder, OAROCR};
use std::path::{Path, PathBuf};

pub const DET: &str = "PP-OCRv6_det_small.onnx";
pub const REC: &str = "PP-OCRv6_rec_small.onnx";
pub const DICT: &str = "ppocrv6_dict.txt";

pub fn model_dir(cfg: &Config) -> PathBuf {
    let override_path = cfg.setting("RAG_OCR_MODEL_DIR", "");
    if !override_path.is_empty() {
        return PathBuf::from(override_path);
    }
    let installed = cfg.data_dir.join("models/rapidocr");
    if installed.join(DET).is_file() {
        return installed;
    }
    if let Ok(exe) = std::env::current_exe() {
        for p in [
            exe.parent().unwrap_or(Path::new(".")).join("models/rapidocr"),
            exe.parent().unwrap_or(Path::new(".")).join("../../../.data/desktop-models/rapidocr"),
        ] {
            if p.join(DET).is_file() {
                return p;
            }
        }
    }
    installed
}

pub fn available(dir: &Path) -> bool {
    dir.join(DET).is_file() && dir.join(REC).is_file() && dir.join(DICT).is_file()
}

pub struct OcrEngine {
    pipeline: OAROCR,
}

impl OcrEngine {
    pub fn load(dir: &Path) -> Result<Self> {
        anyhow::ensure!(available(dir), "OCR models are not installed in {}", dir.display());
        // OAR keeps a process-global ORT environment. Install ours before any
        // OAR session exists so layout and OCR share one runtime.
        let env = labui_core::ort_env::shared()?;
        let _ = oar_ocr::core::inference::set_ort_environment(env);
        let pipeline = OAROCRBuilder::new(
            dir.join(DET).to_string_lossy().as_ref(),
            dir.join(REC).to_string_lossy().as_ref(),
            dir.join(DICT),
        )
        .build()
        .map_err(|e| anyhow::anyhow!("load PP-OCRv6: {e}"))?;
        Ok(Self { pipeline })
    }

    /// OCR one rendered page and return PDF-point text lines.
    pub fn lines(&self, page: usize, width: u32, height: u32, rgb: &[u8]) -> Result<Vec<crate::pdf::TextLine>> {
        let image = image::RgbImage::from_raw(width, height, rgb.to_vec())
            .context("rendered page has an inconsistent RGB buffer")?;
        let mut out = self
            .pipeline
            .predict(vec![image])
            .map_err(|e| anyhow::anyhow!("PP-OCRv6 inference: {e}"))?
            .into_iter()
            .flat_map(|r| r.text_regions)
            .filter_map(|region| {
                let text = region.text?.trim().to_string();
                if text.is_empty() || region.confidence.is_some_and(|c| c < 0.5) {
                    return None;
                }
                let points = region.bounding_box.points;
                let x0 = points.iter().map(|p| p.x).fold(f32::INFINITY, f32::min) / 2.0;
                let y0 = points.iter().map(|p| p.y).fold(f32::INFINITY, f32::min) / 2.0;
                let x1 = points.iter().map(|p| p.x).fold(f32::NEG_INFINITY, f32::max) / 2.0;
                let y1 = points.iter().map(|p| p.y).fold(f32::NEG_INFINITY, f32::max) / 2.0;
                Some(crate::pdf::TextLine {
                    clean: text.clone(),
                    byline: text.clone(),
                    text,
                    horizontal: true,
                    metadata_y0: y0,
                    metadata_y1: y1,
                    page,
                    x0,
                    y0,
                    x1,
                    y1,
                    size: (y1 - y0).max(1.0),
                })
            })
            .collect::<Vec<_>>();
        // Detection order is not reading order; within a layout cluster this
        // restores natural top-to-bottom, left-to-right line order.
        out.sort_by(|a, b| a.y0.total_cmp(&b.y0).then(a.x0.total_cmp(&b.x0)));
        Ok(out)
    }
}
