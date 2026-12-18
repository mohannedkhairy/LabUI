//! Development-only interoperability diagnostics for the native journal stack.
//!
//! `specter-parity` checks Rust ONNX inference against the Python
//! sentence-transformers fixture emitted by tests-parity/export_specter_onnx.py.
//! `vectors-read`/`vectors-write` exercise qdrant-client's SQLite/pickle store.
use anyhow::{Context, Result};
use labui_journals::{
    embedding::Encoder,
    vectors::{Point, Vectors},
};
use serde_json::{json, Value};
use std::path::Path;

fn main() -> Result<()> {
    let args = std::env::args().collect::<Vec<_>>();
    match args.get(1).map(String::as_str) {
        Some("specter-parity") => specter(Path::new(args.get(2).context("model dir")?)),
        Some("vectors-read") => read(Path::new(args.get(2).context("store root")?), args.get(3).context("journal")?),
        Some("vectors-write") => write(
            Path::new(args.get(2).context("store root")?),
            args.get(3).context("journal")?,
            args.get(4).context("point id")?.parse().context("integer id")?,
        ),
        Some("recommend") => recommend(
            Path::new(args.get(2).context("tracker db")?),
            Path::new(args.get(3).context("vectors root")?),
            args.get(4).context("manuscript id")?,
            args.get(5).context("top n")?.parse().context("top n")?,
            args.get(6).context("top k")?.parse().context("top k")?,
            Path::new(args.get(7).context("specter model dir")?),
        ),
        _ => anyhow::bail!("usage: journals-check specter-parity MODEL_DIR | vectors-read ROOT JOURNAL | vectors-write ROOT JOURNAL ID | recommend DB VECTORS MANUSCRIPT TOP_N TOP_K MODEL_DIR"),
    }
}

fn specter(dir: &Path) -> Result<()> {
    let fixture: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("parity.json"))?)?;
    let texts = fixture["texts"]
        .as_array()
        .context("fixture texts")?
        .iter()
        .map(|v| v.as_str().context("text").map(str::to_string))
        .collect::<Result<Vec<_>>>()?;
    let expected = fixture["vectors"].as_array().context("fixture vectors")?;
    let mut encoder = Encoder::load(dir)?;
    let actual = encoder.encode(&texts)?;
    anyhow::ensure!(actual.len() == expected.len(), "vector count mismatch");
    let mut max_abs = 0f64;
    let mut max_cosine = 0f64;
    for (got, want) in actual.iter().zip(expected) {
        let want = want
            .as_array()
            .context("vector")?
            .iter()
            .map(|v| v.as_f64().context("component"))
            .collect::<Result<Vec<_>>>()?;
        anyhow::ensure!(want.len() == got.len(), "dimension mismatch");
        let mut dot = 0f64;
        for (a, b) in got.iter().zip(&want) {
            max_abs = max_abs.max((*a as f64 - b).abs());
            dot += *a as f64 * b;
        }
        max_cosine = max_cosine.max((1.0 - dot).abs());
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "vectors": actual.len(), "dim": actual[0].len(),
            "max_abs_error": max_abs, "max_cosine_error": max_cosine,
        }))?
    );
    anyhow::ensure!(max_abs < 2e-5, "Rust ONNX output differs from Python SentenceTransformer");
    Ok(())
}

fn read(root: &Path, journal: &str) -> Result<()> {
    let store = Vectors::open(root, true)?;
    let points = store.points(journal)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "count": points.len(),
            "points": points.iter().map(|p| json!({
                "id": p.id, "dim": p.vector.len(),
                "norm": p.vector.iter().map(|v| (*v as f64).powi(2)).sum::<f64>().sqrt(),
                "payload": p.payload,
            })).collect::<Vec<_>>(),
        }))?
    );
    Ok(())
}

fn write(root: &Path, journal: &str, id: i64) -> Result<()> {
    let mut store = Vectors::open(root, false)?;
    let mut vector = vec![0f32; 768];
    vector[0] = 1.0;
    vector[1] = 0.5;
    store.upsert(
        journal,
        &[Point {
            id,
            vector,
            payload: json!({"journal_id": journal, "doi": "10.9999/rust-interop"}),
        }],
    )?;
    println!("{}", json!({"written": id}));
    Ok(())
}

fn recommend(
    db: &Path,
    vectors_root: &Path,
    manuscript_id: &str,
    top_n: usize,
    top_k: usize,
    model_dir: &Path,
) -> Result<()> {
    let cfg = labui_core::Config::load(None);
    let policy = labui_journals::matching::Policy::load(&cfg)?;
    let paths = labui_lab::Paths { db: db.to_path_buf(), attachments: db.parent().unwrap_or(Path::new(".")).join("attachments"), read_only: true };
    let manuscript = labui_journals::matching::manuscript(&paths, manuscript_id)?;
    let store = Vectors::open(vectors_root, true)?;
    let mut encoder = Encoder::load(model_dir)?;
    let no_dense = std::env::var("JFR_NO_DENSE").is_ok();
    let results = labui_journals::matching::recommend(
        &paths,
        &manuscript,
        manuscript_id,
        &policy,
        if no_dense { None } else { Some(&store) },
        |texts| encoder.encode(texts),
        top_n,
        top_k,
    )?;
    println!("{}", serde_json::to_string_pretty(&results)?);
    Ok(())
}
