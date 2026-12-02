//! Offline tests for live notes & summary prompting, parsing, and request shaping
//! (NT-2, NT-4) plus the ignored live-LLM smoke test (NI-1).

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use rtt_core::{
    CancelToken, Config, KeynoteRequest, Lang, LlmError, NoteLine, NoteTaker, Provider, Speaker,
    SummaryRequest, Timestamp,
};
use rtt_llm::{
    keynotes_system_prompt, parse_keynotes, parse_summary, summary_system_prompt, ApiKey,
    ClientTimeouts, KeySource, OpenAiClient, DEFAULT_KEYNOTES_TIMEOUT, DEFAULT_SUMMARY_TIMEOUT,
};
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

fn write_sse_response(stream: &mut TcpStream, chunks: &[&str]) {
    let mut body = String::new();
    for chunk in chunks {
        body.push_str(chunk);
    }
    let body_bytes = body.as_bytes();
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body_bytes.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body_bytes);
    let _ = stream.flush();
}

// ---------------------------------------------------------------------------
// NT-2: Keynote & Summary response parsing (N-L5)
// ---------------------------------------------------------------------------

#[test]
fn nt2_parse_keynotes_handles_none_markers_cap_and_length_limit() {
    assert!(parse_keynotes("").is_empty());
    assert!(parse_keynotes("   \n\t ").is_empty());
    assert!(parse_keynotes("NONE").is_empty());
    assert!(parse_keynotes("  none \n").is_empty());
    assert!(parse_keynotes("- NONE\n*   \n• ").is_empty());

    // Accepts '-', '*', '•' markers and ignores prose/headings/numbered lines.
    let mixed = "\
Here are the new points:
## Ignored heading
1. Numbered line ignored
- Latency dropped from 410ms to 185ms
* Budget cap is $4,500 per month
• April 14 target for 150 merchants
Plain trailing line ignored";
    assert_eq!(
        parse_keynotes(mixed),
        vec![
            "Latency dropped from 410ms to 185ms",
            "Budget cap is $4,500 per month",
            "April 14 target for 150 merchants",
        ]
    );

    // 6+ items: keeps first 5 and discards 6th+.
    let seven = "\
- Point 1
- Point 2
* Point 3
• Point 4
- Point 5
- Point 6 should be dropped
- Point 7 should be dropped";
    let parsed = parse_keynotes(seven);
    assert_eq!(parsed.len(), 5);
    assert_eq!(parsed[0], "Point 1");
    assert_eq!(parsed[4], "Point 5");

    // Item longer than 200 characters is truncated to 200 characters.
    let long_item = "a".repeat(260);
    let long_parsed = parse_keynotes(&format!("- {long_item}"));
    assert_eq!(long_parsed.len(), 1);
    assert_eq!(long_parsed[0].chars().count(), 200);
}

#[test]
fn nt2_parse_summary_handles_empty_trim_and_heading_downgrade() {
    assert!(matches!(parse_summary(""), Err(LlmError::BadResponse(_))));
    assert!(matches!(
        parse_summary("  \n\t\n "),
        Err(LlmError::BadResponse(_))
    ));

    let raw = "\n\n# Overview\nShort recap.\n\n## Key points\n- First item\n# Action items\n- Follow up\n\n```sh\n# keep comment inside fence\necho ok\n```\n  ";
    let cleaned = parse_summary(raw).expect("valid summary");
    assert!(cleaned.starts_with("## Overview\nShort recap."));
    assert!(cleaned.contains("\n## Key points\n"));
    assert!(cleaned.contains("\n## Action items\n"));
    assert!(cleaned.contains("# keep comment inside fence"));
    assert!(!cleaned.lines().any(|l| l.starts_with("# Overview")));
    assert!(!cleaned.lines().any(|l| l.starts_with("# Action items")));
}

