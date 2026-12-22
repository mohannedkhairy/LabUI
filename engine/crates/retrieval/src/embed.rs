//! Remote embeddings via LM Studio (port of retrieval/remote.py RemoteEncoder).
//! Query format: `Instruct: {instruction}\nQuery: {query}`, L2-normalized f32.

use anyhow::{Context, Result};
use labui_core::Config;
use serde_json::json;

pub struct RemoteEncoder {
    client: reqwest::Client,
    base_url: String,
    pub model: String,
    pub dimensions: usize,
    instruction: String,
}

impl RemoteEncoder {
    pub fn from_config(cfg: &Config) -> Self {
        Self {
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(std::time::Duration::from_secs(180))
                .build()
                .expect("http client"),
            base_url: cfg.lm_studio_url.trim_end_matches('/').to_string(),
            model: cfg.embed_model.clone(),
            dimensions: cfg.embed_dim,
            instruction: cfg.embed_instruction.clone(),
        }
    }

    pub async fn encode(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        if texts.is_empty() {
            return Ok(vec![]);
        }
        let mut out = Vec::with_capacity(texts.len());
        for batch in texts.chunks(8) {
            let request = self
                .client
                .post(format!("{}/embeddings", self.base_url))
                .json(&json!({"model": self.model, "input": batch, "encoding_format": "float"}));
            let request = if std::env::var_os("LABUI_SUBSCRIBER_WORKER").is_some() {
                anyhow::ensure!(self.base_url == "https://inference.altare.global/v1", "Unrecognized hosted embedding endpoint");
                request.bearer_auth(std::env::var("LABUI_AI_KEY")?)
            } else { request };
            let response = request.send()
                .await.context("Cannot reach the embedding server")?;
            anyhow::ensure!(response.status().is_success(), "Embedding server returned HTTP {}. Check the model and endpoint.", response.status().as_u16());
            let resp = response.json().await.context("Invalid embedding server response")?;
            out.extend(decode_batch(&resp, batch.len(), self.dimensions)?);
        }
        Ok(out)
    }

    pub async fn encode_query(&self, query: &str) -> Result<Vec<f32>> {
        let text = format!("Instruct: {}\nQuery: {}", self.instruction, query);
        let mut v = self.encode(&[text]).await?;
        Ok(v.pop().context("empty embedding response")?)
    }
}

fn decode_batch(resp: &serde_json::Value, count: usize, dimensions: usize) -> Result<Vec<Vec<f32>>> {
    let items = resp["data"].as_array().context("embedding response missing data")?;
    anyhow::ensure!(items.len() == count, "embedding response index count mismatch");
    let mut out = vec![Vec::new(); count];
    for item in items {
        let index = match item.get("index") {
            None if count == 1 => 0,
            Some(value) => value.as_u64().context("invalid embedding index")?,
            None => anyhow::bail!("missing embedding index in batch"),
        };
        anyhow::ensure!(index < count as u64 && out[index as usize].is_empty(), "invalid or duplicate embedding index");
        let emb = item["embedding"].as_array().context("missing embedding array")?;
        anyhow::ensure!(emb.len() == dimensions, "expected {dimensions} dims, got {}", emb.len());
        let mut v = emb.iter().map(|x| x.as_f64().map(|v|v as f32).context("non-numeric embedding component"))
            .collect::<Result<Vec<_>>>()?;
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        anyhow::ensure!(norm > 0.0 && norm.is_finite(), "invalid embedding norm");
        for x in &mut v { *x /= norm; }
        out[index as usize] = v;
    }
    Ok(out)
}

#[test]
fn batch_requires_an_unambiguous_vector_for_every_input() {
    let mut data = json!({"data":[{"index":1,"embedding":[0,2]},{"index":0,"embedding":[3,0]}]});
    assert_eq!(decode_batch(&data,2,2).unwrap(),vec![vec![1.0,0.0],vec![0.0,1.0]]);
    data["data"][0]["embedding"][0] = json!(null);
    assert!(decode_batch(&data,2,2).is_err());
    data["data"][0]["embedding"][0] = json!(0);
    for bad in [json!(0), json!(2), json!(-1), json!(null)] {
        data["data"][0]["index"] = bad;
        assert!(decode_batch(&data,2,2).is_err());
    }
}
