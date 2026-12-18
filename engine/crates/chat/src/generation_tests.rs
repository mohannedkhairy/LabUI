use super::*;
use crate::generation_settings::GenerationUpdate;
use axum::{extract::State,http::{HeaderMap,StatusCode},response::{IntoResponse,Response},routing::{get,post},Json,Router};
use std::sync::{Arc,Mutex};

#[derive(Clone)]
struct ServerState { calls:Arc<Mutex<Vec<(HeaderMap,Value)>>>, mode:Arc<Mutex<String>> }
struct Fixture { task:tokio::task::JoinHandle<()>, state:ServerState, base:String }
impl Drop for Fixture {fn drop(&mut self){self.task.abort();}}
async fn server() -> Fixture {
    let state=ServerState {calls:Default::default(),mode:Arc::new(Mutex::new("ok".into()))};
    async fn models(State(s):State<ServerState>,headers:HeaderMap)->Response {
        s.calls.lock().unwrap().push((headers,json!({"method":"models"})));
        Json(json!({"data":[{"id":"fixture-chat"},{"id":"fixture-embedding"}]})).into_response()
    }
    async fn chat(State(s):State<ServerState>,headers:HeaderMap,Json(body):Json<Value>)->Response {
        s.calls.lock().unwrap().push((headers.clone(),body.clone()));
        let mode=s.mode.lock().unwrap().clone();
        match mode.as_str() {
            "401"=>return (StatusCode::UNAUTHORIZED,"fixture-key echoed in a deliberately unsafe error body").into_response(),
            "429"=>return (StatusCode::TOO_MANY_REQUESTS,"fixture-key quota body").into_response(),
            "redirect"=>return (StatusCode::TEMPORARY_REDIRECT,[("location","http://127.0.0.1:9/should-never-receive-credentials")]).into_response(),
            "api-error"=>return Json(json!({"error":{"message":"fixture-key"}})).into_response(),
            _=>{},
        }
        let anthropic=headers.contains_key("x-api-key");
        if body["stream"]==false {
            return if anthropic {Json(json!({"stop_reason":"end_turn","content":[{"type":"text","text":"{\"claims\":[]}"}]})).into_response()}
                else {Json(json!({"error":null,"choices":[{"finish_reason":"stop","message":{"content":"{\"claims\":[]}"}}]})).into_response()};
        }
        let stream=match mode.as_str() {
            "truncated"=>"data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n".to_string(),
            "bad-json"=>"data: not-json\n\n".to_string(),
            "stream-error"=>"data: {\"type\":\"error\",\"error\":{\"message\":\"fixture-key\"}}\n\n".to_string(),
            "context"=>concat!("data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n",
                "data: {\"error\":\"Context length exceeded: fixture-key\"}\n\ndata: [DONE]\n\n").to_string(),
            _ if anthropic=>concat!(
                "event: content_block_delta\n","data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"hidden\"}}\n\n",
                "event: content_block_delta\n","data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"Δ café\"}}\n\n",
                "event: message_stop\n","data: {\"type\":\"message_stop\"}\n\n").to_string(),
            _=>concat!(
                ": ping\r\n\r\n","data: {\"error\":null,\"choices\":[{\"delta\":{\"reasoning_content\":\"hidden\"}}]}\r\n\r\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"Δ café\"}}]}\r\n\r\n",
                "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\r\n\r\n","data: [DONE]\r\n\r\n").to_string(),
        };
        ([(reqwest::header::CONTENT_TYPE,"text/event-stream")],stream).into_response()
    }
    let app=Router::new().route("/v1/models",get(models)).route("/v1/messages",post(chat))
        .route("/v1/chat/completions",post(chat)).with_state(state.clone());
    let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base=format!("http://{}/v1",listener.local_addr().unwrap());
    let task=tokio::spawn(async move{axum::serve(listener,app).await.unwrap();});
    Fixture {task,state,base}
}
fn client(provider:Provider,base:&str,background:bool)->GenerationClient {
    let fixture=tempfile::tempdir().unwrap();
    let cfg=Config::standalone(fixture.path().to_path_buf());
    let mut profile=Profile::default_for(provider,&cfg);
    profile.base_url=base.into();profile.model="fixture-chat".into();
    profile.allow_cloud_context=true;profile.allow_background=background;
    let store=GenerationStore::new().updated(&cfg,GenerationUpdate {profile,api_key:Some("fixture-key".into()),
        clear_key:false,remember_key:false,activate:true}).unwrap();
    GenerationClient::from_store(&cfg,&store)
}
#[test]
fn sse_decoder_preserves_split_utf8_multiline_crlf_and_final_frames() {
    let mut decoder=SseDecoder::default();let mut result=vec![];
    let input=": comment\r\nevent: message\r\ndata: {\"text\":\r\ndata: \"Δ café\"}\r\n\r\ndata: [DONE]";
    for byte in input.as_bytes() {result.extend(decoder.push(&[*byte]).unwrap());}
    result.extend(decoder.finish().unwrap());
    assert_eq!(serde_json::from_str::<Value>(&result[0]).unwrap()["text"],"Δ café");
    assert_eq!(result[1],"[DONE]");
    assert!(SseDecoder::default().push(&vec![b'x';1024*1024+1]).is_err());
}
#[tokio::test]
async fn all_cloud_protocols_stream_text_with_correct_headers_and_no_local_options() {
    let fixture=server().await;
    for provider in [Provider::Openai,Provider::Anthropic,Provider::Alibaba,Provider::OpenaiCompatible] {
        let client=client(provider,&fixture.base,false);
        let mut stream=Box::pin(client.stream_chat("fixture-chat",vec![json!({"role":"system","content":"System instructions"}),
            json!({"role":"user","content":"A question"})],0.3,0.9));
        let mut output=String::new();
        while let Some(token)=stream.next().await {output.push_str(&token.unwrap());}
        assert_eq!(output,"Δ café");
        let calls=fixture.state.calls.lock().unwrap();let (headers,payload)=calls.last().unwrap();
        assert!(payload.get("reasoning_effort").is_none());assert!(payload.get("temperature").is_none());assert!(payload.get("top_p").is_none());
        assert!(!payload.to_string().contains("fixture-key"));
        if provider==Provider::Anthropic {
            assert_eq!(headers["x-api-key"],"fixture-key");assert_eq!(headers["anthropic-version"],"2023-06-01");
            assert!(!headers.contains_key("authorization"));assert_eq!(payload["system"],"System instructions");
            assert_eq!(payload["messages"].as_array().unwrap().len(),1);
        } else {
            assert_eq!(headers["authorization"],"Bearer fixture-key");assert!(!headers.contains_key("x-api-key"));
            assert_eq!(payload["messages"].as_array().unwrap().len(),2);
        }
        assert_eq!(payload[if provider==Provider::Openai {"max_completion_tokens"}else{"max_tokens"}],4096);
    }
}
#[tokio::test]
async fn errors_redirects_and_interrupted_streams_are_not_silent_success_or_retried() {
    let fixture=server().await;
    for mode in ["401","429","redirect","api-error","bad-json","stream-error","truncated","context"] {
        *fixture.state.mode.lock().unwrap()=mode.into();
        let client=client(Provider::Openai,&fixture.base,false);
        let before=fixture.state.calls.lock().unwrap().len();
        let result:Vec<_>=client.stream_chat("fixture-chat",vec![json!({"role":"user","content":"Test"})],0.3,0.9).collect().await;
        assert!(result.iter().any(Result::is_err),"{mode}");
        if mode=="context" {
            assert_eq!(result[0].as_ref().unwrap(), "partial");
            assert!(result.last().unwrap().as_ref().unwrap_err().to_string().contains("context"));
        }
        for item in result {if let Err(e)=item {assert!(!e.to_string().contains("fixture-key"));}}
        assert_eq!(fixture.state.calls.lock().unwrap().len(),before+1,"No retry/fallback/redirect for {mode}");
    }
}
#[tokio::test]
async fn structured_extraction_requires_opt_in_and_uses_provider_native_schema() {
    let fixture=server().await;
    let schema=json!({"type":"object","properties":{"claims":{"type":"array","items":{"type":"string"}}},"required":["claims"],"additionalProperties":false});
    for provider in [Provider::Openai,Provider::Anthropic,Provider::Alibaba] {
        let blocked=client(provider,&fixture.base,false);
        let before=fixture.state.calls.lock().unwrap().len();
        assert!(blocked.complete_json("fixture-chat",vec![],&schema).await.is_err());
        assert_eq!(fixture.state.calls.lock().unwrap().len(),before);
        let allowed=client(provider,&fixture.base,true);
        assert_eq!(allowed.complete_json("fixture-chat",vec![json!({"role":"system","content":"Extract JSON"}),
            json!({"role":"user","content":"Passage"})],&schema).await.unwrap(),"{\"claims\":[]}");
        let calls=fixture.state.calls.lock().unwrap();let payload=&calls.last().unwrap().1;
        match provider {
            Provider::Anthropic=>assert_eq!(payload["output_config"]["format"]["schema"],schema),
            Provider::Alibaba=>{assert_eq!(payload["response_format"]["type"],"json_object");assert!(payload["messages"][0]["content"].as_str().unwrap().contains("schema"));},
            _=>assert_eq!(payload["response_format"]["json_schema"]["schema"],schema),
        }
    }
}
#[tokio::test]
async fn discovery_and_probes_are_separate_and_checkpoint_identity_includes_provider_endpoint() {
    let fixture=server().await;let client=client(Provider::Openai,&fixture.base,false);
    assert_eq!(client.resolve_default().await.unwrap(),"fixture-chat");
    assert!(fixture.state.calls.lock().unwrap().is_empty(),"Resolving a configured cloud model is not inference");
    assert_eq!(client.list_model_ids().await.unwrap(),vec!["fixture-chat"]);
    assert_eq!(fixture.state.calls.lock().unwrap()[0].1["method"],"models");
    client.probe().await.unwrap();
    let calls=fixture.state.calls.lock().unwrap();let payload=&calls.last().unwrap().1;
    assert_eq!(payload["messages"],json!([{"role":"user","content":"Reply with OK."}]));
    assert_eq!(payload["max_completion_tokens"],64);
    let other=super::tests::client(Provider::Anthropic,&fixture.base,true);
    assert_ne!(client.checkpoint_model("same-model"),other.checkpoint_model("same-model"));
}
