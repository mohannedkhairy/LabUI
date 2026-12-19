//! Remote relevance scoring via LM Studio (port of retrieval/remote.py
//! RemoteReranker): affirmative-token likelihoods from top-20 logprobs of a
//! forced yes/no decision. NOT calibrated confidence — a ranking signal.
//! Concurrency 2 by default, or 1 in serial compatibility mode.

use anyhow::{Context, Result};
use labui_core::Config;
use serde_json::json;

#[derive(Clone)]
pub struct RemoteReranker {
    client: reqwest::Client,
    base_url: String,
    pub model: String,
    concurrency: usize,
    slots: std::sync::Arc<tokio::sync::Semaphore>,
}

impl RemoteReranker {
    pub fn from_config(cfg: &Config) -> Self {
        let concurrency = cfg.setting("RAG_RERANK_CONCURRENCY","2").parse().unwrap_or(2).clamp(1,2);
        Self {
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(std::time::Duration::from_secs(180))
                .build()
                .expect("http client"),
            base_url: cfg.lm_studio_url.trim_end_matches('/').to_string(),
            model: cfg.rerank_model.clone(),
            concurrency,
            slots: std::sync::Arc::new(tokio::sync::Semaphore::new(concurrency)),
        }
    }

    pub async fn score_pair(&self, query: &str, passage: &str) -> Result<f32> {
        let _permit = self.slots.acquire().await?;
        let response = self
            .client
            .post(format!("{}/chat/completions", self.base_url))
            .json(&json!({
                "model": self.model,
                "messages": [
                    {"role": "system", "content": "Judge whether the Document meets the requirements based on the Query and the Instruct provided. Note that the answer can only be \"yes\" or \"no\"."},
                    {"role": "user", "content": format!("<Instruct>: Given a scientific research question, retrieve passages that directly answer it.\n<Query>: {query}\n<Document>: {passage}")}
                ],
                "max_tokens": 1, "reasoning_effort": "none", "temperature": 0,
                "logprobs": true, "top_logprobs": 20, "stream": false
            }))
            .send()
            .await.context("Cannot reach the reranker. Check the running retrieval server.")?;
        let status = response.status();
        if !status.is_success() {
            // A remote error may contain the original passage or endpoint.
            // Classify only bounded error responses, never expose the payload.
            let mut response = response;
            let mut bytes = Vec::new();
            while let Ok(Some(chunk)) = response.chunk().await {
                if bytes.len() + chunk.len() > 16384 { break; }
                bytes.extend_from_slice(&chunk);
            }
            anyhow::bail!("Reranker returned HTTP {}. {}", status.as_u16(), error_category(&bytes));
        }
        let body: serde_json::Value = response.json().await.context("Invalid reranker response")?;
        Self::decode_score(&body)
    }

    fn decode_score(body: &serde_json::Value) -> Result<f32> {
        anyhow::ensure!(body["error"].is_null(), "The reranker reported a failed inference.");
        let choice = &body["choices"][0];
        let decision = choice["message"]["content"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_lowercase();
        let entry = &choice["logprobs"]["content"][0];
        let mut top: Vec<(String, f64)> = entry["top_logprobs"]
            .as_array()
            .context("reranker did not return token probabilities")?
            .iter()
            .map(|it| {
                (
                    it["token"].as_str().unwrap_or("").to_string(),
                    it["logprob"].as_f64().unwrap_or(f64::NAN),
                )
            })
            .collect();
        let own_token = entry["token"].as_str().unwrap_or("").to_string();
        let own_lp = entry["logprob"].as_f64().unwrap_or(f64::NAN);
        if !top.iter().any(|(t, _)| *t == own_token) {
            top.push((own_token, own_lp));
        }
        anyhow::ensure!(
            (decision == "yes" || decision == "no")
                && !top.is_empty()
                && top.iter().all(|(_, v)| v.is_finite() && *v <= 0.0001),
            "reranker returned an invalid relevance decision"
        );
        let score: f64 = top
            .iter()
            .filter(|(t, _)| t.trim().to_lowercase() == "yes")
            .map(|(_, v)| v.exp())
            .sum();
        anyhow::ensure!(
            score <= 1.0001 && !(decision == "yes" && score == 0.0),
            "reranker returned invalid affirmative probabilities"
        );
        Ok(score.min(1.0) as f32)
    }

    /// Return scores in input order, but observe errors in completion order.
    pub async fn predict(&self, pairs: &[(String, String)]) -> Result<Vec<f32>> {
        use futures_util::{StreamExt,TryStreamExt};
        // Keep requests owned by the search future. Detached tokio tasks used to
        // continue sending an entire batch after an error or user cancellation.
        let jobs = (0..pairs.len()).map(|i| async move {
            let (q,p) = &pairs[i];
            self.score_pair(q,p).await.map(|score| (i,score))
        });
        let scored: Vec<_> = futures_util::stream::iter(jobs)
            .buffer_unordered(self.concurrency).try_collect().await?;
        let mut result = vec![0.0; pairs.len()];
        for (i,score) in scored { result[i] = score; }
        Ok(result)
    }
}

fn error_category(bytes: &[u8]) -> &'static str {
    let message = String::from_utf8_lossy(bytes).to_ascii_lowercase();
    if message.contains("out of memory") || message.contains("failed to allocate") {
        "The server reported insufficient memory for reranking."
    } else if message.contains("startup was aborted") || message.contains("failed to load model") {
        "The server could not load the reranker. Check model loading logs."
    } else if message.contains("terminated") {
        "The server terminated reranking. Check the server logs for this request."
    } else {
        "Check the reranker model and server logs."
    }
}

