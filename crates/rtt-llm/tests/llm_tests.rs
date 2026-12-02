//! Integration tests for `rtt-llm` backed by a standard-library TCP mock HTTP server.
//!
//! Covers acceptance criteria A2.1~A2.4 (automated, offline on `127.0.0.1`), U5
//! (`ureq` 3.x SSE streaming + cancellation within 2s), and A2.5 (`#[ignore]` live
//! OpenAI smoke test gated by `RTT_LIVE_TEST=1`).

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use rtt_core::{
    CancelToken, Config, ContextPair, Lang, LlmError, PriceTable, Provider, ReplyRequest,
    ReplySuggester, SentenceId, TranslateRequest, Translator,
};
use rtt_llm::{
    parse_reply, reply_system_prompt, translate_system_prompt, ApiKey, ClientTimeouts, KeySource,
    OpenAiClient, REPLY_SYSTEM_PROMPT, TRANSLATE_SYSTEM_PROMPT,
};
use serde_json::Value;

// ---------------------------------------------------------------------------
// Minimal standard-library TCP HTTP mock server (T2.6)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct RecordedRequest {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

impl RecordedRequest {
    fn body_json(&self) -> Value {
        serde_json::from_slice(&self.body).expect("recorded request body should be valid JSON")
    }
}

struct MockServer {
    base_url: String,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    connections: Arc<AtomicUsize>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockServer {
    fn spawn<F>(max_connections: usize, handler: F) -> Self
    where
        F: Fn(&RecordedRequest, &mut TcpStream, usize) -> bool + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let connections = Arc::new(AtomicUsize::new(0));

        let reqs_bg = Arc::clone(&requests);
        let conns_bg = Arc::clone(&connections);
        let handler = Arc::new(handler);

        let handle = thread::spawn(move || {
            for _ in 0..max_connections {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let conn_idx = conns_bg.fetch_add(1, Ordering::SeqCst);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

                // Serve one or more requests on the same TCP connection (keep-alive).
                while let Some(req) = read_http_request(&mut stream) {
                    reqs_bg.lock().unwrap().push(req.clone());
                    let keep_open = handler(&req, &mut stream, conn_idx);
                    if !keep_open {
                        break;
                    }
                }
            }
        });

        Self {
            base_url: format!("http://{addr}/v1"),
            requests,
            connections,
            handle: Some(handle),
        }
    }

    fn base_url(&self) -> &str {
        &self.base_url
    }

    fn requests(&self) -> Vec<RecordedRequest> {
        self.requests.lock().unwrap().clone()
    }

    fn connection_count(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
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
        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
    }

    let header_text = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = header_text.split("\r\n");
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();

    let mut headers = BTreeMap::new();
    let mut content_length: usize = 0;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key == "content-length" {
                content_length = val.parse().unwrap_or(0);
            }
            headers.insert(key, val);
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

    Some(RecordedRequest {
        method,
        path,
        headers,
        body,
    })
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn write_json_response(
    stream: &mut TcpStream,
    status_line: &str,
    extra_headers: &[(&str, &str)],
    body: &str,
    keep_alive: bool,
) {
    let body_bytes = body.as_bytes();
    let conn = if keep_alive { "keep-alive" } else { "close" };
    let mut head = format!(
        "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: {conn}\r\n",
        body_bytes.len()
    );
    for (k, v) in extra_headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body_bytes);
    let _ = stream.flush();
}

fn write_http_chunk(stream: &mut TcpStream, data: &[u8]) {
    let header = format!("{:x}\r\n", data.len());
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(data);
    let _ = stream.write_all(b"\r\n");
    let _ = stream.flush();
}

fn test_client(base_url: &str, fake_key: &str, timeouts: ClientTimeouts) -> OpenAiClient {
    let cfg = Config {
        provider: Provider::Custom,
        api_base: base_url.to_string(),
        ..Config::default()
    };
    let key = ApiKey::new(fake_key).expect("non-empty test key");
    OpenAiClient::with_timeouts(&cfg, KeySource::Static(key), timeouts)
}

// ---------------------------------------------------------------------------
// Capturing logger for A2.4 log leak verification
// ---------------------------------------------------------------------------

struct CaptureLogger {
    entries: Mutex<Vec<String>>,
}

impl log::Log for CaptureLogger {
    fn enabled(&self, _metadata: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        guard.push(format!("{}", record.args()));
    }

    fn flush(&self) {}
}

fn init_capture_logger() -> &'static CaptureLogger {
    static INSTALLED: OnceLock<&'static CaptureLogger> = OnceLock::new();
    INSTALLED.get_or_init(|| {
        let logger: &'static CaptureLogger = Box::leak(Box::new(CaptureLogger {
            entries: Mutex::new(Vec::new()),
        }));
        let _ = log::set_logger(logger);
        log::set_max_level(log::LevelFilter::Trace);
        logger
    })
}

// ---------------------------------------------------------------------------
// A2.1: Translation, request shape, 429, 500, Timeout, Cancel, Bad JSON, Keep-Alive
// ---------------------------------------------------------------------------

