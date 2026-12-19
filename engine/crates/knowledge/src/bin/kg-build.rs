//! Parity/dev CLI: build the research map for the configured data dir.
//! Usage: RAG_DATA_DIR=... LABUI_DATA_DIR=... cargo run -p labui-knowledge --bin kg-build

fn main() -> anyhow::Result<()> {
    let cfg = labui_core::Config::load(None);
    let stats = labui_knowledge::map::build_index(&cfg, None, &|done, total| {
        if done % 100 == 0 || done == total {
            eprintln!("mapping {done}/{total}");
        }
    })?;
    println!("{}", serde_json::to_string(&stats)?);
    Ok(())
}