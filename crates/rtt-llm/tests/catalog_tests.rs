//! Integration tests for `rtt-llm::catalog`, `LlmSwitch`, and `resolve_key`
//! covering `onboard-plan` tests C-T1..C-T7 and the `#[ignore]` C-10 live verification.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::thread;
use std::time::Duration;

use rtt_core::{
    CancelToken, Config, KeyOrigin, Lang, LlmAvailability, LlmError, ModelKind, ModelPurpose,
    Provider, ReplyRequest, ReplySuggester, SentenceId, TranslateRequest, Translator,
};
use rtt_llm::catalog::{
    fetch_public_prices, fetch_public_prices_from, list_models, lookup_public_price,
    parse_public_prices_json, probe_model, public_price_key, CatalogError,
    ANTHROPIC_VERSION_HEADER,
};
use rtt_llm::{
    resolve_key, ApiKey, KeySource, KeyStore, LlmSwitch, MemoryKeyStore, OpenAiClient, StoredKey,
    PROVIDER_MISMATCH_NOTICE,
};
use serde_json::Value;

#[derive(Debug, Clone)]
struct RecordedReq {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

impl RecordedReq {
    fn body_json(&self) -> Value {
        serde_json::from_slice(&self.body).expect("valid request JSON")
    }
}

struct MockServer {
    base_url: String,
    requests: Arc<Mutex<Vec<RecordedReq>>>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockServer {
    fn spawn<F>(handler: F) -> Self
    where
        F: Fn(&RecordedReq, &mut TcpStream, usize) + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");
        listener.set_nonblocking(true).expect("set nonblocking");

        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let reqs_bg = Arc::clone(&requests);
        let stop_bg = Arc::clone(&stop);
        let call_num = Arc::new(AtomicUsize::new(0));
        let handler = Arc::new(handler);

        let handle = thread::spawn(move || {
            while !stop_bg.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                        if let Some(req) = read_http_request(&mut stream) {
                            let idx = call_num.fetch_add(1, Ordering::SeqCst);
                            reqs_bg.lock().unwrap().push(req.clone());
                            handler(&req, &mut stream, idx);
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            base_url: format!("http://{addr}/v1"),
            requests,
            stop,
            handle: Some(handle),
        }
    }

    fn base_url(&self) -> &str {
        &self.base_url
    }

    fn requests(&self) -> Vec<RecordedReq> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn read_http_request(stream: &mut TcpStream) -> Option<RecordedReq> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 2048];
    let header_end;
    loop {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos;
            break;
        }
    }

    let header_text = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = header_text.lines();
    let req_line = lines.next()?;
    let mut parts = req_line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();

    let mut headers = BTreeMap::new();
    let mut content_len = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key == "content-length" {
                content_len = val.parse().unwrap_or(0);
            }
            headers.insert(key, val);
        }
    }

    let mut body = buf[header_end + 4..].to_vec();
    while body.len() < content_len {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(content_len);

    Some(RecordedReq {
        method,
        path,
        headers,
        body,
    })
}

fn write_json(stream: &mut TcpStream, status: u16, body: &str) {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        429 => "Too Many Requests",
        _ => "Error",
    };
    let resp = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