#[test]
fn a2_1_translate_success_and_context_body_shape() {
    let server = MockServer::spawn(1, |_req, stream, _| {
        let resp = r#"{
            "id": "chatcmpl-1",
            "model": "gpt-5.4-mini-2026-03-17",
            "choices": [{"index": 0, "message": {"role": "assistant", "content": "  🔤 와, 진짜 빠르네. 🔤 \n"}}],
            "usage": {
                "prompt_tokens": 120,
                "completion_tokens": 18,
                "prompt_tokens_details": {"cached_tokens": 40}
            }
        }"#;
        write_json_response(stream, "200 OK", &[], resp, false);
        false
    });

    let client = test_client(
        server.base_url(),
        "sk-fake-a21-ok",
        ClientTimeouts::default(),
    );
    let req = TranslateRequest {
        id: SentenceId(7),
        text: "Well, that was fast.".to_string(),
        context: vec![
            ContextPair {
                source: "Ready?".to_string(),
                translation: "준비됐어?".to_string(),
            },
            ContextPair {
                source: "Let's go!".to_string(),
                translation: "가자!".to_string(),
            },
        ],
        source: Some(Lang::En),
        target: Lang::Ko,
        prompt_context: None,
    };

    let out = client
        .translate(&req, &CancelToken::new())
        .expect("translation should succeed");
    assert_eq!(out.text, "와, 진짜 빠르네.");
    assert_eq!(out.usage.model, "gpt-5.4-mini");
    assert_eq!(out.usage.input_tokens, 120);
    assert_eq!(out.usage.cached_input_tokens, 40);
    assert_eq!(out.usage.output_tokens, 18);

    let recorded = server.requests();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].method, "POST");
    assert_eq!(recorded[0].path, "/v1/chat/completions");
    assert_eq!(
        recorded[0].headers.get("authorization").map(String::as_str),
        Some("Bearer sk-fake-a21-ok")
    );

    // T2.2: body must contain ONLY model + messages + translate_extra (no temperature etc.)
    let body = recorded[0].body_json();
    let obj = body.as_object().expect("JSON object");
    let mut keys: Vec<&str> = obj.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, vec!["messages", "model", "reasoning_effort"]);
    assert_eq!(obj["model"], "gpt-5.4-mini");
    assert_eq!(obj["reasoning_effort"], "none");

    let msgs = obj["messages"].as_array().expect("messages array");
    assert_eq!(msgs.len(), 6);
    assert_eq!(msgs[0]["role"], "system");
    assert_eq!(
        msgs[0]["content"],
        translate_system_prompt(Some(Lang::En), Lang::Ko)
    );
    assert_eq!(msgs[1]["role"], "user");
    assert_eq!(msgs[1]["content"], "🔤 Ready? 🔤");
    assert_eq!(msgs[2]["role"], "assistant");
    assert_eq!(msgs[2]["content"], "준비됐어?");
    assert_eq!(msgs[3]["role"], "user");
    assert_eq!(msgs[3]["content"], "🔤 Let's go! 🔤");
    assert_eq!(msgs[4]["role"], "assistant");
    assert_eq!(msgs[4]["content"], "가자!");
    assert_eq!(msgs[5]["role"], "user");
    assert_eq!(msgs[5]["content"], "🔤 Well, that was fast. 🔤");
}

#[test]
fn a2_1_rate_limited_429_and_server_error_500() {
    let server = MockServer::spawn(2, |_req, stream, conn_idx| {
        if conn_idx == 0 {
            write_json_response(
                stream,
                "429 Too Many Requests",
                &[("Retry-After", "2.5")],
                r#"{"error":{"message":"rate limit reached"}}"#,
                false,
            );
        } else {
            let long_body = format!("server exploded: {}", "x".repeat(400));
            write_json_response(stream, "500 Internal Server Error", &[], &long_body, false);
        }
        false
    });

    let client = test_client(
        server.base_url(),
        "sk-fake-429-500",
        ClientTimeouts::default(),
    );
    let req = TranslateRequest {
        id: SentenceId(1),
        text: "Hello".to_string(),
        context: vec![],
        source: Some(Lang::En),
        target: Lang::Ko,
        prompt_context: None,
    };

    let err_429 = client
        .translate(&req, &CancelToken::new())
        .expect_err("429 should fail");
    assert_eq!(
        err_429,
        LlmError::RateLimited {
            retry_after_ms: Some(2_500)
        }
    );

    let err_500 = client
        .translate(&req, &CancelToken::new())
        .expect_err("500 should fail");
    match err_500 {
        LlmError::Api { status, message } => {
            assert_eq!(status, 500);
            assert!(message.starts_with("server exploded:"));
            assert_eq!(message.chars().count(), 300);
        }
        other => panic!("expected LlmError::Api(500), got {other:?}"),
    }
}

#[test]
fn a2_1_timeout_and_broken_json_and_missing_key() {
    let slow_server = MockServer::spawn(1, |_req, stream, _| {
        // Delay beyond client translate timeout (250ms)
        thread::sleep(Duration::from_millis(600));
        write_json_response(stream, "200 OK", &[], "{}", false);
        false
    });

    let bad_json_server = MockServer::spawn(1, |_req, stream, _| {
        write_json_response(stream, "200 OK", &[], "{not valid json", false);
        false
    });

    let fast_timeouts = ClientTimeouts {
        connect: Duration::from_secs(2),
        translate: Duration::from_millis(250),
        reply: Duration::from_secs(2),
        ..ClientTimeouts::default()
    };
    let req = TranslateRequest {
        id: SentenceId(2),
        text: "Wait for it".to_string(),
        context: vec![],
        source: Some(Lang::En),
        target: Lang::Ko,
        prompt_context: None,
    };

    let slow_client = test_client(slow_server.base_url(), "sk-fake-timeout", fast_timeouts);
    let started = Instant::now();
    let err_timeout = slow_client
        .translate(&req, &CancelToken::new())
        .expect_err("delayed server should time out");
    assert_eq!(err_timeout, LlmError::Timeout);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "timeout took too long: {:?}",
        started.elapsed()
    );

    let bad_client = test_client(
        bad_json_server.base_url(),
        "sk-fake-bad-json",
        ClientTimeouts::default(),
    );
    let err_bad = bad_client
        .translate(&req, &CancelToken::new())
        .expect_err("broken JSON should fail");
    assert!(
        matches!(err_bad, LlmError::BadResponse(_)),
        "expected BadResponse, got {err_bad:?}"
    );

    // MissingKey returns immediately without network traffic (both services)
    let no_key_client = OpenAiClient::new(&Config::default(), KeySource::Missing);
    assert!(!no_key_client.has_key());
    let (tx, rp) = no_key_client.into_services();
    assert_eq!(
        tx.translate(&req, &CancelToken::new()),
        Err(LlmError::MissingKey)
    );
    assert_eq!(
        rp.suggest(
            &ReplyRequest {
                lines: vec!["hi".to_string()],
                conversation: Some(Lang::En),
                gloss: Lang::Ko,
                prompt_context: None,
            },
            &mut |_| {},
            &CancelToken::new()
        ),
        Err(LlmError::MissingKey)
    );
}

