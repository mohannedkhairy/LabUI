//! Parity/dev CLI: print the writing brief for a section.
//! Usage: brief [section] [mode]

use labui_writing::{skills, Paths};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let section = args.get(1).map(String::as_str).filter(|s| !s.is_empty());
    let mode = args.get(2).map(String::as_str).unwrap_or("draft");
    let cfg = labui_core::Config::load(None);
    let paths = Paths::from_config(&cfg);
    let text = skills::build_writing_brief(&paths, section, mode, skills::DEFAULT_SKILL, skills::DEFAULT_BUDGET_CHARS, false);
    println!("{}", text);
    Ok(())
}
