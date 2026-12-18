//! LM Studio client: model listing/resolution + streaming chat.
//!
//! Python reaches LM Studio through the Ollama-compat adapter (/api/chat).
//! The Rust engine speaks LM Studio's OpenAI-compatible endpoint directly
//! (/v1/chat/completions, stream=true); context length is server-side in
//! LM Studio, so num_ctx has no equivalent to pass. Reasoning models get
//! enable_thinking=false via chat_template_kwargs (the adapter's `think:false`
//! equivalent) AND the think-stream filter stays as a safety net.

use anyhow::Result;
use futures_core::Stream;
use labui_core::Config;
use serde_json::{json, Value};

pub struct LmStudio {
    client: reqwest::Client,
    base_url: String,
    reasoning_effort: Option<String>,
}

impl Clone for LmStudio {
    fn clone(&self) -> Self {
        Self { client: self.client.clone(), base_url: self.base_url.clone(), reasoning_effort: self.reasoning_effort.clone() }
    }
}

pub fn is_reasoning_model(name: &str) -> bool {
    let n = name.to_lowercase();
    ["qwen3", "deepseek-r1", "-r1", "qwq", "reasoning", "thinking"]
        .iter()
        .any(|k| n.contains(k))
}

impl LmStudio {
    pub fn from_config(cfg: &Config) -> Self {
        Self {
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(std::time::Duration::from_secs(300))
                .build()
                .expect("http client"),
            base_url: cfg.lm_studio_url.trim_end_matches('/').to_string(),
            reasoning_effort: Some(cfg.setting("LM_STUDIO_REASONING_EFFORT", "")).filter(|s| !s.is_empty()),
        }
    }

    pub async fn list_model_ids(&self) -> Result<Vec<String>> {
        let resp: Value = self
            .client
            .get(format!("{}/models", self.base_url))
            .timeout(std::time::Duration::from_secs(8))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(resp["data"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|m| m["id"].as_str().map(str::to_string))
                    // Chat-capable only, like the Python adapter's /api/tags
                    // filter (LM Studio lists embedders/rerankers here too).
                    .filter(|id| {
                        let l = id.to_lowercase();
                        !l.contains("embedding") && !l.contains("rerank")
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    /// resolve_gen_model parity: pinned env (exact or base-name match), then
    /// RAG_GEN_PREFER substrings, then first available.
    pub async fn resolve_default(&self, cfg: &Config) -> Result<String> {
        let names = self.list_model_ids().await.unwrap_or_default();
        Ok(Self::default_from_names(cfg, &names))
    }

    fn default_from_names(cfg: &Config, names: &[String]) -> String {
        let pinned = Some(cfg.setting("LM_STUDIO_MODEL", ""))
            .filter(|s| !s.is_empty())
            .or_else(|| Some(cfg.setting("RAG_GEN_MODEL", "")).filter(|s| !s.is_empty()));
        if let Some(pin) = pinned {
            if names.contains(&pin) {
                return pin;
            }
            let base = pin.split(':').next().unwrap_or("");
            if let Some(n) = names.iter().find(|n| n.split(':').next().unwrap_or("") == base) {
                return n.clone();
            }
        }
        let prefer = cfg.setting("RAG_GEN_PREFER", "qwen3,qwen2.5,qwen,llama,gemma,mistral,phi");
        for pref in prefer.split(',') {
            let pref = pref.trim().to_lowercase();
            if pref.is_empty() {
                continue;
            }
            if let Some(n) = names.iter().find(|n| n.to_lowercase().contains(&pref)) {
                return n.clone();
            }
        }
        names.first().cloned().unwrap_or_default()
    }

    /// /api/rag/models payload shape (metadata fields LM Studio's OpenAI list
    /// does not expose stay null; the picker shows name + default).
    pub async fn models_payload(&self, cfg: &Config) -> Result<Value> {
        let names = self.list_model_ids().await?;
        let default = Self::default_from_names(cfg, &names);
        let models: Vec<Value> = names
            .iter()
            .map(|n| {
                json!({
                    "name": n, "modified_at": null, "size_bytes": 0, "size_gb": null,
                    "family": null, "parameter_size": null, "quantization": null,
                    "is_default": *n == default,
                })
            })
            .collect();
        Ok(json!({"default": default, "models": models}))
    }

    /// Stream chat tokens (SSE delta.content), think-filtered by the caller.
    pub fn stream_chat(
        &self,
        model: &str,
        messages: Vec<Value>,
        temperature: f64,
        top_p: f64,
    ) -> impl Stream<Item = Result<String>> + '_ {
        let mut payload = json!({
            "model": model,
            "messages": messages,
            "stream": true,
            "temperature": temperature,
            "top_p": top_p,
        });
        // Verified against this workstation's Qwen server (lm_studio_proxy.py):
        // reasoning_effort "none" disables thinking; chat_template_kwargs does not.
        let effort = self.reasoning_effort.clone();
        if effort.is_some() || model.to_lowercase().contains("qwen") {
            payload["reasoning_effort"] = json!(effort.unwrap_or_else(|| "none".into()));
        }
        let url = format!("{}/chat/completions", self.base_url);
        let client = self.client.clone();
        async_stream::stream! {
            let resp = client.post(&url).json(&payload).send().await;
            let resp = match resp {
                Ok(r) => r,
                Err(e) => { yield Err(anyhow::anyhow!("LM Studio request failed: {e}")); return; }
            };
            if let Err(e) = resp.error_for_status_ref() {
                yield Err(anyhow::anyhow!("LM Studio HTTP error: {e}"));
                return;
            }
            let mut bytes = resp.bytes_stream();
            let mut buf = String::new();
            use futures_util::StreamExt;
            while let Some(chunk) = bytes.next().await {
                let chunk = match chunk {
                    Ok(c) => c,
                    Err(e) => { yield Err(anyhow::anyhow!("stream read failed: {e}")); return; }
                };
                buf.push_str(&String::from_utf8_lossy(&chunk));
                while let Some(pos) = buf.find('\n') {
                    let line = buf[..pos].trim().to_string();
                    buf = buf[pos + 1..].to_string();
                    let Some(data) = line.strip_prefix("data:") else { continue };
                    let data = data.trim();
                    if data == "[DONE]" {
                        return;
                    }
                    let Ok(obj) = serde_json::from_str::<Value>(data) else { continue };
                    if let Some(tok) = obj["choices"][0]["delta"]["content"].as_str() {
                        if !tok.is_empty() {
                            yield Ok(tok.to_string());
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasoning_detection_matches_python() {
        assert!(is_reasoning_model("qwen/qwen3.8-27b"));
        assert!(is_reasoning_model("deepseek-r1:8b"));
        assert!(!is_reasoning_model("llama3.1:8b"));
    }
}