#[test]
fn a2_1_and_u5_cancel_in_flight_translate_within_2s() {
    let server = MockServer::spawn(1, |_req, _stream, _| {
        // Accept request and hold socket open for 6 seconds without sending headers
        thread::sleep(Duration::from_secs(6));
        false
    });

    let client = test_client(
        server.base_url(),
        "sk-fake-cancel-tx",
        ClientTimeouts::default(),
    );
    let cancel = CancelToken::new();
    let cancel_bg = cancel.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(120));
        cancel_bg.cancel();
    });

    let req = TranslateRequest {
        id: SentenceId(3),
        text: "Cancel me while waiting".to_string(),
        context: vec![],
        source: Some(Lang::En),
        target: Lang::Ko,
        prompt_context: None,
    };

    let started = Instant::now();
    let res = client.translate(&req, &cancel);
    let elapsed = started.elapsed();

    assert_eq!(res, Err(LlmError::Cancelled));
    assert!(
        elapsed < Duration::from_secs(2),
        "cancellation must finish within 2s, took {elapsed:?}"
    );
    // Drop server cleanly without blocking test on the 6s sleep
    std::mem::forget(server);
}

#[test]
fn t2_1_keep_alive_reuses_connection_and_reconnects_once_on_stale_close() {
    let server = MockServer::spawn(2, |_req, stream, conn_idx| {
        if conn_idx == 0 {
            // Serve request 1 with keep-alive, then immediately close the socket
            // after writing the response so the pooled connection becomes stale.
            static FIRST_CONN_REQS: AtomicUsize = AtomicUsize::new(0);
            let n = FIRST_CONN_REQS.fetch_add(1, Ordering::SeqCst);
            let resp = r#"{"choices":[{"message":{"content":"첫 번째"}}],"usage":{"prompt_tokens":10,"completion_tokens":5}}"#;
            write_json_response(stream, "200 OK", &[], resp, true);
            if n == 0 {
                // Keep socket alive for request 2 on the same connection
                return true;
            }
            // After request 2, close socket so request 3 sees stale pooled socket
            return false;
        }
        let resp = r#"{"choices":[{"message":{"content":"재연결 성공"}}],"usage":{"prompt_tokens":12,"completion_tokens":6}}"#;
        write_json_response(stream, "200 OK", &[], resp, false);
        false
    });

    let client = test_client(
        server.base_url(),
        "sk-fake-keepalive",
        ClientTimeouts::default(),
    );
    let req = TranslateRequest {
        id: SentenceId(1),
        text: "ping".to_string(),
        context: vec![],
        source: Some(Lang::En),
        target: Lang::Ko,
        prompt_context: None,
    };

    let r1 = client.translate(&req, &CancelToken::new()).expect("req 1");
    assert_eq!(r1.text, "첫 번째");
    let r2 = client.translate(&req, &CancelToken::new()).expect("req 2");
    assert_eq!(r2.text, "첫 번째");
    assert_eq!(
        server.connection_count(),
        1,
        "req 1 and req 2 must reuse the same keep-alive connection"
    );

    // Give the mock server a moment to close connection 0 after req 2
    thread::sleep(Duration::from_millis(50));

    let r3 = client.translate(&req, &CancelToken::new()).expect("req 3");
    assert_eq!(r3.text, "재연결 성공");
    assert_eq!(server.connection_count(), 2);
}

// ---------------------------------------------------------------------------
// A2.2 & U5: SSE streaming (multi-chunk, split mid-line & mid-UTF-8, usage, [DONE], cancel)
// ---------------------------------------------------------------------------

