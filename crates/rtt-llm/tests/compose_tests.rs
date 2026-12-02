//! Tests for Say compose system prompts, `OpenAiClient::compose`, and `LlmSwitch::compose`
//! (`say-plan` 3.3, 6).

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use rtt_core::{CancelToken, ComposeRequest, Config, Lang, LlmError, Provider, Translator};
use rtt_llm::{compose_system_prompt, ApiKey, KeySource, LlmSwitch, OpenAiClient};
use serde_json::Value;

#[derive(Debug, Clone)]
struct RecordedRequest {
    body: Vec<u8>,
}

impl RecordedRequest {
    fn body_json(&self) -> Value {
        serde_json::from_slice(&self.body).expect("valid request JSON")
    }
}

struct MockServer {
    base_url: String,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockServer {
    fn spawn<F>(max_connections: usize, handler: F) -> Self
    where
        F: Fn(&RecordedRequest, &mut TcpStream) -> bool + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let reqs_bg = Arc::clone(&requests);
        let handler = Arc::new(handler);

        let handle = thread::spawn(move || {
            for _ in 0..max_connections {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                while let Some(req) = read_http_request(&mut stream) {
                    reqs_bg.lock().unwrap().push(req.clone());
                    if !handler(&req, &mut stream) {
                        break;
                    }
                }
            }
        });

        Self {
            base_url: format!("http://{addr}/v1"),
            requests,
            handle: Some(handle),
        }
    }

    fn base_url(&self) -> &str {
        &self.base_url
    }

    fn requests(&self) -> Vec<RecordedRequest> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn read_http_request(stream: &mut TcpStream) -> Option<RecordedRequest> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    let header_end;
    loop {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
    }

    let head = String::from_utf8_lossy(&buf[..header_end]);
    let mut headers = BTreeMap::new();
    for line in head.lines().skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let content_length: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);

    let mut body = buf[header_end..].to_vec();
    while body.len() < content_length {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(content_length);

    Some(RecordedRequest { body })
}

