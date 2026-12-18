//! Agent definitions exported verbatim from generation/agents.py (code data,
//! not user data). Skill-backed briefs (writing agent) arrive in M4; until
//! then resolve_system returns the base system prompt.

use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize, Clone)]
pub struct Agent {
    pub name: String,
    pub category: String,
    pub icon: String,
    pub description: String,
    pub placeholder: String,
    pub top_k: usize,
    pub examples: Vec<String>,
    pub system: String,
    pub instruction: String,
    #[serde(default = "yes")]
    pub cite_required: bool,
    #[serde(default)]
    pub skill: Option<String>,
}

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
struct AgentFile {
    default: String,
    agents: std::collections::HashMap<String, Agent>,
}

const AGENTS_JSON: &str = include_str!("../agents.json");

pub fn default_agent() -> String {
    let f: AgentFile = serde_json::from_str(AGENTS_JSON).expect("agents.json");
    f.default
}

pub fn get_agent(id: &str) -> Agent {
    let f: AgentFile = serde_json::from_str(AGENTS_JSON).expect("agents.json");
    f.agents
        .get(id)
        .or_else(|| f.agents.get(&f.default))
        .cloned()
        .expect("default agent present")
}

pub fn all_agents() -> std::collections::HashMap<String, Agent> {
    let f: AgentFile = serde_json::from_str(AGENTS_JSON).expect("agents.json");
    f.agents
}

/// UI metadata shape of /api/rag/agents (system prompt excluded, like Python).
pub fn agents_public() -> Value {
    let agents = all_agents();
    let mut out = serde_json::Map::new();
    for (id, a) in agents {
        out.insert(
            id,
            serde_json::json!({
                "name": a.name, "category": a.category, "icon": a.icon,
                "description": a.description, "placeholder": a.placeholder,
                "top_k": a.top_k, "examples": a.examples,
            }),
        );
    }
    Value::Object(out)
}

pub fn resolve_system(agent_id: &str) -> String {
    get_agent(agent_id).system
}