#[test]
fn a2_2_sse_streaming_mid_line_mid_utf8_usage_and_done() {
    let server = MockServer::spawn(1, |_req, stream, _| {
        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.flush();

        // Build full SSE stream payload including multi-byte UTF-8 ('▶', Korean hangul),
        // comments, blank lines, empty content delta, usage chunk, and [DONE].
        let full_reply = concat!(
            "▶ Ready for the next round?\n",
            "다음 라운드 준비됐어?\n",
            "Yeah, let's queue up.\n",
            "응, 큐 돌리자.\n",
            "Give me a second.\n",
            "잠깐만 기다려 줘.\n",
            "I'm good to go!\n",
            "나 준비 끝!"
        );

        let chunk1 = ": keep-alive comment\n\ndata: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"\"}}]}\n\n";
        let part_a = &full_reply[..28]; // splits right around '▶ Ready for the next round?\n'
        let part_b = &full_reply[28..64];
        let part_c = &full_reply[64..];

        let sse_a = format!(
            "data: {{\"choices\":[{{\"delta\":{{\"content\":{}}}}}]}}\n\n",
            serde_json::to_string(part_a).unwrap()
        );
        let sse_b = format!(
            "data: {{\"choices\":[{{\"delta\":{{\"content\":{}}}}}]}}\n\n",
            serde_json::to_string(part_b).unwrap()
        );
        let sse_c = format!(
            "data: {{\"choices\":[{{\"delta\":{{\"content\":{}}}}}]}}\n\n",
            serde_json::to_string(part_c).unwrap()
        );
        let sse_usage = concat!(
            "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":210,\"completion_tokens\":85,\"prompt_tokens_details\":{\"cached_tokens\":64}}}\n\n",
            "data: [DONE]\n\n"
        );

        let mut combined = Vec::new();
        combined.extend_from_slice(chunk1.as_bytes());
        combined.extend_from_slice(sse_a.as_bytes());
        combined.extend_from_slice(sse_b.as_bytes());
        combined.extend_from_slice(sse_c.as_bytes());
        combined.extend_from_slice(sse_usage.as_bytes());

        // Intentionally slice into tiny 17-byte HTTP chunks so boundaries fall
        // mid-SSE-line AND mid-UTF-8 multibyte character!
        for piece in combined.chunks(17) {
            write_http_chunk(stream, piece);
            thread::sleep(Duration::from_millis(2));
        }
        let _ = stream.write_all(b"0\r\n\r\n");
        let _ = stream.flush();
        false
    });

    let client = test_client(server.base_url(), "sk-fake-sse", ClientTimeouts::default());
    let req = ReplyRequest {
        lines: vec![
            "That last game was close.".to_string(),
            "Ready for the next round?".to_string(),
        ],
        conversation: Some(Lang::En),
        gloss: Lang::Ko,
        prompt_context: None,
    };

    let mut snapshots: Vec<String> = Vec::new();
    let out = client
        .suggest(
            &req,
            &mut |acc| snapshots.push(acc.to_string()),
            &CancelToken::new(),
        )
        .expect("SSE reply should succeed");

    // Verify request shape
    let recorded = server.requests();
    assert_eq!(recorded.len(), 1);
    let body = recorded[0].body_json();
    assert_eq!(body["model"], "gpt-5.4-mini");
    assert_eq!(body["stream"], true);
    assert_eq!(body["stream_options"]["include_usage"], true);
    assert_eq!(body["reasoning_effort"], "none");
    assert_eq!(body["messages"][0]["role"], "system");
    assert_eq!(
        body["messages"][0]["content"],
        reply_system_prompt(Some(Lang::En), Lang::Ko)
    );
    assert_eq!(body["messages"][1]["role"], "user");
    assert_eq!(
        body["messages"][1]["content"],
        "Transcript (oldest first):\n- That last game was close.\n- Ready for the next round?"
    );

    // Verify incremental full-text callbacks (not increments)
    assert_eq!(snapshots.len(), 3);
    assert!(snapshots[1].starts_with(&snapshots[0]));
    assert!(snapshots[2].starts_with(&snapshots[1]));
    assert_eq!(snapshots[2], out.raw);

    // Verify usage from final usage chunk
    assert_eq!(out.usage.model, "gpt-5.4-mini");
    assert_eq!(out.usage.input_tokens, 210);
    assert_eq!(out.usage.cached_input_tokens, 64);
    assert_eq!(out.usage.output_tokens, 85);

    // Verify parsed ReplySet
    let parsed = out.parsed.expect("8-line reply should parse");
    assert_eq!(parsed.target_text, "Ready for the next round?");
    assert_eq!(
        parsed.target_gloss.as_deref(),
        Some("다음 라운드 준비됐어?")
    );
    assert_eq!(parsed.replies.len(), 3);
    assert_eq!(parsed.replies[0].text, "Yeah, let's queue up.");
    assert_eq!(parsed.replies[0].gloss.as_deref(), Some("응, 큐 돌리자."));
    assert_eq!(parsed.replies[2].text, "I'm good to go!");
    assert_eq!(parsed.replies[2].gloss.as_deref(), Some("나 준비 끝!"));
}

#[test]
fn u5_sse_mid_stream_cancellation_completes_within_2s() {
    let server = MockServer::spawn(1, |_req, stream, _| {
        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
        let _ = stream.write_all(head.as_bytes());
        write_http_chunk(
            stream,
            b"data: {\"choices\":[{\"delta\":{\"content\":\"\xe2\x96\xb6 First chunk\"}}]}\n\n",
        );
        // Stall mid-stream for 8 seconds
        thread::sleep(Duration::from_secs(8));
        false
    });

    let client = test_client(
        server.base_url(),
        "sk-fake-sse-cancel",
        ClientTimeouts::default(),
    );
    let cancel = CancelToken::new();
    let cancel_bg = cancel.clone();

    let req = ReplyRequest {
        lines: vec!["Still talking...".to_string()],
        conversation: Some(Lang::En),
        gloss: Lang::Ko,
        prompt_context: None,
    };

    let mut saw_first_chunk = false;
    let mut cancel_started: Option<Instant> = None;
    let res = client.suggest(
        &req,
        &mut |text| {
            if !saw_first_chunk && text.contains("First chunk") {
                saw_first_chunk = true;
                cancel_started = Some(Instant::now());
                let c = cancel_bg.clone();
                thread::spawn(move || {
                    thread::sleep(Duration::from_millis(50));
                    c.cancel();
                });
            }
        },
        &cancel,
    );

    assert!(saw_first_chunk, "should have received first SSE delta");
    assert_eq!(res, Err(LlmError::Cancelled));
    let cancel_elapsed = cancel_started.expect("timer").elapsed();
    assert!(
        cancel_elapsed < Duration::from_secs(2),
        "mid-stream cancel must complete within 2s, took {cancel_elapsed:?}"
    );
    std::mem::forget(server);
}