#[test]
fn nt2_prompt_builders_inject_target_language_and_required_rules() {
    let kn = keynotes_system_prompt(Lang::Ko);
    assert!(kn.contains("Korean"));
    assert!(kn.contains("NONE"));
    assert!(kn.contains("Me:"));
    assert!(kn.contains("- "));
    assert!(!kn.contains("{target}"));

    let sum = summary_system_prompt(Lang::Ja);
    assert!(sum.contains("Japanese"));
    assert!(sum.contains("##"));
    assert!(sum.contains("400 words"));
    assert!(sum.contains("truncated"));
    assert!(!sum.contains("{target}"));

    assert_eq!(DEFAULT_KEYNOTES_TIMEOUT, Duration::from_secs(45));
    assert_eq!(DEFAULT_SUMMARY_TIMEOUT, Duration::from_secs(180));
}

// ---------------------------------------------------------------------------
// NT-4: Request body (notes model/extra, Them:/Me:, truncated, usage.model)
// ---------------------------------------------------------------------------

#[test]
fn nt4_keynotes_and_summary_request_bodies_model_extra_speakers_and_truncated() {
    let server = MockServer::spawn(2, |req, stream| {
        let body = req.body_json();
        if body.get("stream").and_then(Value::as_bool) == Some(true) {
            write_sse_response(
                stream,
                &[
                    "data: {\"choices\":[{\"delta\":{\"content\":\"# Overview\\n\"}}]}\n\n",
                    "data: {\"choices\":[{\"delta\":{\"content\":\"Team agreed on April 14.\"}}]}\n\n",
                    "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":120,\"completion_tokens\":35,\"prompt_tokens_details\":{\"cached_tokens\":20}}}\n\n",
                    "data: [DONE]\n\n",
                ],
            );
        } else {
            let resp = json!({
                "choices": [{
                    "message": {
                        "content": "- Latency dropped to 185ms\n• Launch set for April 14"
                    }
                }],
                "usage": {
                    "prompt_tokens": 90,
                    "completion_tokens": 25,
                    "prompt_tokens_details": { "cached_tokens": 10 }
                }
            });
            write_json_response(stream, "200 OK", &resp.to_string());
        }
        false
    });

    let mut translate_extra = BTreeMap::new();
    translate_extra.insert("reasoning_effort".to_string(), json!("none"));
    let mut notes_extra = BTreeMap::new();
    notes_extra.insert("reasoning_effort".to_string(), json!("low"));

    let cfg = Config {
        provider: Provider::Custom,
        api_base: server.base_url().to_string(),
        translate_model: "translate-model-a".to_string(),
        translate_extra,
        notes_model: "notes-model-b".to_string(),
        notes_extra,
        ..Config::default()
    };
    let key = ApiKey::new("sk-nt4-secret-never-leak").expect("key");
    let client =
        OpenAiClient::with_timeouts(&cfg, KeySource::Static(key), ClientTimeouts::default());

    let lines = vec![
        NoteLine {
            at: Timestamp::from_millis(1_000),
            speaker: Some(Speaker::Them),
            text: "Median latency is 185ms.".to_string(),
            speaker_label: None,
        },
        NoteLine {
            at: Timestamp::from_millis(2_000),
            speaker: Some(Speaker::Me),
            text: "Great, let us target April 14.".to_string(),
            speaker_label: None,
        },
        NoteLine {
            at: Timestamp::from_millis(3_000),
            speaker: None,
            text: "Plain line without speaker.".to_string(),
            speaker_label: None,
        },
    ];

    let kn_out = client
        .keynotes(
            &KeynoteRequest {
                existing: vec!["Earlier benchmark point".to_string()],
                lines: lines.clone(),
                target: Lang::Ko,
            },
            &CancelToken::new(),
        )
        .expect("keynotes succeed");
    assert_eq!(
        kn_out.items,
        vec!["Latency dropped to 185ms", "Launch set for April 14"]
    );
    assert_eq!(kn_out.usage.model, "notes-model-b");
    assert_eq!(kn_out.usage.input_tokens, 90);
    assert_eq!(kn_out.usage.cached_input_tokens, 10);
    assert_eq!(kn_out.usage.output_tokens, 25);

    let mut deltas = Vec::new();
    let sum_out = client
        .summarize(
            &SummaryRequest {
                title: "RTT 2026-11-27 12:00".to_string(),
                keynotes: kn_out.items.clone(),
                lines,
                truncated: true,
                target: Lang::Ko,
            },
            &mut |acc| deltas.push(acc.to_string()),
            &CancelToken::new(),
        )
        .expect("summary succeeds");
    assert_eq!(deltas.len(), 2);
    assert_eq!(deltas[1], "# Overview\nTeam agreed on April 14.");
    assert_eq!(sum_out.markdown, "## Overview\nTeam agreed on April 14.");
    assert_eq!(sum_out.usage.model, "notes-model-b");
    assert_eq!(sum_out.usage.input_tokens, 120);
    assert_eq!(sum_out.usage.cached_input_tokens, 20);
    assert_eq!(sum_out.usage.output_tokens, 35);

    let reqs = server.requests();
    assert_eq!(reqs.len(), 2);

    let kn_body = reqs[0].body_json();
    assert_eq!(kn_body["model"], "notes-model-b");
    assert_eq!(kn_body["reasoning_effort"], "low");
    assert!(kn_body.get("stream").is_none());
    let kn_user = kn_body["messages"][1]["content"].as_str().unwrap();
    assert!(kn_user.contains("Earlier benchmark point"));
    assert!(kn_user.contains("- Them: Median latency is 185ms."));
    assert!(kn_user.contains("- Me: Great, let us target April 14."));
    assert!(kn_user.contains("- Plain line without speaker."));

    let sum_body = reqs[1].body_json();
    assert_eq!(sum_body["model"], "notes-model-b");
    assert_eq!(sum_body["reasoning_effort"], "low");
    assert_eq!(sum_body["stream"], true);
    assert_eq!(sum_body["stream_options"]["include_usage"], true);
    let sum_user = sum_body["messages"][1]["content"].as_str().unwrap();
    assert!(sum_user.contains("Title: RTT 2026-11-27 12:00"));
    assert!(sum_user.contains("truncated"));
    assert!(sum_user.contains("- Latency dropped to 185ms"));
    assert!(sum_user.contains("- Them: Median latency is 185ms."));
    assert!(sum_user.contains("- Me: Great, let us target April 14."));
}

