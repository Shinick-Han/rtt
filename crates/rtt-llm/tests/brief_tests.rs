//! Offline tests for meeting brief prompting, strict JSON parsing, and retry behavior
//! (`review-plan` RT-1, R-L1, R-L2, 3.1 R-3, 4.5).

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use rtt_core::{
    ActionItem, BriefOutput, BriefRequest, Config, Keynote, Lang, LlmError, NoteLine, NoteTaker,
    Provider, Speaker, Timestamp,
};
use rtt_llm::{brief_system_prompt, parse_brief, ApiKey, KeySource, OpenAiClient};
use serde_json::{json, Value};

#[derive(Debug, Clone)]
struct RecordedRequest {
    body: Vec<u8>,
}

impl RecordedRequest {
    fn body_json(&self) -> Value {
        serde_json::from_slice(&self.body).expect("valid JSON request body")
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

    let header_text = String::from_utf8_lossy(&buf[..header_end]);
    let mut content_length = 0usize;
    for line in header_text.split("\r\n").skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().unwrap_or(0);
            }
        }
    }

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

fn write_json_response(stream: &mut TcpStream, status_line: &str, body: &str) {
    let body_bytes = body.as_bytes();
    let head = format!(
        "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body_bytes.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body_bytes);
    let _ = stream.flush();
}

fn sample_brief_request() -> BriefRequest {
    BriefRequest {
        title: "RTT 2026-11-27 14:00".to_string(),
        target: Lang::Ko,
        summary_markdown: "## Overview\nAgreed to ship v0.7 next Monday.".to_string(),
        keynotes: vec![Keynote {
            at: Timestamp::from_millis(1_000),
            text: "Release date moved to Monday".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }],
        lines: vec![
            NoteLine {
                at: Timestamp::from_millis(1_000),
                speaker: Some(Speaker::Them),
                text: "Let us ship v0.7 on Monday. / 월요일에 v0.7을 출시하자.".to_string(),
                speaker_label: None,
            },
            NoteLine {
                at: Timestamp::from_millis(2_000),
                speaker: Some(Speaker::Me),
                text: "I will draft the release notes. / 내가 릴리스 노트를 쓸게.".to_string(),
                speaker_label: None,
            },
        ],
    }
}

#[test]
fn rt1_parse_brief_valid_trims_and_extracts_json_object() {
    let fenced = "\
Here is the brief:
```json
{
  \"decisions\": [\"  Ship v0.7 on Monday  \", \"   \", \"\"],
  \"actions\": [
    {\"task\": \"  Draft release notes  \", \"owner\": \"  Alex  \", \"due\": \"  2026-12-01  \"},
    {\"task\": \"Run smoke tests\", \"owner\": null, \"due\": \"   \"},
    {\"task\": \"   \", \"owner\": \"Dropped\", \"due\": \"Tomorrow\"}
  ],
  \"questions\": [\"  Who owns the blog post?  \", \"\"]
}
```
Done.";

    let parsed = parse_brief(fenced).expect("valid fenced brief JSON");
    assert_eq!(
        parsed,
        BriefOutput {
            decisions: vec!["Ship v0.7 on Monday".to_string()],
            actions: vec![
                ActionItem {
                    task: "Draft release notes".to_string(),
                    owner: Some("Alex".to_string()),
                    due: Some("2026-12-01".to_string()),
                },
                ActionItem {
                    task: "Run smoke tests".to_string(),
                    owner: None,
                    due: None,
                },
            ],
            questions: vec!["Who owns the blog post?".to_string()],
        }
    );
    assert!(!parsed.is_empty());
}

#[test]
fn rt1_parse_brief_handles_missing_owner_and_empty_brief() {
    let no_owner = r#"{"decisions":[],"actions":[{"task":"Check staging logs","owner":null,"due":null}],"questions":[]}"#;
    let parsed_no_owner = parse_brief(no_owner).expect("valid no-owner action");
    assert_eq!(parsed_no_owner.actions.len(), 1);
    assert_eq!(parsed_no_owner.actions[0].task, "Check staging logs");
    assert_eq!(parsed_no_owner.actions[0].owner, None);
    assert_eq!(parsed_no_owner.actions[0].due, None);
    assert!(!parsed_no_owner.is_empty());

    // R-4: No decisions and no actions (even with open questions) is an empty brief.
    let questions_only =
        r#"{"decisions":[],"actions":[],"questions":["Should we enable telemetry?"]}"#;
    let parsed_q = parse_brief(questions_only).expect("valid questions-only brief");
    assert!(parsed_q.is_empty());
    assert_eq!(parsed_q.questions, vec!["Should we enable telemetry?"]);

    let all_empty =
        r#"{"decisions":["  "],"actions":[{"task":"  ","owner":null,"due":null}],"questions":[]}"#;
    let parsed_empty = parse_brief(all_empty).expect("valid empty brief after dropping blanks");
    assert!(parsed_empty.is_empty());
    assert!(parsed_empty.decisions.is_empty());
    assert!(parsed_empty.actions.is_empty());
}

#[test]
fn rt1_parse_brief_strictly_rejects_wrong_types_and_broken_json() {
    let invalid_cases = [
        "",
        "no braces here",
        "{truncated",
        "[]",
        r#"{"decisions":[],"actions":[]}"#,
        r#"{"decisions":"not an array","actions":[],"questions":[]}"#,
        r#"{"decisions":[123],"actions":[],"questions":[]}"#,
        r#"{"decisions":[],"actions":["string not object"],"questions":[]}"#,
        r#"{"decisions":[],"actions":[{"owner":null,"due":null}],"questions":[]}"#,
        r#"{"decisions":[],"actions":[{"task":42,"owner":null,"due":null}],"questions":[]}"#,
        r#"{"decisions":[],"actions":[{"task":"x","owner":123,"due":null}],"questions":[]}"#,
        r#"{"decisions":[],"actions":[{"task":"x","owner":null,"due":false}],"questions":[]}"#,
        r#"{"decisions":[],"actions":[],"questions":null}"#,
        r#"{"decisions":[],"actions":[],"questions":[true]}"#,
    ];

    for bad in invalid_cases {
        let err = parse_brief(bad).expect_err(&format!("must reject invalid brief JSON: {bad}"));
        assert!(
            matches!(err, LlmError::BadResponse(_)),
            "expected BadResponse for {bad:?}, got {err:?}"
        );
    }
}

#[test]
fn rt1_brief_client_retries_once_on_broken_json_and_succeeds() {
    let attempt = Arc::new(AtomicUsize::new(0));
    let attempt_bg = Arc::clone(&attempt);

    let server = MockServer::spawn(2, move |_req, stream| {
        let n = attempt_bg.fetch_add(1, Ordering::SeqCst);
        let content = if n == 0 {
            // First attempt returns broken JSON.
            "{\"decisions\": [\"incomplete"
        } else {
            // Second attempt returns valid JSON.
            r#"{"decisions":["Ship v0.7 on Monday"],"actions":[{"task":"Draft release notes","owner":null,"due":null}],"questions":[]}"#
        };
        let resp = json!({
            "choices": [{ "message": { "content": content } }],
            "usage": { "prompt_tokens": 110, "completion_tokens": 30 }
        });
        write_json_response(stream, "200 OK", &resp.to_string());
        false
    });

    let mut notes_extra = BTreeMap::new();
    notes_extra.insert("reasoning_effort".to_string(), json!("low"));
    let cfg = Config {
        provider: Provider::Custom,
        api_base: server.base_url().to_string(),
        notes_model: "notes-brief-model".to_string(),
        notes_extra,
        ..Config::default()
    };
    let key = ApiKey::new("sk-rt1-secret-never-leak").expect("key");
    let client = OpenAiClient::new(&cfg, KeySource::Static(key));

    let out = client
        .brief(&sample_brief_request())
        .expect("retry should succeed");
    assert_eq!(out.decisions, vec!["Ship v0.7 on Monday"]);
    assert_eq!(
        out.actions,
        vec![ActionItem {
            task: "Draft release notes".to_string(),
            owner: None,
            due: None,
        }]
    );
    assert!(out.questions.is_empty());

    let reqs = server.requests();
    assert_eq!(reqs.len(), 2, "must call server twice (initial + 1 retry)");

    let body0 = reqs[0].body_json();
    assert_eq!(body0["model"], "notes-brief-model");
    assert_eq!(body0["reasoning_effort"], "low");
    assert!(body0.get("stream").is_none());
    let sys = body0["messages"][0]["content"].as_str().unwrap();
    assert!(sys.contains("Korean"));
    let usr = body0["messages"][1]["content"].as_str().unwrap();
    assert!(usr.contains("Title: RTT 2026-11-27 14:00"));
    assert!(usr.contains("Agreed to ship v0.7 next Monday."));
    assert!(usr.contains("Release date moved to Monday"));
    assert!(usr.contains("Them: Let us ship v0.7 on Monday."));
    assert!(usr.contains("Me: I will draft the release notes."));

    let body1 = reqs[1].body_json();
    assert_eq!(body1["messages"].as_array().unwrap().len(), 3);
}

#[test]
fn rt1_brief_client_fails_after_second_broken_json_and_missing_key_skips_network() {
    let server = MockServer::spawn(2, |_req, stream| {
        let resp = json!({
            "choices": [{ "message": { "content": "not valid json at all" } }],
            "usage": { "prompt_tokens": 80, "completion_tokens": 10 }
        });
        write_json_response(stream, "200 OK", &resp.to_string());
        false
    });

    let cfg = Config {
        provider: Provider::Custom,
        api_base: server.base_url().to_string(),
        ..Config::default()
    };
    let key = ApiKey::new("sk-rt1-fail-after-retry").expect("key");
    let client = OpenAiClient::new(&cfg, KeySource::Static(key));

    let err = client
        .brief(&sample_brief_request())
        .expect_err("must fail after retry");
    assert!(matches!(err, LlmError::BadResponse(_)), "got {err:?}");
    assert_eq!(server.requests().len(), 2);

    // Missing key returns MissingKey immediately without touching the network.
    let no_key_client = OpenAiClient::new(&Config::default(), KeySource::Missing);
    assert_eq!(
        no_key_client.brief(&sample_brief_request()),
        Err(LlmError::MissingKey)
    );
}

#[test]
fn rt1_brief_prompt_builder_injects_target_language_and_rules() {
    let ko = brief_system_prompt(Lang::Ko);
    assert!(ko.contains("Korean"));
    assert!(!ko.contains("{target}"));
    assert!(ko.contains("decisions"));
    assert!(ko.contains("actions"));
    assert!(ko.contains("questions"));
    assert!(ko.contains("null"));
    assert!(ko.contains("Never"));

    let en = brief_system_prompt(Lang::En);
    assert!(en.contains("English"));
    assert!(!en.contains("{target}"));
}

#[test]
fn rt1_brief_uses_summary_timeout_and_strips_stream_extra() {
    let server = MockServer::spawn(1, |_req, stream| {
        thread::sleep(Duration::from_millis(350));
        let resp = json!({
            "choices": [{ "message": { "content": r#"{"decisions":[],"actions":[],"questions":[]}"# } }],
        });
        write_json_response(stream, "200 OK", &resp.to_string());
        false
    });

    let mut notes_extra = BTreeMap::new();
    notes_extra.insert("stream".to_string(), json!(true));
    notes_extra.insert("stream_options".to_string(), json!({"include_usage": true}));
    let cfg = Config {
        provider: Provider::Custom,
        api_base: server.base_url().to_string(),
        notes_extra,
        ..Config::default()
    };
    let timeouts = rtt_llm::ClientTimeouts {
        summary: Duration::from_millis(120),
        ..rtt_llm::ClientTimeouts::default()
    };
    let key = ApiKey::new("sk-rt1-timeout-test").expect("key");
    let client = OpenAiClient::with_timeouts(&cfg, KeySource::Static(key), timeouts);

    let err = client
        .brief(&sample_brief_request())
        .expect_err("brief must enforce summary timeout");
    assert!(
        matches!(err, LlmError::Timeout | LlmError::Network(_)),
        "expected timeout/network error, got {err:?}"
    );
    let reqs = server.requests();
    assert_eq!(reqs.len(), 1);
    let body = reqs[0].body_json();
    assert!(body.get("stream").is_none());
    assert!(body.get("stream_options").is_none());
}

// ---------------------------------------------------------------------------
// Live LLM brief check (ignored by default; run only by orchestrator, sec 9)
// ---------------------------------------------------------------------------

#[test]
#[ignore = "live LLM brief test; run by orchestrator with RTT_LIVE_PROVIDER, RTT_LIVE_MODEL, RTT_LIVE_KEY_VAR"]
fn ni_r_live_brief_from_synthetic_meeting() {
    let provider_code =
        std::env::var("RTT_LIVE_PROVIDER").expect("RTT_LIVE_PROVIDER must be set (e.g. openai)");
    let model = std::env::var("RTT_LIVE_MODEL").expect("RTT_LIVE_MODEL must be set");
    let key_var_name =
        std::env::var("RTT_LIVE_KEY_VAR").expect("RTT_LIVE_KEY_VAR must name the key env var");
    let raw_key = std::env::var(&key_var_name)
        .unwrap_or_else(|_| panic!("env var '{key_var_name}' is not set"));

    let provider = Provider::from_code(&provider_code)
        .unwrap_or_else(|| panic!("unknown RTT_LIVE_PROVIDER '{provider_code}'"));
    let api_key = ApiKey::new(raw_key).expect("non-empty API key");

    let mut cfg = Config {
        provider,
        translate_model: model.clone(),
        notes_model: model,
        ..Config::default()
    };
    if provider == Provider::Custom {
        cfg.api_base =
            std::env::var("RTT_LIVE_API_BASE").expect("RTT_LIVE_API_BASE required for custom");
    }

    let client = OpenAiClient::new(&cfg, KeySource::Static(api_key));
    let req = BriefRequest {
        title: "RTT 2026-11-28 10:00".to_string(),
        target: Lang::Ko,
        summary_markdown: "\
## Overview
The team finalized the v0.7.0 release checklist for next Wednesday.

## Key points
- Release target is confirmed for Wednesday, December 2.
- Mina will publish the changelog by Tuesday afternoon.
- Someone still needs to clean up the old staging buckets, though no owner or deadline was assigned.
- Pricing for the enterprise add-on remains undecided."
            .to_string(),
        keynotes: vec![
            Keynote {
                at: Timestamp::from_millis(1_000),
                text: "v0.7.0 release confirmed for Dec 2".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
            },
            Keynote {
                at: Timestamp::from_millis(2_000),
                text: "Mina owns changelog by Tuesday".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
            },
        ],
        lines: vec![
            NoteLine {
                at: Timestamp::from_millis(1_000),
                speaker: Some(Speaker::Them),
                text: "Let us lock v0.7.0 for Wednesday, December 2.".to_string(),
                speaker_label: None,
            },
            NoteLine {
                at: Timestamp::from_millis(2_000),
                speaker: Some(Speaker::Them),
                text: "Mina, can you publish the changelog by Tuesday afternoon?".to_string(),
                speaker_label: None,
            },
            NoteLine {
                at: Timestamp::from_millis(3_000),
                speaker: Some(Speaker::Me),
                text: "We should also clean up the old staging buckets soon, and we still need to decide enterprise add-on pricing.".to_string(),
                speaker_label: None,
            },
        ],
    };

    let brief = client.brief(&req).expect("live brief call succeeded");
    println!("=== Live Brief ===\n{brief:#?}");
    assert!(!brief.is_empty(), "expected non-empty brief");
    assert!(
        brief
            .actions
            .iter()
            .any(|a| a.owner.is_none() && a.due.is_none()),
        "expected at least one action with null owner and due (must not invent)"
    );
}
