//! Configuration compatible with the Python engine's `labui.env`.
//!
//! Precedence: explicit CLI flags > process env > labui.env file > defaults.
//! Only the keys the Rust engine needs so far are parsed; unknown keys are
//! ignored (the file remains the single source of truth for both engines).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Config {
    /// Independent desktop library: never inherit legacy config/path overrides
    /// or development-repository user content.
    pub standalone: bool,
    /// Private component settings from the env file; never expose via API.
    pub environment: HashMap<String,String>,
    pub data_dir: PathBuf,
    pub host: String,
    pub port: u16,
    /// Per-launch bearer token for the loopback API (desktop mode).
    /// None = no auth (headless server mode behind Tailscale, as today).
    pub token: Option<String>,
    /// Additional exact Host names accepted behind a private reverse proxy.
    pub trusted_hosts: Vec<String>,
    pub lm_studio_url: String,
    pub embed_model: String,
    pub embed_dim: usize,
    pub embed_instruction: String,
    pub rerank_provider: String,
    pub rerank_model: String,
    /// Gate for write paths (sessions etc.). Off while the Python service owns
    /// the live data dir; the adoption wizard turns it on (--allow-writes).
    pub allow_writes: bool,
    pub gen_temperature: f64,
    pub gen_top_p: f64,
    /// Directory containing the built React SPA (served by the engine).
    pub spa_dir: Option<PathBuf>,
    /// Optional override for the writing-projects root (RAG_MANUSCRIPTS_DIR).
    pub manuscripts_dir_override: Option<PathBuf>,
    /// Optional override for the writing-standard packs (RAG_SKILLS_DIR).
    pub skills_dir_override: Option<PathBuf>,
    pub notes_dir_override: Option<PathBuf>,
}

/// Best-effort repo root for dev builds (the bundled resources live there).
/// Returns None in a packaged install, where only the data dir is available.
fn dev_repo_root() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd);
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent().map(Path::to_path_buf);
        for _ in 0..5 {
            let Some(d) = dir else { break };
            candidates.push(d.clone());
            dir = d.parent().map(Path::to_path_buf);
        }
    }
    candidates
        .into_iter()
        .find(|p| p.join("Local_Rag").join("rag").exists())
}

/// Minimal KEY=VALUE parser for labui.env (quotes stripped, # comments).
pub fn parse_env_file(path: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Ok(text) = std::fs::read_to_string(path) else {
        return out;
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().trim_start_matches("export ").to_string();
        let mut value = value.trim().to_string();
        if (value.starts_with('"') && value.ends_with('"') && value.len() >= 2)
            || (value.starts_with('\'') && value.ends_with('\'') && value.len() >= 2)
        {
            value = value[1..value.len() - 1].to_string();
        }
        out.insert(key, value);
    }
    out
}

impl Config {
    /// Load from process env + optional labui.env file. CLI overrides are
    /// applied by the caller afterwards.
    pub fn load(env_file: Option<&Path>) -> Self {
        let file_vars = env_file.map(parse_env_file).unwrap_or_default();
        Self::from_settings(file_vars, false)
    }

    pub fn standalone(data_dir: PathBuf) -> Self {
        Self::try_standalone(data_dir).expect("invalid independent model settings")
    }

    pub fn try_standalone(data_dir: PathBuf) -> anyhow::Result<Self> {
        let settings = crate::model_settings::ModelSettings::read(&data_dir)?;
        let mut cfg = Self::from_settings(settings.as_ref().map(|s| s.environment()).unwrap_or_default(), true);
        cfg.data_dir = data_dir;
        if settings.is_some() {
            crate::model_settings::ModelSettings::verify_index(&cfg)?;
        }
        Ok(cfg)
    }

    fn from_settings(file_vars: HashMap<String, String>, standalone: bool) -> Self {
        let get = |key: &str, default: &str| -> String {
            (!standalone).then(|| std::env::var(key).ok()).flatten()
                .or_else(|| file_vars.get(key).cloned())
                .unwrap_or_else(|| default.to_string())
        };

        let data_dir = PathBuf::from(get("LABUI_DATA_DIR", ".data/labui"));
        let lm_studio_url = get("LM_STUDIO_URL", "http://localhost:1234/v1");
        Self {
            standalone,
            environment: file_vars.clone(),
            data_dir,
            host: get("LABUI_HOST", "127.0.0.1"),
            port: get("LABUI_PORT", "8770").parse().unwrap_or(8770),
            token: Some(get("LABUI_TOKEN", "")).filter(|t| !t.is_empty()),
            trusted_hosts: get("LABUI_TRUSTED_HOSTS", "").split(',').map(|s|s.trim().to_lowercase())
                .filter(|s|!s.is_empty()).collect(),
            lm_studio_url: lm_studio_url.clone(),
            embed_model: get("RAG_EMBED_MODEL", "BAAI/bge-m3"),
            embed_dim: get("RAG_EMBED_DIM", "1024").parse().unwrap_or(1024),
            embed_instruction: get(
                "RAG_EMBED_QUERY_INSTRUCTION",
                "Given a scientific research question, retrieve relevant passages and research findings that answer it.",
            ),
            rerank_provider: get("RAG_RERANK_PROVIDER", "local"),
            rerank_model: get("RAG_RERANKER_MODEL", "BAAI/bge-reranker-v2-m3"),
            allow_writes: false,
            gen_temperature: get("RAG_GEN_TEMPERATURE", "0.3").parse().unwrap_or(0.3),
            gen_top_p: get("RAG_GEN_TOP_P", "0.9").parse().unwrap_or(0.9),
            spa_dir: Some(get("LABUI_SPA_DIR", "")).filter(|t| !t.is_empty()).map(PathBuf::from),
            manuscripts_dir_override: {
                let v = get("RAG_MANUSCRIPTS_DIR", "");
                (!v.is_empty()).then(|| PathBuf::from(v))
            },
            skills_dir_override: {
                let v = get("RAG_SKILLS_DIR", "");
                (!v.is_empty()).then(|| PathBuf::from(v))
            },
            notes_dir_override: {
                let v=get("RAG_NOTES_DIR", "");
                (!v.is_empty()).then(||PathBuf::from(v))
            },
        }
    }