fn write_sse(stream: &mut TcpStream, body: &str) {
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

#[test]
fn c_t1_catalog_parsing_classification_and_date_hiding_across_providers() {
    let key = ApiKey::new("sk-test-catalog-1234").expect("key");

    // 1. OpenAI: C-2 speech/other/-pro filtering + date-suffix hiding + C-3 gpt-5.4-mini default + built-in price
    let openai_srv = MockServer::spawn(|req, stream, _| {
        assert_eq!(req.method, "GET");
        assert_eq!(req.path, "/v1/models");
        assert_eq!(
            req.headers.get("authorization").map(String::as_str),
            Some("Bearer sk-test-catalog-1234")
        );
        write_json(
            stream,
            200,
            r#"{
              "data": [
                {"id": "gpt-5.4-mini"},
                {"id": "gpt-5.4-mini-2026-03-17"},
                {"id": "gpt-4o"},
                {"id": "gpt-4o-2024-08-06"},
                {"id": "o3-pro"},
                {"id": "whisper-1"},
                {"id": "gpt-4o-transcribe"},
                {"id": "text-embedding-3-small"},
                {"id": "dall-e-3"},
                {"id": "omni-moderation-latest"},
                {"id": "gpt-5-codex"}
              ]
            }"#,
        );
    });
    let cat = list_models(Provider::OpenAi, openai_srv.base_url(), &key).expect("openai list");
    let chat_ids: Vec<&str> = cat.chat.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(chat_ids, vec!["gpt-5.4-mini", "gpt-4o"]);
    assert!(cat.chat[0].suggested);
    assert!(cat.chat[0].price.is_some());
    assert!(!cat.chat[1].suggested);
    let speech_ids: Vec<&str> = cat.speech.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(speech_ids, vec!["gpt-4o-transcribe", "whisper-1"]);
    assert_eq!(cat.other_count, 5); // o3-pro, text-embedding-3-small, dall-e-3, omni-moderation-latest, gpt-5-codex

    // 2. Gemini: strips "models/" prefix
    let gemini_srv = MockServer::spawn(|_req, stream, _| {
        write_json(
            stream,
            200,
            r#"{
              "data": [
                {"id": "models/gemini-2.5-flash"},
                {"id": "models/gemini-2.5-flash-lite"},
                {"id": "models/gemini-2.5-pro"},
                {"id": "models/imagen-3.0"},
                {"id": "models/gemini-2.0-flash-live-001"}
              ]
            }"#,
        );
    });
    let g_cat = list_models(Provider::Gemini, gemini_srv.base_url(), &key).expect("gemini list");
    let g_chat: Vec<&str> = g_cat.chat.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(
        g_chat,
        vec![
            "gemini-2.5-flash-lite",
            "gemini-2.5-flash",
            "gemini-2.5-pro"
        ]
    );
    assert!(g_cat.chat[0].suggested);
    assert_eq!(g_cat.speech.len(), 1);
    assert_eq!(g_cat.speech[0].id, "gemini-2.0-flash-live-001");
    assert_eq!(g_cat.other_count, 1);

    // 3. Anthropic: x-api-key + anthropic-version + ?limit=1000, all Chat, compact date hiding
    let anth_key = ApiKey::new("sk-ant-test-key-5678").expect("anth key");
    let anth_srv = MockServer::spawn(|req, stream, _| {
        assert_eq!(req.method, "GET");
        assert_eq!(req.path, "/v1/models?limit=1000");
        assert_eq!(
            req.headers.get("x-api-key").map(String::as_str),
            Some("sk-ant-test-key-5678")
        );
        assert_eq!(
            req.headers.get("anthropic-version").map(String::as_str),
            Some(ANTHROPIC_VERSION_HEADER)
        );
        assert!(!req.headers.contains_key("authorization"));
        write_json(
            stream,
            200,
            r#"{
              "data": [
                {"id": "claude-sonnet-4-5"},
                {"id": "claude-sonnet-4-5-20250929"},
                {"id": "claude-haiku-4-5-20251001"}
              ]
            }"#,
        );
    });
    let a_cat =
        list_models(Provider::Anthropic, anth_srv.base_url(), &anth_key).expect("anthropic list");
    let a_chat: Vec<&str> = a_cat.chat.iter().map(|m| m.id.as_str()).collect();
    // claude-sonnet-4-5-20250929 hidden (base exists); claude-haiku-4-5-20251001 kept (no base) & suggested
    assert_eq!(
        a_chat,
        vec!["claude-haiku-4-5-20251001", "claude-sonnet-4-5"]
    );
    assert!(a_cat.chat[0].suggested);
    assert_eq!(a_cat.speech.len(), 0);
    assert_eq!(a_cat.other_count, 0);

    // 4. OpenRouter: GET /key first, then GET /models, output_modalities & pricing * 1e6
    let or_key = ApiKey::new("sk-or-v1-test-9999").expect("or key");
    let or_srv = MockServer::spawn(|req, stream, _| match req.path.as_str() {
        "/v1/key" => {
            assert_eq!(
                req.headers.get("authorization").map(String::as_str),
                Some("Bearer sk-or-v1-test-9999")
            );
            write_json(stream, 200, r#"{"data":{"label":"ok"}}"#);
        }
        "/v1/models" => {
            write_json(
                stream,
                200,
                r#"{
                  "data": [
                    {
                      "id": "openai/gpt-5.4-mini",
                      "architecture": {"output_modalities": ["text"]},
                      "pricing": {"prompt": "0.00000075", "completion": "0.0000045", "input_cache_read": "0.000000075"}
                    },
                    {
                      "id": "meta-llama/llama-3.3-70b-instruct:free",
                      "architecture": {"output_modalities": ["text"]},
                      "pricing": {"prompt": "0", "completion": "0"}
                    },
                    {
                      "id": "vendor/image-gen",
                      "architecture": {"output_modalities": ["image"]},
                      "pricing": {"prompt": "0.000001", "completion": "0.000002"}
                    }
                  ]
                }"#,
            );
        }
        other => panic!("unexpected OpenRouter path: {other}"),
    });
    let or_cat =
        list_models(Provider::OpenRouter, or_srv.base_url(), &or_key).expect("openrouter list");
    assert_eq!(or_srv.requests().len(), 2);
    assert_eq!(or_srv.requests()[0].path, "/v1/key");
    assert_eq!(or_srv.requests()[1].path, "/v1/models");
    assert_eq!(or_cat.chat.len(), 2);
    assert_eq!(or_cat.chat[0].id, "openai/gpt-5.4-mini");
    assert!(or_cat.chat[0].suggested);
    let p = or_cat.chat[0].price.expect("openrouter price");
    assert!((p.input - 0.75).abs() < 1e-9);
    assert!((p.cached_input - 0.075).abs() < 1e-9);
    assert!((p.output - 4.5).abs() < 1e-9);
    assert_eq!(or_cat.other_count, 1);

    // 5. Groq & NVIDIA classification + empty chat error
    let groq_srv = MockServer::spawn(|_req, stream, _| {
        write_json(
            stream,
            200,
            r#"{
              "data": [
                {"id": "llama-3.1-8b-instant"},
                {"id": "whisper-large-v3-turbo"},
                {"id": "meta-llama/llama-guard-4-12b"},
                {"id": "canopylabs/orpheus-v1-english"}
              ]
            }"#,
        );
    });
    let groq_cat = list_models(Provider::Groq, groq_srv.base_url(), &key).expect("groq list");
    assert_eq!(groq_cat.chat.len(), 1);
    assert_eq!(groq_cat.chat[0].id, "llama-3.1-8b-instant");
    assert!(groq_cat.chat[0].suggested);
    assert_eq!(groq_cat.speech.len(), 2);
    assert_eq!(groq_cat.other_count, 1);

    let nv_srv = MockServer::spawn(|_req, stream, _| {
        write_json(
            stream,
            200,
            r#"{
              "data": [
                {"id": "nvidia/llama-3.1-nemotron-70b-instruct"},
                {"id": "nvidia/nv-embedqa-e5-v5"},
                {"id": "nvidia/nv-rerankqa-mistral-4b-v3"}
              ]
            }"#,
        );
    });
    let nv_cat = list_models(Provider::Nvidia, nv_srv.base_url(), &key).expect("nvidia list");
    assert_eq!(nv_cat.chat.len(), 1);
    assert_eq!(nv_cat.other_count, 2);
    assert_eq!(nv_cat.chat[0].kind, ModelKind::Chat);

    // Empty chat list returns specific error
    let empty_srv = MockServer::spawn(|_req, stream, _| {
        write_json(stream, 200, r#"{"data": [{"id": "whisper-1"}]}"#);
    });
    let empty_err = list_models(Provider::OpenAi, empty_srv.base_url(), &key).unwrap_err();
    assert_eq!(
        empty_err,
        CatalogError::Other("No chat models available for this key.".to_string())
    );
}