#[test]
fn nt4_empty_notes_model_falls_back_to_translate_model_and_extra() {
    let server = MockServer::spawn(1, |_req, stream| {
        let resp = json!({
            "choices": [{ "message": { "content": "NONE" } }],
            "usage": { "prompt_tokens": 50, "completion_tokens": 2 }
        });
        write_json_response(stream, "200 OK", &resp.to_string());
        false
    });

    let mut translate_extra = BTreeMap::new();
    translate_extra.insert("reasoning_effort".to_string(), json!("minimal"));
    let mut notes_extra = BTreeMap::new();
    notes_extra.insert("reasoning_effort".to_string(), json!("high"));

    let cfg = Config {
        provider: Provider::Custom,
        api_base: server.base_url().to_string(),
        translate_model: "shared-translate-model".to_string(),
        translate_extra,
        notes_model: String::new(),
        notes_extra,
        ..Config::default()
    };
    let key = ApiKey::new("sk-nt4-fallback-key").expect("key");
    let client = OpenAiClient::new(&cfg, KeySource::Static(key));

    let out = client
        .keynotes(
            &KeynoteRequest {
                existing: Vec::new(),
                lines: vec![NoteLine {
                    at: Timestamp::from_millis(1_000),
                    speaker: None,
                    text: "Hello there.".to_string(),
                    speaker_label: None,
                }],
                target: Lang::En,
            },
            &CancelToken::new(),
        )
        .expect("keynotes succeed");
    assert!(out.items.is_empty());
    assert_eq!(out.usage.model, "shared-translate-model");

    let reqs = server.requests();
    let body = reqs[0].body_json();
    assert_eq!(body["model"], "shared-translate-model");
    assert_eq!(body["reasoning_effort"], "minimal");
}