#[test]
fn a2_2_sse_broken_json_returns_bad_response() {
    let server = MockServer::spawn(1, |_req, stream, _| {
        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
        let _ = stream.write_all(head.as_bytes());
        write_http_chunk(stream, b"data: {broken_json\n\n");
        let _ = stream.write_all(b"0\r\n\r\n");
        let _ = stream.flush();
        false
    });

    let client = test_client(
        server.base_url(),
        "sk-fake-sse-bad",
        ClientTimeouts::default(),
    );
    let req = ReplyRequest {
        lines: vec!["Hello".to_string()],
        conversation: Some(Lang::En),
        gloss: Lang::Ko,
        prompt_context: None,
    };
    let err = client
        .suggest(&req, &mut |_| {}, &CancelToken::new())
        .expect_err("broken SSE JSON should fail");
    assert!(matches!(err, LlmError::BadResponse(_)));
}

// ---------------------------------------------------------------------------
// A2.4: No API key leak across ALL error paths, Debug outputs, and logs
// ---------------------------------------------------------------------------

#[test]
fn a2_4_key_never_leaks_in_any_error_debug_or_log() {
    let logger = init_capture_logger();
    let fake_key = "sk-SUPER-SECRET-CANARY-9876543210";

    let server = MockServer::spawn(6, move |_req, stream, conn_idx| {
        match conn_idx {
            0 => {
                // 401 echoing the key in error body
                let body = format!(
                    r#"{{"error":{{"message":"Incorrect API key provided: {fake_key}. Header was Authorization: Bearer {fake_key}"}}}}"#
                );
                write_json_response(stream, "401 Unauthorized", &[], &body, false);
            }
            1 => {
                // 500 echoing the key in raw text
                let body = format!("internal error for Bearer {fake_key} ({fake_key})");
                write_json_response(stream, "500 Internal Server Error", &[], &body, false);
            }
            2 => {
                // 200 with broken JSON containing the key
                let body = format!("not-json {fake_key}");
                write_json_response(stream, "200 OK", &[], &body, false);
            }
            3 => {
                // 429 echoing key
                let body = format!("rate limited {fake_key}");
                write_json_response(
                    stream,
                    "429 Too Many Requests",
                    &[("Retry-After", "1")],
                    &body,
                    false,
                );
            }
            4 => {
                // Reply endpoint 500 echoing key
                let body = format!("reply error for {fake_key}");
                write_json_response(stream, "500 Internal Server Error", &[], &body, false);
            }
            _ => {
                // Reply endpoint SSE broken JSON echoing key
                let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(head.as_bytes());
                let bad_sse = format!("data: {{invalid {fake_key}\n\n");
                write_http_chunk(stream, bad_sse.as_bytes());
                let _ = stream.write_all(b"0\r\n\r\n");
                let _ = stream.flush();
            }
        }
        false
    });

    let client = test_client(server.base_url(), fake_key, ClientTimeouts::default());

    // Check Debug representations
    let client_dbg = format!("{client:?}");
    assert!(!client_dbg.contains(fake_key));

    let req = TranslateRequest {
        id: SentenceId(99),
        text: "Private sentence should not leak to logs".to_string(),
        context: vec![],
        source: Some(Lang::En),
        target: Lang::Ko,
        prompt_context: None,
    };

    // 401, 500, broken JSON, 429 on translate
    let mut errors: Vec<LlmError> = (0..4)
        .map(|_| {
            client
                .translate(&req, &CancelToken::new())
                .expect_err("must fail")
        })
        .collect();

    // 500 and broken SSE JSON on suggest
    let reply_req = ReplyRequest {
        lines: vec!["Private reply line should not leak".to_string()],
        conversation: Some(Lang::En),
        gloss: Lang::Ko,
        prompt_context: None,
    };
    errors.push(
        client
            .suggest(&reply_req, &mut |_| {}, &CancelToken::new())
            .expect_err("reply 500 must fail"),
    );
    errors.push(
        client
            .suggest(&reply_req, &mut |_| {}, &CancelToken::new())
            .expect_err("reply broken SSE must fail"),
    );

    // Also test unreachable port (Network error)
    let dead_client = test_client(
        "http://127.0.0.1:1/v1",
        fake_key,
        ClientTimeouts {
            connect: Duration::from_millis(200),
            translate: Duration::from_millis(500),
            reply: Duration::from_millis(500),
            ..ClientTimeouts::default()
        },
    );
    let net_err = dead_client
        .translate(&req, &CancelToken::new())
        .expect_err("unreachable port must fail");

    // Also test pre-cancelled error
    let cancelled = CancelToken::new();
    cancelled.cancel();
    let cancel_err = client
        .translate(&req, &cancelled)
        .expect_err("cancelled must fail");

    for err in errors.into_iter().chain([net_err, cancel_err]) {
        let disp = err.to_string();
        let dbg = format!("{err:?}");
        assert!(
            !disp.contains(fake_key),
            "key leaked in Display of {err:?}: {disp}"
        );
        assert!(
            !dbg.contains(fake_key),
            "key leaked in Debug of {err:?}: {dbg}"
        );
    }

    // Verify none of the captured log lines contain the key or the caption text
    let log_lines = logger.entries.lock().unwrap();
    for line in log_lines.iter() {
        assert!(!line.contains(fake_key), "key leaked in log line: {line}");
        assert!(
            !line.contains("Private sentence should not leak to logs"),
            "caption text leaked in log line: {line}"
        );
    }
}

