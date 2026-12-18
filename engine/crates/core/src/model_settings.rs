//! Independent-library settings: allowlisted model fields, never legacy env paths.
use crate::Config;
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, io::Write, path::Path};

pub const FILE_NAME: &str = "model-settings.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ModelSettings {
    pub lm_studio_url: String,
    pub gen_model: String,
    pub embed_model: String,
    pub embed_dim: usize,
    pub embed_instruction: String,
    pub rerank_provider: String,
    pub rerank_model: String,
    #[serde(default="default_rerank_concurrency")]
    pub rerank_concurrency: usize,
    pub temperature: f64,
    pub top_p: f64,
}
fn default_rerank_concurrency()->usize {2}

impl ModelSettings {
    /// Detect indexing between saving new settings and restarting. Never open
    /// vectors produced with the previous embedding identity under new settings.
    pub fn verify_index(cfg: &Config) -> Result<()> {
        if !cfg.rag_db_path().exists() { return Ok(()); }
        let conn = crate::db::open_readonly(&cfg.rag_db_path())?;
        let has_identity: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='embedding_identity')", [], |r| r.get(0))?;
        if !has_identity { return Ok(()); }
        let profile: String = conn.query_row("SELECT profile_json FROM embedding_identity WHERE id=1", [], |r| r.get(0))?;
        let profile: serde_json::Value = serde_json::from_str(&profile)?;
        ensure!(profile["model"].as_str() == Some(cfg.embed_model.as_str())
            && profile["dimensions"].as_u64() == Some(cfg.embed_dim as u64)
            && profile["query_instruction"].as_str() == Some(cfg.embed_instruction.as_str()),
            "Saved model settings do not match the initialized embedding index. Restore its model/dimensions/instruction; no vectors were modified.");
        Ok(())
    }

    pub fn from_config(cfg: &Config) -> Self {
        Self {
            lm_studio_url: cfg.lm_studio_url.clone(),
            gen_model: cfg.setting("LM_STUDIO_MODEL", &cfg.setting("RAG_GEN_MODEL", "")),
            embed_model: cfg.embed_model.clone(),
            embed_dim: cfg.embed_dim,
            embed_instruction: cfg.embed_instruction.clone(),
            rerank_provider: if cfg.rerank_provider == "lmstudio" { "lmstudio" } else { "off" }.into(),
            rerank_model: cfg.rerank_model.clone(),
            rerank_concurrency: cfg.setting("RAG_RERANK_CONCURRENCY","2").parse().unwrap_or(2).clamp(1,2),
            temperature: cfg.gen_temperature,
            top_p: cfg.gen_top_p,
        }
    }

    pub fn validate(&self) -> Result<()> {
        for value in [&self.lm_studio_url, &self.gen_model, &self.embed_model,
            &self.rerank_model, &self.embed_instruction] {
            ensure!(value.len() <= 4096 && !value.chars().any(char::is_control),
                "Model fields must be at most 4096 bytes with no control characters");
        }
        ensure!(!self.lm_studio_url.trim().is_empty(), "Model server URL is required");
        ensure!(!self.embed_model.trim().is_empty(), "Embedding model is required");
        ensure!((1..=16384).contains(&self.embed_dim), "Embedding dimensions must be 1–16384");
        ensure!(matches!(self.rerank_provider.as_str(), "off" | "lmstudio"), "Unsupported reranking provider");
        ensure!(self.rerank_provider == "off" || !self.rerank_model.trim().is_empty(), "Reranking model is required");
        ensure!((1..=2).contains(&self.rerank_concurrency),"Reranking concurrency must be 1 or 2");
        ensure!(self.temperature.is_finite() && (0.0..=2.0).contains(&self.temperature), "Temperature must be 0–2");
        ensure!(self.top_p.is_finite() && self.top_p > 0.0 && self.top_p <= 1.0, "Top-p must be greater than 0 and at most 1");
        Ok(())
    }

    pub fn environment(&self) -> HashMap<String, String> {
        [
            ("LM_STUDIO_URL", self.lm_studio_url.clone()),
            ("LM_STUDIO_MODEL", self.gen_model.clone()),
            ("RAG_EMBED_MODEL", self.embed_model.clone()),
            ("RAG_EMBED_DIM", self.embed_dim.to_string()),
            ("RAG_EMBED_QUERY_INSTRUCTION", self.embed_instruction.clone()),
            ("RAG_RERANK_PROVIDER", self.rerank_provider.clone()),
            ("RAG_RERANKER_MODEL", self.rerank_model.clone()),
            ("RAG_RERANK_CONCURRENCY", self.rerank_concurrency.to_string()),
            ("RAG_GEN_TEMPERATURE", self.temperature.to_string()),
            ("RAG_GEN_TOP_P", self.top_p.to_string()),
        ].into_iter().map(|(k, v)| (k.into(), v)).collect()
    }

    pub fn read(root: &Path) -> Result<Option<Self>> {
        let path = root.join(FILE_NAME);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e).context("Reading independent model settings"),
        };
        ensure!(text.len() <= 65536, "Model settings file is too large");
        let settings: Self = serde_json::from_str(&text).context("Invalid independent model settings")?;
        settings.validate()?;
        Ok(Some(settings))
    }

    pub fn save(&self, root: &Path) -> Result<()> {
        self.validate()?;
        std::fs::create_dir_all(root)?;
        // Persist atomically on Unix and Windows, without a partial-file window.
        let mut tmp = tempfile::NamedTempFile::new_in(root)?;
        serde_json::to_writer_pretty(tmp.as_file_mut(), self)?;
        tmp.write_all(b"\n")?;
        tmp.as_file().sync_all()?;
        tmp.persist(root.join(FILE_NAME))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_roundtrip_is_allowlisted_and_applies_only_to_independent_library() {
        let root = tempfile::tempdir().unwrap();
        let mut settings = ModelSettings::from_config(&Config::standalone(root.path().into()));
        settings.lm_studio_url = "http://127.0.0.1:4321/v1".into();
        settings.gen_model = "test-chat".into();
        settings.embed_model = "test-embedding".into();
        settings.embed_dim = 256;
        settings.rerank_provider = "lmstudio".into();
        settings.rerank_concurrency=1;
        settings.save(root.path()).unwrap();
        let cfg = Config::try_standalone(root.path().into()).unwrap();
        assert_eq!(cfg.lm_studio_url, settings.lm_studio_url);
        assert_eq!(cfg.embed_model, settings.embed_model);
        assert_eq!(cfg.embed_dim, 256);
        assert_eq!(cfg.setting("LM_STUDIO_MODEL", ""), "test-chat");
        assert_eq!(cfg.setting("RAG_RERANK_CONCURRENCY",""),"1");
        assert_eq!(cfg.rag_data_dir(), root.path().join("rag"));
        let mut legacy = Config::load(None);
        legacy.data_dir = root.path().into();
        assert!(!legacy.environment.contains_key("LM_STUDIO_MODEL"));
        let mut bad = serde_json::to_value(&settings).unwrap();
        bad["RAG_DATA_DIR"] = serde_json::json!("/forbidden");
        assert!(serde_json::from_value::<ModelSettings>(bad).is_err());
    }

    #[test]
    fn invalid_settings_do_not_silently_change_model_identity_on_startup() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join(FILE_NAME), "broken").unwrap();
        assert!(Config::try_standalone(root.path().into()).is_err());
    }

    #[test]
    fn saved_settings_cannot_relabel_an_index_initialized_before_restart() {
        let root = tempfile::tempdir().unwrap();
        let cfg = Config::standalone(root.path().into());
        let mut settings = ModelSettings::from_config(&cfg);
        settings.embed_model = "new-embedding".into();
        settings.save(root.path()).unwrap();
        std::fs::create_dir_all(cfg.rag_db_path().parent().unwrap()).unwrap();
        let conn = crate::db::open_rw(&cfg.rag_db_path()).unwrap();
        conn.execute_batch("CREATE TABLE embedding_identity(id INTEGER PRIMARY KEY, profile_json TEXT NOT NULL)").unwrap();
        let profile = serde_json::json!({
            "model": cfg.embed_model, "dimensions": cfg.embed_dim, "query_instruction": cfg.embed_instruction,
        });
        conn.execute("INSERT INTO embedding_identity VALUES(1,?)", [profile.to_string()]).unwrap();
        assert!(Config::try_standalone(root.path().into()).is_err());
    }
}