#[test]
fn nt4_empty_summary_stream_returns_bad_response() {
    let server = MockServer::spawn(1, |_req, stream| {
        write_sse_response(
            stream,
            &[
                "data: {\"choices\":[{\"delta\":{\"content\":\"   \"}}]}\n\n",
                "data: [DONE]\n\n",
            ],
        );
        false
    });

    let cfg = Config {
        provider: Provider::Custom,
        api_base: server.base_url().to_string(),
        ..Config::default()
    };
    let key = ApiKey::new("sk-nt4-empty-summary").expect("key");
    let client = OpenAiClient::new(&cfg, KeySource::Static(key));

    let err = client
        .summarize(
            &SummaryRequest {
                title: "RTT 2026-11-27 12:00".to_string(),
                keynotes: Vec::new(),
                lines: vec![NoteLine {
                    at: Timestamp::from_millis(1_000),
                    speaker: None,
                    text: "Line one.".to_string(),
                    speaker_label: None,
                }],
                truncated: false,
                target: Lang::Ko,
            },
            &mut |_| {},
            &CancelToken::new(),
        )
        .expect_err("empty summary must fail");
    assert!(matches!(err, LlmError::BadResponse(_)));
}

// ---------------------------------------------------------------------------
// NI-1: Live LLM integration test (ignored by default; run only by orchestrator)
// ---------------------------------------------------------------------------

#[test]
#[ignore = "live LLM notes test; run by orchestrator with RTT_LIVE_PROVIDER, RTT_LIVE_MODEL, RTT_LIVE_KEY_VAR"]
fn ni_1_live_keynotes_and_summary_from_fixture() {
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

    let fixture = include_str!("fixtures/notes-meeting-en.txt");
    let all_lines: Vec<NoteLine> = fixture
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .enumerate()
        .map(|(i, text)| NoteLine {
            at: Timestamp::from_millis(1_795_700_000_000 + (i as i64) * 5_000),
            speaker: None,
            text: text.to_string(),
            speaker_label: None,
        })
        .collect();
    assert!(all_lines.len() >= 70, "expected ~80 fixture lines");

    let chunk_size = all_lines.len().div_ceil(3);
    let cancel = CancelToken::new();
    let mut existing: Vec<String> = Vec::new();
    let mut total_in = 0u64;
    let mut total_cached = 0u64;
    let mut total_out = 0u64;

    for (batch_idx, chunk) in all_lines.chunks(chunk_size).enumerate() {
        let out = client
            .keynotes(
                &KeynoteRequest {
                    existing: existing.clone(),
                    lines: chunk.to_vec(),
                    target: Lang::Ko,
                },
                &cancel,
            )
            .expect("live keynotes call succeeded");
        println!(
            "=== Batch {} keynotes (in={}, cached={}, out={}) ===",
            batch_idx + 1,
            out.usage.input_tokens,
            out.usage.cached_input_tokens,
            out.usage.output_tokens
        );
        for item in &out.items {
            println!("- {item}");
        }
        total_in += out.usage.input_tokens;
        total_cached += out.usage.cached_input_tokens;
        total_out += out.usage.output_tokens;
        existing.extend(out.items);
    }

    let summary = client
        .summarize(
            &SummaryRequest {
                title: "RTT 2026-11-27 12:00".to_string(),
                keynotes: existing.clone(),
                lines: all_lines,
                truncated: false,
                target: Lang::Ko,
            },
            &mut |_| {},
            &cancel,
        )
        .expect("live summary call succeeded");

    total_in += summary.usage.input_tokens;
    total_cached += summary.usage.cached_input_tokens;
    total_out += summary.usage.output_tokens;

    println!(
        "=== Summary (in={}, cached={}, out={}) ===\n{}",
        summary.usage.input_tokens,
        summary.usage.cached_input_tokens,
        summary.usage.output_tokens,
        summary.markdown
    );
    println!("=== Total tokens: in={total_in}, cached={total_cached}, out={total_out} ===");

    assert!(!existing.is_empty(), "expected at least one keynote");
    assert!(!summary.markdown.is_empty(), "expected non-empty summary");
}