#[test]
fn t2_5_prompts_are_non_empty_and_well_formed() {
    assert!(TRANSLATE_SYSTEM_PROMPT.contains('🔤'));
    assert!(TRANSLATE_SYSTEM_PROMPT.contains("반말"));
    assert!(REPLY_SYSTEM_PROMPT.contains('▶'));
    assert!(REPLY_SYSTEM_PROMPT.contains("8 lines"));

    // Verify parse_reply on a minimal valid output matching prompt template
    let sample = "▶ Hey!\n안녕!\nHi there!\n안녕!\n";
    let parsed = parse_reply(sample, true).expect("minimal sample");
    assert_eq!(parsed.target_text, "Hey!");
    assert_eq!(parsed.target_gloss.as_deref(), Some("안녕!"));
    assert_eq!(parsed.replies.len(), 1);
}

// ---------------------------------------------------------------------------
// L-T5: Dynamic system prompts in HTTP requests for requested languages
// ---------------------------------------------------------------------------

#[test]
fn l_t5_requests_use_dynamic_system_prompts_for_requested_languages() {
    let server = MockServer::spawn(4, |_req, stream, conn_idx| {
        match conn_idx {
            0 => {
                // ja -> ko translate
                let resp = r#"{"choices":[{"message":{"content":"잠깐만, 마이크 음소거였을지도 몰라."}}],"usage":{"prompt_tokens":90,"completion_tokens":14}}"#;
                write_json_response(stream, "200 OK", &[], resp, false);
            }
            1 => {
                // None -> en translate
                let resp = r#"{"choices":[{"message":{"content":"Want to run one more match tonight?"}}],"usage":{"prompt_tokens":85,"completion_tokens":10}}"#;
                write_json_response(stream, "200 OK", &[], resp, false);
            }
            2 => {
                // ja / en glossed reply (8 lines)
                let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(head.as_bytes());
                let full_reply = concat!(
                    "▶ もう一戦行く？\n",
                    "Going for one more match?\n",
                    "うん、行こう！\n",
                    "Yeah, let's go!\n",
                    "ちょっと水取ってくる。\n",
                    "Let me grab some water.\n",
                    "今日はここまでにする。\n",
                    "I'm calling it a night."
                );
                let sse = format!(
                    "data: {{\"choices\":[{{\"delta\":{{\"content\":{}}}}}]}}\n\ndata: {{\"choices\":[],\"usage\":{{\"prompt_tokens\":180,\"completion_tokens\":60}}}}\n\ndata: [DONE]\n\n",
                    serde_json::to_string(full_reply).unwrap()
                );
                write_http_chunk(stream, sse.as_bytes());
                let _ = stream.write_all(b"0\r\n\r\n");
                let _ = stream.flush();
            }
            _ => {
                // ko / ko unglossed reply (4 lines)
                let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(head.as_bytes());
                let full_reply = concat!(
                    "▶ 한 판만 더 돌리고 잘래?\n",
                    "응, 딱 한 판만 더 하자.\n",
                    "난 이제 너무 졸려서 먼저 갈게.\n",
                    "물 좀 떠 올게 잠깐만."
                );
                let sse = format!(
                    "data: {{\"choices\":[{{\"delta\":{{\"content\":{}}}}}]}}\n\ndata: {{\"choices\":[],\"usage\":{{\"prompt_tokens\":160,\"completion_tokens\":45}}}}\n\ndata: [DONE]\n\n",
                    serde_json::to_string(full_reply).unwrap()
                );
                write_http_chunk(stream, sse.as_bytes());
                let _ = stream.write_all(b"0\r\n\r\n");
                let _ = stream.flush();
            }
        }
        false
    });

    let client = test_client(server.base_url(), "sk-fake-lt5", ClientTimeouts::default());

    // 1. ja -> ko translation
    let tx_ja_ko = TranslateRequest {
        id: SentenceId(10),
        text: "ちょっと待って、マイクミュートだったかも。".to_string(),
        context: vec![],
        source: Some(Lang::Ja),
        target: Lang::Ko,
        prompt_context: None,
    };
    let out1 = client
        .translate(&tx_ja_ko, &CancelToken::new())
        .expect("ja->ko translate");
    assert_eq!(out1.text, "잠깐만, 마이크 음소거였을지도 몰라.");

    // 2. None -> en translation
    let tx_none_en = TranslateRequest {
        id: SentenceId(11),
        text: "오늘 저녁에 한 판 더 돌릴래?".to_string(),
        context: vec![],
        source: None,
        target: Lang::En,
        prompt_context: None,
    };
    let out2 = client
        .translate(&tx_none_en, &CancelToken::new())
        .expect("None->en translate");
    assert_eq!(out2.text, "Want to run one more match tonight?");

    // 3. ja / en glossed reply
    let rp_ja_en = ReplyRequest {
        lines: vec!["もう一戦行く？".to_string()],
        conversation: Some(Lang::Ja),
        gloss: Lang::En,
        prompt_context: None,
    };
    let out3 = client
        .suggest(&rp_ja_en, &mut |_| {}, &CancelToken::new())
        .expect("ja/en reply");
    let parsed3 = out3.parsed.expect("ja/en 8-line parsed");
    assert_eq!(parsed3.target_text, "もう一戦行く？");
    assert_eq!(
        parsed3.target_gloss.as_deref(),
        Some("Going for one more match?")
    );
    assert_eq!(parsed3.replies.len(), 3);
    assert_eq!(parsed3.replies[0].gloss.as_deref(), Some("Yeah, let's go!"));

    // 4. ko / ko unglossed reply
    let rp_ko_ko = ReplyRequest {
        lines: vec!["한 판만 더 돌리고 잘래?".to_string()],
        conversation: Some(Lang::Ko),
        gloss: Lang::Ko,
        prompt_context: None,
    };
    let out4 = client
        .suggest(&rp_ko_ko, &mut |_| {}, &CancelToken::new())
        .expect("ko/ko reply");
    let parsed4 = out4.parsed.expect("ko/ko 4-line parsed");
    assert_eq!(parsed4.target_text, "한 판만 더 돌리고 잘래?");
    assert_eq!(parsed4.target_gloss, None);
    assert_eq!(parsed4.replies.len(), 3);
    assert!(parsed4.replies.iter().all(|r| r.gloss.is_none()));
    assert_eq!(parsed4.replies[0].text, "응, 딱 한 판만 더 하자.");

    // Verify all 4 recorded system prompts match their requested languages
    let recorded = server.requests();
    assert_eq!(recorded.len(), 4);
    assert_eq!(
        recorded[0].body_json()["messages"][0]["content"],
        translate_system_prompt(Some(Lang::Ja), Lang::Ko)
    );
    assert_eq!(
        recorded[1].body_json()["messages"][0]["content"],
        translate_system_prompt(None, Lang::En)
    );
    assert_eq!(
        recorded[2].body_json()["messages"][0]["content"],
        reply_system_prompt(Some(Lang::Ja), Lang::En)
    );
    assert_eq!(
        recorded[3].body_json()["messages"][0]["content"],
        reply_system_prompt(Some(Lang::Ko), Lang::Ko)
    );
}