fn write_json_response(stream: &mut TcpStream, body: &str) {
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

#[test]
fn compose_system_prompt_snapshot_covers_ko_en_en_ko_and_ko_ja() {
    let ko_en = compose_system_prompt(Lang::Ko, Lang::En);
    assert_eq!(
        ko_en,
        "You translate what a Korean speaker wants to say out loud in a casual voice chat into natural spoken English within a single line. Keep it short and easy to say aloud. Keep proper nouns, product names, game titles, and technical terms in their original form. Output only the translation with no explanation, commentary, or surrounding quotes. If recent conversation lines are provided, use them only as reference for tone and terminology — do not translate them."
    );

    let en_ko = compose_system_prompt(Lang::En, Lang::Ko);
    assert_eq!(
        en_ko,
        "You translate what a English speaker wants to say out loud in a casual voice chat into natural spoken Korean within a single line. Keep it short and easy to say aloud. Keep proper nouns, product names, game titles, and technical terms in their original form. Use casual 반말 consistently. Output only the translation with no explanation, commentary, or surrounding quotes. If recent conversation lines are provided, use them only as reference for tone and terminology — do not translate them."
    );

    let ko_ja = compose_system_prompt(Lang::Ko, Lang::Ja);
    assert_eq!(
        ko_ja,
        "You translate what a Korean speaker wants to say out loud in a casual voice chat into natural spoken Japanese within a single line. Keep it short and easy to say aloud. Keep proper nouns, product names, game titles, and technical terms in their original form. Output only the translation with no explanation, commentary, or surrounding quotes. If recent conversation lines are provided, use them only as reference for tone and terminology — do not translate them."
    );
}

#[test]
fn openai_client_compose_sends_system_prompt_and_optional_context_and_parses_usage() {
    let server = MockServer::spawn(2, |_req, stream| {
        let body = r#"{
            "choices": [{"message": {"content": "  Hold on, give me a sec.  "}}],
            "usage": {"prompt_tokens": 64, "completion_tokens": 11, "prompt_tokens_details": {"cached_tokens": 16}}
        }"#;
        write_json_response(stream, body);
        false
    });

    let cfg = Config {
        provider: Provider::Custom,
        api_base: server.base_url().to_string(),
        translate_model: "gpt-5.4-mini".to_string(),
        ..Config::default()
    };
    let key = ApiKey::new("sk-test-compose-key").expect("valid key");
    let client = OpenAiClient::new(&cfg, KeySource::Static(key));
    let cancel = CancelToken::new();

    // 1. Without context.
    let out1 = client
        .compose(
            &ComposeRequest {
                text: "잠깐만 기다려 줘".to_string(),
                context: Vec::new(),
                source: Lang::Ko,
                target: Lang::En,
                prompt_context: None,
            },
            &cancel,
        )
        .expect("compose without context");
    assert_eq!(out1.text, "Hold on, give me a sec.");
    assert_eq!(out1.usage.model, "gpt-5.4-mini");
    assert_eq!(out1.usage.input_tokens, 64);
    assert_eq!(out1.usage.cached_input_tokens, 16);
    assert_eq!(out1.usage.output_tokens, 11);

    // 2. With conversation context.
    let out2 = client
        .compose(
            &ComposeRequest {
                text: "나도 바로 갈게".to_string(),
                context: vec![
                    "Are you queuing Valorant?".to_string(),
                    "We need one more.".to_string(),
                ],
                source: Lang::Ko,
                target: Lang::En,
                prompt_context: None,
            },
            &cancel,
        )
        .expect("compose with context");
    assert_eq!(out2.text, "Hold on, give me a sec.");

    let recorded = server.requests();
    assert_eq!(recorded.len(), 2);

    let first_json = recorded[0].body_json();
    assert_eq!(first_json["model"], "gpt-5.4-mini");
    assert_eq!(
        first_json["messages"][0]["content"],
        compose_system_prompt(Lang::Ko, Lang::En)
    );
    assert_eq!(first_json["messages"][1]["content"], "잠깐만 기다려 줘");

    let second_json = recorded[1].body_json();
    let user_msg = second_json["messages"][1]["content"]
        .as_str()
        .expect("user message string");
    assert!(user_msg.contains("Recent conversation (for reference only, do not translate):"));
    assert!(user_msg.contains("- Are you queuing Valorant?"));
    assert!(user_msg.contains("- We need one more."));
    assert!(user_msg.ends_with("나도 바로 갈게"));
}

#[test]
fn llm_switch_compose_returns_missing_key_when_empty_and_forwards_to_client_compose() {
    let server = MockServer::spawn(1, |_req, stream| {
        let body = r#"{
            "choices": [{"message": {"content": "I'm ready now."}}],
            "usage": {"prompt_tokens": 40, "completion_tokens": 5}
        }"#;
        write_json_response(stream, body);
        false
    });

    let req = ComposeRequest {
        text: "나 이제 준비됐어".to_string(),
        context: Vec::new(),
        source: Lang::Ko,
        target: Lang::En,
        prompt_context: None,
    };
    let cancel = CancelToken::new();

    let switch = LlmSwitch::new(None);
    assert_eq!(switch.compose(&req, &cancel), Err(LlmError::MissingKey));

    let cfg = Config {
        provider: Provider::Custom,
        api_base: server.base_url().to_string(),
        ..Config::default()
    };
    let key = ApiKey::new("sk-test-switch-key").expect("valid key");
    switch.replace(Some(OpenAiClient::new(&cfg, KeySource::Static(key))));

    let out = switch
        .compose(&req, &cancel)
        .expect("switch forwards compose");
    assert_eq!(out.text, "I'm ready now.");

    let recorded = server.requests();
    assert_eq!(recorded.len(), 1);
    let sent_system = recorded[0].body_json()["messages"][0]["content"]
        .as_str()
        .expect("system prompt")
        .to_string();
    assert_eq!(sent_system, compose_system_prompt(Lang::Ko, Lang::En));
}