    /// Directory the Python app calls RAG_DATA_DIR (derived from LABUI_DATA_DIR).
    pub fn rag_data_dir(&self) -> PathBuf {
        let dir = self.setting("RAG_DATA_DIR", "");
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
        self.data_dir.join("rag")
    }

    pub fn setting(&self,key:&str,default:&str)->String {
        (!self.standalone).then(|| std::env::var(key).ok()).flatten()
            .or_else(||self.environment.get(key).cloned()).unwrap_or_else(||default.to_string())
    }

    pub fn manuscripts_db_path(&self) -> PathBuf {
        self.rag_data_dir().join("manuscripts.db")
    }

    /// Mirrors Python's notes root; never fall back to the development repo
    /// for a new library, which would leak writes out of an isolated data dir.
    pub fn notes_dir(&self) -> PathBuf {
        self.notes_dir_override.clone().unwrap_or_else(|| self.data_dir.join("notes"))
    }

    /// Python's JFR_DATA_DIR (`$JFR_DATA_DIR` or `$DATA/jfr`), holding
    /// `db.sqlite`, `attachments/`, and the corpus vectors.
    pub fn jfr_dir(&self) -> PathBuf {
        let dir = self.setting("JFR_DATA_DIR", "");
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
        self.data_dir.join("jfr")
    }

    pub fn jfr_db_path(&self) -> PathBuf {
        self.jfr_dir().join("db.sqlite")
    }

    pub fn jfr_attachments_dir(&self) -> PathBuf {
        self.jfr_dir().join("attachments")
    }

    /// Writing-project files. Honors RAG_MANUSCRIPTS_DIR. Otherwise mirrors the
    /// Python layout for an adopted install: the manuscripts root is a sibling of
    /// the app data dir (Python: RAG_ROOT/manuscripts), so prefer
    /// `<data>/manuscripts`; then the repo bundle for dev runs; then
    /// `<rag data>/manuscripts`.
    pub fn manuscripts_dir(&self) -> PathBuf {
        if let Some(p) = &self.manuscripts_dir_override {
            return p.clone();
        }
        if self.standalone {
            return self.data_dir.join("manuscripts");
        }
        let sibling = self.data_dir.join("manuscripts");
        if sibling.is_dir() {
            return sibling;
        }
        if let Some(repo) = dev_repo_root() {
            let p = repo.join("Local_Rag").join("rag").join("manuscripts");
            if p.exists() {
                return p;
            }
        }
        self.rag_data_dir().join("manuscripts")
    }

    /// User writing-style samples (Python: DATA_DIR/style).
    pub fn style_dir(&self) -> PathBuf {
        self.rag_data_dir().join("style")
    }

    /// Writing-standard packs. Honors RAG_SKILLS_DIR; prefers an installed copy
    /// under the data dir, then the repo bundle for dev builds.
    pub fn skills_dir(&self) -> PathBuf {
        if let Some(p) = &self.skills_dir_override {
            return p.clone();
        }
        let installed = self.rag_data_dir().join("skills");
        if installed.exists() {
            return installed;
        }
        if let Some(repo) = dev_repo_root() {
            let p = repo.join("Local_Rag").join("rag").join("skills");
            if p.exists() {
                return p;
            }
        }
        installed
    }

    /// rag.db location honors RAG_DATA_DIR exactly like the Python config.
    pub fn rag_db_path(&self) -> PathBuf {
        self.rag_data_dir().join("rag.db")
    }

    pub fn knowledge_db_path(&self) -> PathBuf {
        self.rag_data_dir().join("knowledge.db")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standalone_paths_never_fall_back_to_the_development_library() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().join("standalone-path-check");
        let cfg = Config::standalone(root.clone());
        assert!(cfg.standalone);
        assert_eq!(cfg.rag_db_path(), root.join("rag/rag.db"));
        assert_eq!(cfg.jfr_db_path(), root.join("jfr/db.sqlite"));
        assert_eq!(cfg.manuscripts_dir(), root.join("manuscripts"));
        assert_eq!(cfg.notes_dir(), root.join("notes"));
        assert_eq!(cfg.setting("HOME", "not-inherited"), "not-inherited");
        assert!(cfg.environment.is_empty());
        assert!(cfg.token.is_none());
    }

    #[test]
    fn parses_env_file_with_quotes_and_comments() {
        let dir = std::env::temp_dir().join(format!("labui-core-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("labui.env");
        std::fs::write(
            &file,
            "# comment\nLABUI_PORT=9000\nRAG_EMBED_MODEL=\"text-embedding-qwen3-embedding-4b\"\nexport FOO='bar'\n",
        )
        .unwrap();
        let vars = parse_env_file(&file);
        assert_eq!(vars["LABUI_PORT"], "9000");
        assert_eq!(vars["RAG_EMBED_MODEL"], "text-embedding-qwen3-embedding-4b");
        assert_eq!(vars["FOO"], "bar");
        std::fs::remove_dir_all(&dir).ok();
    }
}