// ---------------------------------------------------------------------------
// L-5: Live OpenAI multi-language verification (6 synthetic calls <= 8 limit)
// ---------------------------------------------------------------------------

#[test]
#[ignore = "Live OpenAI L-5 multi-language verification (6 synthetic calls); run once with RTT_LIVE_TEST=1"]
fn l_5_live_multilang_verification() {
    if std::env::var("RTT_LIVE_TEST").as_deref() != Ok("1") {
        panic!("Set RTT_LIVE_TEST=1 to run L-5 live verification");
    }

    let cfg = Config::default();
    let client = OpenAiClient::new(&cfg, KeySource::System);
    assert!(
        client.has_key(),
        "OPENAI_API_KEY must be available in env or HKCU\\Environment"
    );

    let prices = PriceTable::with_defaults();
    let mut total_cost = 0.0_f64;

    eprintln!("=== RENDERED PROMPT: translate(Some(En), Ko) ===");
    eprintln!("{}", translate_system_prompt(Some(Lang::En), Lang::Ko));
    eprintln!("=== RENDERED PROMPT: reply(Some(En), Ko) ===");
    eprintln!("{}", reply_system_prompt(Some(Lang::En), Lang::Ko));
    eprintln!("=== RENDERED PROMPT: reply(Some(Ko), Ko) ===");
    eprintln!("{}", reply_system_prompt(Some(Lang::Ko), Lang::Ko));
    eprintln!("=== L-5 LIVE CALLS (6 total <= 8) ===");

    let tx_cases = [
        (
            "1. translate en->ko",
            Some(Lang::En),
            Lang::Ko,
            "Wait, did the server just crash right before the boss died?",
        ),
        (
            "2. translate ja->ko",
            Some(Lang::Ja),
            Lang::Ko,
            "あ、ちょっと待って、マイクミュートになってたかも。",
        ),
        (
            "3. translate None->en",
            None,
            Lang::En,
            "오늘 저녁에 한 판 더 돌릴래?",
        ),
        (
            "4. translate en->ja",
            Some(Lang::En),
            Lang::Ja,
            "I'll be right back, just grabbing some water.",
        ),
    ];

    for (idx, (label, source, target, text)) in tx_cases.iter().enumerate() {
        let req = TranslateRequest {
            id: SentenceId((idx + 1) as u64),
            text: (*text).to_string(),
            context: vec![],
            source: *source,
            target: *target,
            prompt_context: None,
        };
        let out = client
            .translate(&req, &CancelToken::new())
            .expect("live translate call should succeed");
        assert!(!out.text.is_empty());
        assert!(!out.text.contains('🔤'));
        let cost = prices.cost_usd(&out.usage).unwrap_or(0.0);
        total_cost += cost;
        eprintln!(
            "[{label}] input={text:?} | output={:?} | tokens=in:{}(cached:{})/out:{} | latency={}ms | cost=${cost:.6}",
            out.text,
            out.usage.input_tokens,
            out.usage.cached_input_tokens,
            out.usage.output_tokens,
            out.latency_ms,
        );
    }

    // 5. reply en / ko (8-line glossed)
    let rp_en_ko = ReplyRequest {
        lines: vec![
            "That boss fight took forever.".to_string(),
            "Are we queuing one more match before calling it a night?".to_string(),
        ],
        conversation: Some(Lang::En),
        gloss: Lang::Ko,
        prompt_context: None,
    };
    let t5 = Instant::now();
    let out5 = client
        .suggest(&rp_en_ko, &mut |_| {}, &CancelToken::new())
        .expect("live en/ko reply should succeed");
    let latency5_ms = t5.elapsed().as_millis();
    let cost5 = prices.cost_usd(&out5.usage).unwrap_or(0.0);
    total_cost += cost5;
    let parsed5 = out5.parsed.as_ref().expect("en/ko reply should parse");
    assert!(parsed5.target_gloss.is_some());
    assert!(parsed5.replies.iter().all(|r| r.gloss.is_some()));
    eprintln!(
        "[5. reply en/ko] input={:?} | parsed_replies={} | target_gloss_some={} | tokens=in:{}(cached:{})/out:{} | latency={}ms | cost=${cost5:.6}\nRAW:\n{}",
        rp_en_ko.lines,
        parsed5.replies.len(),
        parsed5.target_gloss.is_some(),
        out5.usage.input_tokens,
        out5.usage.cached_input_tokens,
        out5.usage.output_tokens,
        latency5_ms,
        out5.raw,
    );

    // 6. reply ko / ko (4-line unglossed)
    let rp_ko_ko = ReplyRequest {
        lines: vec![
            "방금 판 진짜 아슬아슬했다.".to_string(),
            "한 판만 더 돌리고 잘래?".to_string(),
        ],
        conversation: Some(Lang::Ko),
        gloss: Lang::Ko,
        prompt_context: None,
    };
    let t6 = Instant::now();
    let out6 = client
        .suggest(&rp_ko_ko, &mut |_| {}, &CancelToken::new())
        .expect("live ko/ko reply should succeed");
    let latency6_ms = t6.elapsed().as_millis();
    let cost6 = prices.cost_usd(&out6.usage).unwrap_or(0.0);
    total_cost += cost6;
    let parsed6 = out6.parsed.as_ref().expect("ko/ko reply should parse");
    assert!(parsed6.target_gloss.is_none());
    assert!(parsed6.replies.iter().all(|r| r.gloss.is_none()));
    eprintln!(
        "[6. reply ko/ko] input={:?} | parsed_replies={} | target_gloss_none={} | tokens=in:{}(cached:{})/out:{} | latency={}ms | cost=${cost6:.6}\nRAW:\n{}",
        rp_ko_ko.lines,
        parsed6.replies.len(),
        parsed6.target_gloss.is_none(),
        out6.usage.input_tokens,
        out6.usage.cached_input_tokens,
        out6.usage.output_tokens,
        latency6_ms,
        out6.raw,
    );

    eprintln!("=== TOTAL L-5 COST (6 calls): ${total_cost:.6} ===");
    assert!(
        total_cost < 0.05,
        "L-5 verification cost unexpectedly high: ${total_cost:.6}"
    );
}

