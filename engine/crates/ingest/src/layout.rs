//! Layout detection via the OFFICIAL docling ONNX export (Spike A contract):
//! images (N,3,640,640) uint8 bilinear + orig_target_sizes (N,2) int64 [w,h]
//! → labels/boxes/scores (300 queries). Model cached in the data dir; downloaded
//! from HuggingFace on first use (same one-time pattern as docling).

use anyhow::{Context, Result};
use ndarray::{Array2, Array4};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const MODEL_REPO: &str = "docling-project/docling-layout-heron-onnx";

pub struct Detection {
    pub label: String,
    pub score: f32,
    pub page: usize,
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

pub fn model_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("models").join("layout-heron-onnx")
}

/// Ensure model.onnx + config.json exist (download once from HF).
pub async fn ensure_model(dir: &Path) -> Result<()> {
    if dir.join("model.onnx").exists() && dir.join("config.json").exists() {
        return Ok(());
    }
    std::fs::create_dir_all(dir)?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(600))
        .build()?;
    for file in ["model.onnx", "config.json", "preprocessor_config.json"] {
        let url = format!("https://huggingface.co/{MODEL_REPO}/resolve/main/{file}");
        let mut response = client.get(&url).send().await?.error_for_status()?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        let mut size = 0u64;
        use std::io::Write;
        while let Some(bytes) = response.chunk().await? {
            size += bytes.len() as u64;
            tmp.write_all(&bytes)?;
        }
        anyhow::ensure!(size > 0, "Downloaded parsing model file is empty: {file}");
        tmp.as_file().sync_all()?;
        tmp.persist(dir.join(file))?;
    }
    Ok(())
}

pub struct LayoutModel {
    session: ort::session::Session,
    id2label: Vec<(i64, String)>,
}

impl LayoutModel {
    pub fn load(dir: &Path) -> Result<Self> {
        fn ort_err<R>(e: ort::Error<R>) -> anyhow::Error {
            anyhow::anyhow!("ort: {e}")
        }
        let env = labui_core::ort_env::shared()?;
        let session = ort::session::Session::builder(&env)
            .map_err(ort_err)?
            .with_optimization_level(ort::session::builder::GraphOptimizationLevel::Level3)
            .map_err(ort_err)?
            .commit_from_file(dir.join("model.onnx"))
            .map_err(ort_err)?;
        let cfg: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("config.json"))?)?;
        let id2label = cfg["id2label"]
            .as_object()
            .map(|m| {
                m.iter()
                    .map(|(k, v)| (k.parse::<i64>().unwrap_or(0), v.as_str().unwrap_or("").to_string()))
                    .collect()
            })
            .unwrap_or_default();
        Ok(Self { session, id2label })
    }

    pub fn detect(&mut self, images: &[crate::pdf::PageImage]) -> Result<Vec<Detection>> {
        // Bound activation memory independently of document length.
        let mut out=Vec::new();
        for batch in images.chunks(2){out.extend(self.detect_batch(batch)?);}
        Ok(out)
    }

    fn detect_batch(&mut self, images: &[crate::pdf::PageImage]) -> Result<Vec<Detection>> {
        if images.is_empty() {
            return Ok(vec![]);
        }
        let n = images.len();
        let mut input = Array4::<u8>::zeros((n, 3, 640, 640));
        let mut sizes = Array2::<i64>::zeros((n, 2));
        for (i, img) in images.iter().enumerate() {
            let src = image::RgbImage::from_raw(img.width, img.height, img.rgb.clone())
                .context("pixmap buffer size")?;
            let resized = image::imageops::resize(&src, 640, 640, image::imageops::FilterType::Triangle);
            for (y, row) in resized.rows().enumerate() {
                for (x, px) in row.enumerate() {
                    for c in 0..3 {
                        input[[i, c, y, x]] = px[c];
                    }
                }
            }
            sizes[[i, 0]] = img.width as i64;
            sizes[[i, 1]] = img.height as i64;
        }
        let inputs = ort::inputs![
            "images" => ort::value::Value::from_array(input).map_err(|e| anyhow::anyhow!("ort: {e:?}"))?,
            "orig_target_sizes" => ort::value::Value::from_array(sizes).map_err(|e| anyhow::anyhow!("ort: {e:?}"))?,
        ];
        let outputs = self.session.run(inputs).map_err(|e| anyhow::anyhow!("ort: {e:?}"))?;
        let labels = outputs[0].try_extract_tensor::<i64>().map_err(|e| anyhow::anyhow!("ort: {e:?}"))?;
        let boxes = outputs[1].try_extract_tensor::<f32>().map_err(|e| anyhow::anyhow!("ort: {e:?}"))?;
        let scores = outputs[2].try_extract_tensor::<f32>().map_err(|e| anyhow::anyhow!("ort: {e:?}"))?;
        let (lshape, ldata) = labels;
        let (_, bdata) = boxes;
        let (_, sdata) = scores;
        let queries = lshape[lshape.len() - 1] as usize;
        let mut out = Vec::new();
        for i in 0..n {
            for q in 0..queries {
                let score = sdata[i * queries + q];
                if score < 0.5 {
                    continue;
                }
                let lab = ldata[i * queries + q];
                let label = self
                    .id2label
                    .iter()
                    .find(|(id, _)| *id == lab)
                    .map(|(_, s)| s.clone())
                    .unwrap_or_else(|| lab.to_string());
                let b = &bdata[(i * queries + q) * 4..(i * queries + q) * 4 + 4];
                out.push(Detection {
                    label,
                    score,
                    page: images[i].page,
                    x0: b[0],
                    y0: b[1],
                    x1: b[2],
                    y1: b[3],
                });
            }
        }
        Ok(out)
    }
}
