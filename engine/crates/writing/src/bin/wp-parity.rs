//! Parity/dev CLI: print projects and exports for the configured data dir.
//! Usage: RAG_DATA_DIR=... RAG_MANUSCRIPTS_DIR=... cargo run -p labui-writing --bin wp-parity

use labui_writing::Paths;

fn main() -> anyhow::Result<()> {
    let cfg = labui_core::Config::load(None);
    let paths = Paths::from_config(&cfg);
    let projects = labui_writing::list_projects(&paths)?;
    let mut out = serde_json::Map::new();
    out.insert("manuscripts_root".into(), serde_json::json!(paths.manuscripts_root));
    out.insert("manuscripts_db".into(), serde_json::json!(paths.manuscripts_db));
    let mut list = Vec::new();
    for p in &projects {
        let id = p.get("id").and_then(|v| v.as_str()).unwrap_or("");
        let citations = labui_writing::project_citations(&paths, id)?;
        list.push(serde_json::json!({
            "project": p,
            "citations": citations,
            "export_md": labui_writing::render_export_md(&paths, id)?,
            "export_bibtex": labui_writing::render_bibtex(&citations),
        }));
    }
    out.insert("projects".into(), serde_json::Value::Array(list));
    println!("{}", serde_json::to_string_pretty(&out)?);
    Ok(())
}