/// rerank(): score title+text pairs, sort desc, take top_n (retrieval/rerank.py).
pub async fn rerank(
    model: &RemoteReranker,
    query: &str,
    chunks: &mut Vec<serde_json::Value>,
    top_n: usize,
) -> Result<()> {
    if chunks.is_empty() {
        return Ok(());
    }
    let pairs: Vec<(String, String)> = chunks
        .iter()
        .map(|c| {
            (
                query.to_string(),
                format!("{}\n{}", c["title"].as_str().unwrap_or(""), c["text"].as_str().unwrap_or("")),
            )
        })
        .collect();
    let scores = model.predict(&pairs).await?;
    let mut idx: Vec<usize> = (0..chunks.len()).collect();
    idx.sort_by(|a, b| scores[*b].partial_cmp(&scores[*a]).unwrap());
    let reordered: Vec<serde_json::Value> = idx.into_iter().take(top_n).map(|i| chunks[i].clone()).collect();
    *chunks = reordered;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{extract::State,http::StatusCode,response::{IntoResponse,Response},routing::post,Json,Router};
    use std::sync::{Arc,atomic::{AtomicUsize,Ordering}};
    #[test]
    fn decisions_and_error_categories_are_separate() {
        let mut value = json!({"choices":[{"message":{"content":"yes"},"logprobs":{"content":[{
            "token":"yes","logprob":-0.2,"top_logprobs":[{"token":"yes","logprob":-0.2}]
        }]}}]});
        assert!((RemoteReranker::decode_score(&value).unwrap() - (-0.2f32).exp()).abs() < 0.00001);
        value["error"] = json!("terminated");
        assert!(RemoteReranker::decode_score(&value).is_err());
        value["error"] = json!(null);
        value["choices"][0]["logprobs"]["content"][0]["top_logprobs"][0]["logprob"] = json!(5);
        assert!(RemoteReranker::decode_score(&value).is_err());
        let error = error_category(br#"{"error":"terminated","request":"private"}"#);
        assert!(error.contains("terminated") && !error.contains("private"));
        assert!(error_category(b"Engine protocol startup was aborted").contains("load"));
    }
    #[derive(Clone)]
    struct Fixture {hits:Arc<AtomicUsize>,active:Arc<AtomicUsize>,max:Arc<AtomicUsize>,fail:bool}
    struct Server {task:tokio::task::JoinHandle<()>,base:String,state:Fixture}
    impl Drop for Server {fn drop(&mut self){self.task.abort();}}
    async fn server(fail:bool)->Server {
        async fn handler(State(s):State<Fixture>,Json(body):Json<serde_json::Value>)->Response {
            s.hits.fetch_add(1,Ordering::SeqCst);
            if s.fail {
                if body["messages"][1]["content"].as_str().unwrap().contains("<Document>: fail") {
                    return (StatusCode::INTERNAL_SERVER_ERROR,"Failure fixture").into_response();
                }
                return std::future::pending().await;
            }
            let active=s.active.fetch_add(1,Ordering::SeqCst)+1;
            s.max.fetch_max(active,Ordering::SeqCst);
            tokio::task::yield_now().await;
            s.active.fetch_sub(1,Ordering::SeqCst);
            Json(json!({"choices":[{"message":{"content":"yes"},"logprobs":{"content":[{
                "token":"yes","logprob":-0.2,"top_logprobs":[{"token":"yes","logprob":-0.2},{"token":"no","logprob":-2.0}]
            }]}}]})).into_response()
        }
        let state=Fixture{hits:Default::default(),active:Default::default(),max:Default::default(),fail};
        let app=Router::new().route("/v1/chat/completions",post(handler)).with_state(state.clone());
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base=format!("http://{}/v1",listener.local_addr().unwrap());
        let task=tokio::spawn(async move {axum::serve(listener,app).await.unwrap();});
        Server{task,base,state}
    }
    #[tokio::test]
    async fn failed_batch_drops_pending_jobs_instead_of_detaching_forty_requests() {
        let fixture=server(true).await;
        let root=tempfile::tempdir().unwrap();
        let mut cfg=Config::standalone(root.path().into());cfg.lm_studio_url=fixture.base.clone();
        let ranker=RemoteReranker::from_config(&cfg);
        let mut pairs=vec![("query".into(),"wait".into()),("query".into(),"fail".into())];
        pairs.extend((2..40).map(|i|("query".into(),format!("waiting{i}"))));
        let result=tokio::time::timeout(std::time::Duration::from_secs(5),ranker.predict(&pairs)).await.unwrap();
        assert!(result.is_err());
        assert!(fixture.state.hits.load(Ordering::SeqCst)<=2);
    }
    #[tokio::test]
    async fn explicit_serial_mode_preserves_all_scores_and_limits_inference_to_one_request() {
        let fixture=server(false).await;
        let root=tempfile::tempdir().unwrap();
        let mut cfg=Config::standalone(root.path().into());cfg.lm_studio_url=fixture.base.clone();
        cfg.environment.insert("RAG_RERANK_CONCURRENCY".into(),"1".into());
        let ranker=RemoteReranker::from_config(&cfg);
        let pairs=(0..4).map(|i|("query".into(),format!("passage{i}"))).collect::<Vec<_>>();
        let other=ranker.clone();
        let (result,probe)=tokio::join!(ranker.predict(&pairs),other.score_pair("query","probe"));
        let result=result.unwrap();
        assert!(probe.is_ok());
        assert_eq!(result.len(),4);
        assert!(result.iter().all(|v|(*v-(-0.2f32).exp()).abs()<0.00001));
        assert_eq!(fixture.state.max.load(Ordering::SeqCst),1);
        assert_eq!(fixture.state.hits.load(Ordering::SeqCst),5);
    }
}
