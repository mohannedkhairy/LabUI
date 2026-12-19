//! Parity/dev CLI: audit a markdown/text file.
//! Usage: audit <path> [section]

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let path = args.get(1).cloned().unwrap_or_default();
    let section = args.get(2).map(String::as_str);
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let report = labui_writing::audit::audit_text(&text, section);
    println!("{}", serde_json::to_string(&report)?);
    Ok(())
}