#[test]
fn c_t3_probe_ladder_handles_400_fallback_cap_401_and_empty_responses() {
    let key = ApiKey::new("sk-probe-secret-7777").expect("key");

    // 1. Translate: `none` 400 (reasoning error) -> `minimal` 200 succeeds
    let srv_ladder = MockServer::spawn(|req, stream, _| {
        let body = req.body_json();
        let effort = body.get("reasoning_effort").and_then(Value::as_str);
        if effort == Some("none") {
            write_json(
                stream,
                400,
                r#"{"error":{"message":"Unsupported value: 'none' for reasoning_effort"}}"#,
            );
        } else if effort == Some("minimal") {
            write_json(
                stream,
                200,
                r#"{"choices":[{"message":{"content":"안녕, 내 목소리 들려?"}}]}"#,
            );
        } else {
            panic!("unexpected effort: {effort:?}");
        }
    });
    let probe = probe_model(
        Provider::OpenAi,
        srv_ladder.base_url(),
        &key,
        "gpt-5-mini",
        ModelPurpose::Translate,
        Lang::Ko,
    )
    .expect("probe minimal");
    assert_eq!(srv_ladder.requests().len(), 2);
    assert_eq!(
        probe.extra.get("reasoning_effort"),
        Some(&Value::String("minimal".to_string()))
    );

    // 2. Reply (SSE streaming): skips none/minimal/low -> `{}` succeeds
    let srv_reply = MockServer::spawn(|req, stream, _| {
        let body = req.body_json();
        assert_eq!(body.get("stream"), Some(&Value::Bool(true)));
        assert_eq!(
            body.get("stream_options")
                .and_then(|v| v.get("include_usage")),
            Some(&Value::Bool(true))
        );
        if body.get("reasoning_effort").is_some() {
            write_json(
                stream,
                400,
                r#"{"error":{"message":"Unrecognized request argument: reasoning_effort"}}"#,
            );
        } else {
            write_sse(
                stream,
                "data: {\"choices\":[{\"delta\":{\"content\":\"Yes, loud \"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"and clear.\"}}]}\n\ndata: [DONE]\n\n",
            );
        }
    });
    let reply_probe = probe_model(
        Provider::Groq,
        srv_reply.base_url(),
        &key,
        "llama-3.1-8b-instant",
        ModelPurpose::Reply,
        Lang::Ko,
    )
    .expect("reply probe empty extra");
    assert_eq!(srv_reply.requests().len(), 4);
    assert!(reply_probe.extra.is_empty());

    // 3. All 4 rungs return 400 -> fails after exactly 4 calls (upper bound)
    let srv_all_400 = MockServer::spawn(|_req, stream, _| {
        write_json(
            stream,
            400,
            r#"{"error":{"message":"invalid reasoning_effort parameter"}}"#,
        );
    });
    let err_400 = probe_model(
        Provider::OpenAi,
        srv_all_400.base_url(),
        &key,
        "bad-model",
        ModelPurpose::Translate,
        Lang::Ko,
    )
    .unwrap_err();
    assert_eq!(srv_all_400.requests().len(), 4);
    assert!(matches!(err_400, CatalogError::Other(_)));

    // 4. 401 -> CatalogError::BadKey immediately (1 call only)
    let srv_401 = MockServer::spawn(|_req, stream, _| {
        write_json(stream, 401, r#"{"error":{"message":"Unauthorized"}}"#);
    });
    let err_401 = probe_model(
        Provider::OpenAi,
        srv_401.base_url(),
        &key,
        "gpt-5.4-mini",
        ModelPurpose::Translate,
        Lang::Ko,
    )
    .unwrap_err();
    assert_eq!(err_401, CatalogError::BadKey);
    assert_eq!(srv_401.requests().len(), 1);

    // 5. Empty 200 response -> fails immediately (1 call only)
    let srv_empty = MockServer::spawn(|_req, stream, _| {
        write_json(
            stream,
            200,
            r#"{"choices":[{"message":{"content":"   "}}]}"#,
        );
    });
    let err_empty = probe_model(
        Provider::OpenAi,
        srv_empty.base_url(),
        &key,
        "gpt-5.4-mini",
        ModelPurpose::Translate,
        Lang::Ko,
    )
    .unwrap_err();
    assert!(matches!(err_empty, CatalogError::Other(_)));
    assert_eq!(srv_empty.requests().len(), 1);
}

#[test]
fn c_t4_and_c_t5_custom_url_rejection_and_key_redaction_over_http() {
    let key = ApiKey::new("sk-topsecret-never-appear-4321").expect("key");

    // C-T5: http://example.com rejected before any network call
    let bad_url_err = list_models(Provider::Custom, "http://example.com/v1", &key).unwrap_err();
    assert!(matches!(bad_url_err, CatalogError::Other(_)));

    // C-T4: HTTP error echoing key never exposes key
    let srv_leak = MockServer::spawn(|_req, stream, _| {
        write_json(
            stream,
            500,
            r#"{"error":{"message":"upstream failure for sk-topsecret-never-appear-4321 Bearer sk-other-999"}}"#,
        );
    });
    let leak_err = list_models(Provider::Custom, srv_leak.base_url(), &key).unwrap_err();
    let msg = leak_err.to_string();
    assert!(!msg.contains("sk-topsecret-never-appear-4321"));
    assert!(!msg.contains("sk-other-999"));
    assert!(msg.contains("[REDACTED]"));
}

#[test]
fn c_t6_llm_switch_hot_swaps_clients_and_preserves_in_flight_calls() {
    // Empty switch -> MissingKey & available() == false
    let switch = LlmSwitch::new(None);
    assert!(!switch.available());
    let req = TranslateRequest {
        id: SentenceId(1),
        text: "Hello.".to_string(),
        context: Vec::new(),
        source: Some(Lang::En),
        target: Lang::Ko,
        prompt_context: None,
    };
    let cancel = CancelToken::new();
    assert_eq!(
        switch.translate(&req, &cancel).unwrap_err(),
        LlmError::MissingKey
    );
    assert_eq!(
        switch
            .suggest(
                &ReplyRequest {
                    lines: vec!["Hello.".to_string()],
                    conversation: Some(Lang::En),
                    gloss: Lang::Ko,
                    prompt_context: None,
                },
                &mut |_| {},
                &cancel,
            )
            .unwrap_err(),
        LlmError::MissingKey
    );

    // Server A pauses briefly via Barrier so replace() runs while call #1 is in-flight!
    let entered_a = Arc::new(Barrier::new(2));
    let release_a = Arc::new(Barrier::new(2));
    let entered_bg = Arc::clone(&entered_a);
    let release_bg = Arc::clone(&release_a);

    let srv_a = MockServer::spawn(move |_req, stream, _| {
        entered_bg.wait();
        release_bg.wait();
        write_json(
            stream,
            200,
            r#"{"choices":[{"message":{"content":"from-client-A"}}]}"#,
        );
    });

    let srv_b = MockServer::spawn(|_req, stream, _| {
        write_json(
            stream,
            200,
            r#"{"choices":[{"message":{"content":"from-client-B"}}]}"#,
        );
    });

    let cfg_a = Config {
        provider: Provider::Custom,
        api_base: srv_a.base_url().to_string(),
        ..Config::default()
    };
    let cfg_b = Config {
        provider: Provider::Custom,
        api_base: srv_b.base_url().to_string(),
        ..Config::default()
    };
    let key_a = ApiKey::new("sk-client-a-1111").expect("key a");
    let key_b = ApiKey::new("sk-client-b-2222").expect("key b");

    switch.replace(Some(OpenAiClient::new(&cfg_a, KeySource::Static(key_a))));
    assert!(switch.available());

    let sw_call = Arc::clone(&switch);
    let req_call = req.clone();
    let in_flight = thread::spawn(move || sw_call.translate(&req_call, &CancelToken::new()));

    // Wait until Server A has received request #1, then hot-swap to Server B.
    entered_a.wait();
    switch.replace(Some(OpenAiClient::new(&cfg_b, KeySource::Static(key_b))));

    // Call #2 runs on Client B immediately while Call #1 is still in-flight on Client A.
    let out_b = switch.translate(&req, &cancel).expect("client B succeeds");
    assert_eq!(out_b.text, "from-client-B");

    // Release Client A and verify Call #1 finished on Client A.
    release_a.wait();
    let out_a = in_flight.join().unwrap().expect("client A succeeds");
    assert_eq!(out_a.text, "from-client-A");

    // Replace with None -> unavailable again
    switch.replace(None);
    assert!(!switch.available());
}

#[test]
fn c_t7_resolve_key_priority_and_provider_mismatch_notice() {
    let store = MemoryKeyStore::new();
    let env_key = ApiKey::new("sk-env-openai-1111").expect("env");
    let stored_openai = ApiKey::new("sk-stored-openai-2222").expect("stored openai");
    let stored_groq = ApiKey::new("gsk_stored_groq_3333").expect("stored groq");

    // Case 1: Stored key matching config.provider wins over env
    store
        .save(&StoredKey {
            provider: Provider::OpenAi,
            key: stored_openai.clone(),
        })
        .unwrap();
    let cfg_openai = Config::default();
    let r1 = resolve_key(&store, &KeySource::Static(env_key.clone()), &cfg_openai);
    assert_eq!(r1.key, Some(stored_openai));
    assert_eq!(r1.origin, Some(KeyOrigin::Stored));
    assert!(r1.notices.is_empty());

    // Case 2: Stored key provider mismatch emits exact notice; falls back to OPENAI_API_KEY when config.provider == OpenAi
    store
        .save(&StoredKey {
            provider: Provider::Groq,
            key: stored_groq.clone(),
        })
        .unwrap();
    let r2 = resolve_key(&store, &KeySource::Static(env_key.clone()), &cfg_openai);
    assert_eq!(r2.key, Some(env_key.clone()));
    assert_eq!(r2.origin, Some(KeyOrigin::EnvVar));
    assert_eq!(r2.notices, vec![PROVIDER_MISMATCH_NOTICE.to_string()]);

    // Case 2b: Provider mismatch for non-OpenAi does NOT fall back to OPENAI_API_KEY
    let cfg_gemini = Config {
        provider: Provider::Gemini,
        ..Config::default()
    };
    let r2b = resolve_key(&store, &KeySource::Static(env_key.clone()), &cfg_gemini);
    assert_eq!(r2b.key, None);
    assert_eq!(r2b.origin, None);
    assert_eq!(r2b.notices, vec![PROVIDER_MISMATCH_NOTICE.to_string()]);

    // Case 3: No stored key -> env var for OpenAi, None for non-OpenAi
    store.delete().unwrap();
    let r3a = resolve_key(&store, &KeySource::Static(env_key.clone()), &cfg_openai);
    assert_eq!(r3a.key, Some(env_key));
    assert_eq!(r3a.origin, Some(KeyOrigin::EnvVar));
    assert!(r3a.notices.is_empty());

    let r3b = resolve_key(&store, &KeySource::Missing, &cfg_openai);
    assert_eq!(r3b.key, None);
    assert_eq!(r3b.origin, None);
    assert!(r3b.notices.is_empty());

    // Stored key matching non-OpenAi works
    store
        .save(&StoredKey {
            provider: Provider::Groq,
            key: stored_groq.clone(),
        })
        .unwrap();
    let cfg_groq = Config {
        provider: Provider::Groq,
        ..Config::default()
    };
    let r4 = resolve_key(&store, &KeySource::Missing, &cfg_groq);
    assert_eq!(r4.key, Some(stored_groq));
    assert_eq!(r4.origin, Some(KeyOrigin::Stored));
    assert!(r4.notices.is_empty());
}

/// Live provider verification gated by `#[ignore]` (4.2 C-10).
///
/// Reads API keys from process environment or Windows `HKCU\Environment` (never prints key values)
/// and stays strictly within C-10 call budgets (1 list + at most 1 translate probe per provider).
#[test]
#[ignore = "live C-10 verification against OpenAI, OpenRouter, Groq, and NVIDIA (opt-in)"]
fn c_10_live_catalog_and_probe_smoke() {
    fn read_env_or_hkcu(name: &str) -> Option<ApiKey> {
        if let Ok(v) = std::env::var(name) {
            if let Some(k) = ApiKey::new(v) {
                return Some(k);
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            use std::process::Command;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let output = Command::new("reg.exe")
                .args(["query", r"HKCU\Environment", "/v", name])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
                .ok()?;
            if !output.status.success() {
                return None;
            }
            let stdout = String::from_utf8_lossy(&output.stdout);
            for line in stdout.lines() {
                let trimmed = line.trim();
                let Some(rest) = trimmed.strip_prefix(name) else {
                    continue;
                };
                let rest = rest.trim_start();
                let val = rest
                    .strip_prefix("REG_SZ")
                    .or_else(|| rest.strip_prefix("REG_EXPAND_SZ"))
                    .map(str::trim)?;
                if let Some(k) = ApiKey::new(val) {
                    return Some(k);
                }
            }
            None
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    let targets: [(Provider, &str); 4] = [
        (Provider::OpenAi, "OPENAI_API_KEY"),
        (Provider::OpenRouter, "OPENROUTER_API_KEY"),
        (Provider::Groq, "GROQ_API_KEY"),
        (Provider::Nvidia, "NVIDIA_API_KEY"),
    ];

    for (provider, env_name) in targets {
        let Some(key) = read_env_or_hkcu(env_name) else {
            println!(
                "[C-10] {}: env {} not found (skipped)",
                provider.code(),
                env_name
            );
            continue;
        };
        let base = provider.base_url().expect("preset base_url");
        match list_models(provider, base, &key) {
            Ok(cat) => {
                let suggested = cat
                    .chat
                    .iter()
                    .find(|m| m.suggested)
                    .map(|m| m.id.as_str())
                    .unwrap_or("(none)");
                println!(
                    "[C-10] {} list OK: chat={} speech={} other={} suggested={}",
                    provider.code(),
                    cat.chat.len(),
                    cat.speech.len(),
                    cat.other_count,
                    suggested
                );

                // Pick probe candidate: for OpenRouter strictly pick a free model (`:free` or 0 price)!
                let probe_id = if provider == Provider::OpenRouter {
                    cat.chat
                        .iter()
                        .find(|m| {
                            m.id.ends_with(":free")
                                || m.price.is_some_and(|p| p.input == 0.0 && p.output == 0.0)
                        })
                        .map(|m| m.id.clone())
                } else {
                    cat.chat
                        .iter()
                        .find(|m| m.suggested)
                        .or_else(|| cat.chat.first())
                        .map(|m| m.id.clone())
                };

                if let Some(model_id) = probe_id {
                    match probe_model(
                        provider,
                        base,
                        &key,
                        &model_id,
                        ModelPurpose::Translate,
                        Lang::Ko,
                    ) {
                        Ok(probe) => {
                            println!(
                                "[C-10] {} probe Translate OK: model={} extra={:?} latency_ms={}",
                                provider.code(),
                                model_id,
                                probe.extra,
                                probe.latency_ms
                            );
                        }
                        Err(err) => {
                            println!(
                                "[C-10] {} probe Translate ERR: model={} err={}",
                                provider.code(),
                                model_id,
                                err
                            );
                        }
                    }
                } else {
                    println!(
                        "[C-10] {} probe skipped (no eligible free/default model)",
                        provider.code()
                    );
                }
            }
            Err(err) => {
                println!("[C-10] {} list ERR: {}", provider.code(), err);
            }
        }
    }
}

#[test]
fn pt1_public_price_key_examples_and_negative_cases() {
    // OpenAI
    assert_eq!(
        public_price_key(Provider::OpenAi, "gpt-4o-mini").as_deref(),
        Some("openai/gpt-4o-mini")
    );

    // Gemini (with and without models/ prefix)
    assert_eq!(
        public_price_key(Provider::Gemini, "gemini-3.5-flash").as_deref(),
        Some("google/gemini-3.5-flash")
    );
    assert_eq!(
        public_price_key(Provider::Gemini, "models/gemini-3.5-flash").as_deref(),
        Some("google/gemini-3.5-flash")
    );

    // Anthropic (strip trailing -YYYYMMDD and convert digit-digit to digit.digit)
    assert_eq!(
        public_price_key(Provider::Anthropic, "claude-opus-5-5").as_deref(),
        Some("anthropic/claude-opus-5.5")
    );
    assert_eq!(
        public_price_key(Provider::Anthropic, "claude-haiku-5-5-20261001").as_deref(),
        Some("anthropic/claude-haiku-5.5")
    );
    assert_eq!(
        public_price_key(Provider::Anthropic, "claude-sonnet-5").as_deref(),
        Some("anthropic/claude-sonnet-5")
    );

    // Negative cases: unsupported providers, :batch, empty, missing in table
    assert_eq!(
        public_price_key(Provider::Groq, "llama-3.1-8b-instant"),
        None
    );
    assert_eq!(
        public_price_key(Provider::OpenRouter, "openai/gpt-4o-mini"),
        None
    );
    assert_eq!(
        public_price_key(Provider::Nvidia, "nvidia/llama-3.1-nemotron-70b-instruct"),
        None
    );
    assert_eq!(public_price_key(Provider::Custom, "gpt-4o-mini"), None);
    assert_eq!(
        public_price_key(Provider::OpenAi, "gpt-4o-mini:batch"),
        None
    );
    assert_eq!(public_price_key(Provider::OpenAi, "   "), None);
    assert_eq!(public_price_key(Provider::Gemini, "models/"), None);

    let table = parse_public_prices_json(
        r#"{"data":[{"id":"openai/gpt-4o-mini","pricing":{"prompt":"0.00000015","completion":"0.0000006"}}]}"#,
    )
    .expect("parse table");
    assert!(lookup_public_price(&table, Provider::OpenAi, "gpt-4o-mini").is_some());
    assert_eq!(
        lookup_public_price(&table, Provider::OpenAi, "gpt-4o-mini:batch"),
        None
    );
    assert_eq!(
        lookup_public_price(&table, Provider::OpenAi, "gpt-not-in-list"),
        None
    );
}

#[test]
fn pt2_public_price_catalog_json_parsing_and_no_auth_header() {
    let fixture = r#"{
      "data": [
        {
          "id": "openai/gpt-4o-mini",
          "pricing": {
            "prompt": "0.00000015",
            "completion": "0.0000006",
            "input_cache_read": "0.000000075"
          }
        },
        {
          "id": "google/gemini-3.5-flash",
          "pricing": {
            "prompt": "0.0000003",
            "completion": "0.0000025"
          }
        },
        {
          "id": "openai/gpt-4o-mini:batch",
          "pricing": {
            "prompt": "0.000000075",
            "completion": "0.0000003"
          }
        },
        {
          "id": "openai/negative-model",
          "pricing": {
            "prompt": "-0.000001",
            "completion": "0.000002"
          }
        },
        {
          "id": "openai/text-price-model",
          "pricing": {
            "prompt": "free",
            "completion": "0.000002"
          }
        },
        {
          "id": "openai/missing-completion",
          "pricing": {
            "prompt": "0.000001"
          }
        }
      ]
    }"#;

    let table = parse_public_prices_json(fixture).expect("parse fixture");
    assert_eq!(table.prices().len(), 2);

    let mini = table.get("openai/gpt-4o-mini").expect("gpt-4o-mini");
    assert!((mini.input - 0.15).abs() < 1e-9);
    assert!((mini.cached_input - 0.075).abs() < 1e-9);
    assert!((mini.output - 0.60).abs() < 1e-9);

    // Without input_cache_read, cached_input defaults to input.
    let gem = table
        .get("google/gemini-3.5-flash")
        .expect("gemini-3.5-flash");
    assert!((gem.input - 0.3).abs() < 1e-9);
    assert!((gem.cached_input - 0.3).abs() < 1e-9);
    assert!((gem.output - 2.5).abs() < 1e-9);

    // Excluded entries: ':' variant, negative, non-numeric, incomplete.
    assert_eq!(table.get("openai/gpt-4o-mini:batch"), None);
    assert_eq!(table.get("openai/negative-model"), None);
    assert_eq!(table.get("openai/text-price-model"), None);
    assert_eq!(table.get("openai/missing-completion"), None);

    // Over loopback HTTP: verifies NO Authorization or x-api-key header is sent.
    let srv_ok = MockServer::spawn(move |req, stream, _| {
        assert_eq!(req.method, "GET");
        assert!(!req.headers.contains_key("authorization"));
        assert!(!req.headers.contains_key("x-api-key"));
        write_json(stream, 200, fixture);
    });
    let fetched = fetch_public_prices_from(&format!("{}/models", srv_ok.base_url()))
        .expect("fetch from loopback");
    assert_eq!(fetched.prices().len(), 2);

    // HTTP error returns CatalogError without exposing body.
    let srv_err = MockServer::spawn(|_req, stream, _| {
        write_json(stream, 503, r#"{"error":"upstream overloaded"}"#);
    });
    let err = fetch_public_prices_from(&format!("{}/models", srv_err.base_url())).unwrap_err();
    assert!(matches!(err, CatalogError::Other(_)));
    assert!(!err.to_string().contains("upstream overloaded"));
}

#[test]
#[ignore = "live public OpenRouter price catalog check (run by orchestrator only)"]
fn pt_live_fetch_public_prices_contains_gpt_4o_mini() {
    let table = fetch_public_prices().expect("fetch public OpenRouter price catalog");
    assert!(
        table.get("openai/gpt-4o-mini").is_some(),
        "expected openai/gpt-4o-mini in public OpenRouter price catalog"
    );
}