// ---------------------------------------------------------------------------
// A2.5: Live OpenAI API smoke test (ignored by default, gated by RTT_LIVE_TEST=1)
// ---------------------------------------------------------------------------

#[test]
#[ignore = "Live OpenAI API smoke test; run once with RTT_LIVE_TEST=1"]
fn a2_5_live_openai_smoke_test() {
    if std::env::var("RTT_LIVE_TEST").as_deref() != Ok("1") {
        panic!("Set RTT_LIVE_TEST=1 to run the live OpenAI smoke test");
    }

    let cfg = Config::default();
    let client = OpenAiClient::new(&cfg, KeySource::System);
    assert!(
        client.has_key(),
        "OPENAI_API_KEY must be available in env or HKCU\\Environment"
    );

    let prices = PriceTable::with_defaults();

    // 1. Live translation (1 call)
    let tx_req = TranslateRequest {
        id: SentenceId(1),
        text: "Well, that was fast.".to_string(),
        context: vec![],
        source: Some(Lang::En),
        target: Lang::Ko,
        prompt_context: None,
    };
    let tx_out = client
        .translate(&tx_req, &CancelToken::new())
        .expect("live translate call should succeed");
    assert!(
        !tx_out.text.is_empty(),
        "translation text must be non-empty"
    );
    assert!(!tx_out.text.contains('🔤'), "markers must be stripped");
    assert!(tx_out.usage.input_tokens > 0);
    assert!(tx_out.usage.output_tokens > 0);

    // 2. Live streaming reply suggestion (1 call)
    let reply_req = ReplyRequest {
        lines: vec![
            "We just finished the boss fight.".to_string(),
            "Do you want to run one more match before calling it a night?".to_string(),
        ],
        conversation: Some(Lang::En),
        gloss: Lang::Ko,
        prompt_context: None,
    };
    let mut delta_count = 0usize;
    let reply_out = client
        .suggest(
            &reply_req,
            &mut |_acc| {
                delta_count += 1;
            },
            &CancelToken::new(),
        )
        .expect("live reply call should succeed");
    assert!(delta_count > 0, "must receive streaming deltas");
    assert!(!reply_out.raw.is_empty(), "raw reply must be non-empty");
    assert!(reply_out.usage.input_tokens > 0);
    assert!(reply_out.usage.output_tokens > 0);

    let tx_cost = prices.cost_usd(&tx_out.usage).unwrap_or(0.0);
    let reply_cost = prices.cost_usd(&reply_out.usage).unwrap_or(0.0);
    let total_cost = tx_cost + reply_cost;
    assert!(
        total_cost < 0.01,
        "live smoke test cost exceeded $0.01: ${total_cost:.6}"
    );

    eprintln!(
        "A2.5 live smoke passed: translate(tokens={}/{}, cached={}, latency={}ms, cost=${tx_cost:.6}), reply(deltas={}, parsed={}, tokens={}/{}, cached={}, cost=${reply_cost:.6}), total=${total_cost:.6}",
        tx_out.usage.input_tokens,
        tx_out.usage.output_tokens,
        tx_out.usage.cached_input_tokens,
        tx_out.latency_ms,
        delta_count,
        reply_out.parsed.is_some(),
        reply_out.usage.input_tokens,
        reply_out.usage.output_tokens,
        reply_out.usage.cached_input_tokens,
    );
}
