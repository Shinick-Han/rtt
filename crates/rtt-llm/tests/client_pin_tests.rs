//! Integration pin tests for `OpenAiClient` (`docs/llm-plan.md` 4.1 P-1..P-14).
//!
//! All tests run strictly offline against loopback `127.0.0.1` mock TCP servers
//! using fake API keys (`sk-pin-...`) and a thread-isolated log capture logger.

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread::{self, ThreadId};
use std::time::Duration;

use log::Level;
use rtt_core::{
    ActionItem, BriefOutput, BriefRequest, CancelToken, ComposeRequest, Config, ContextPair,
    Keynote, KeynoteKind, KeynoteOutput, KeynoteRequest, Lang, LlmError, NoteLine, NoteTaker,
    Provider, ReplyOutput, ReplyPair, ReplyRequest, ReplySet, ReplySuggester, SentenceId, Speaker,
    SummaryOutput, SummaryRequest, Timestamp, TranslateOutput, TranslateRequest, Translator, Usage,
};
use rtt_llm::{
    brief_system_prompt, compose_system_prompt, keynotes_system_prompt, reply_system_prompt,
    summary_system_prompt, translate_system_prompt, ApiKey, ClientTimeouts, KeySource,
    OpenAiClient,
};
use serde_json::{json, Value};

// ---------------------------------------------------------------------------
// Thread-scoped capture logger (C-3)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
struct LogEntry {
    level: Level,
    target: String,
    message: String,
}

struct ThreadCaptureLogger {
    by_thread: Mutex<HashMap<ThreadId, Vec<LogEntry>>>,
}

impl log::Log for ThreadCaptureLogger {
    fn enabled(&self, _metadata: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        if !record.target().starts_with("rtt_llm") {
            return;
        }
        let tid = thread::current().id();
        let entry = LogEntry {
            level: record.level(),
            target: record.target().to_string(),
            message: format!("{}", record.args()),
        };
        let mut map = self.by_thread.lock().unwrap_or_else(|e| e.into_inner());
        map.entry(tid).or_default().push(entry);
    }

    fn flush(&self) {}
}

fn capture_logger() -> &'static ThreadCaptureLogger {
    static INSTALLED: OnceLock<&'static ThreadCaptureLogger> = OnceLock::new();
    INSTALLED.get_or_init(|| {
        let logger: &'static ThreadCaptureLogger = Box::leak(Box::new(ThreadCaptureLogger {
            by_thread: Mutex::new(HashMap::new()),
        }));
        log::set_logger(logger).expect("install thread capture logger");
        log::set_max_level(log::LevelFilter::Trace);
        logger
    })
}

fn clear_thread_logs() {
    let logger = capture_logger();
    let tid = thread::current().id();
    let mut map = logger.by_thread.lock().unwrap_or_else(|e| e.into_inner());
    map.remove(&tid);
}

fn take_thread_logs() -> Vec<LogEntry> {
    let logger = capture_logger();
    let tid = thread::current().id();
    let mut map = logger.by_thread.lock().unwrap_or_else(|e| e.into_inner());
    map.remove(&tid)
        .unwrap_or_default()
        .into_iter()
        .map(|mut e| {
            e.message = normalize_latency_ms(&e.message);
            e
        })
        .collect()
}

fn normalize_latency_ms(msg: &str) -> String {
    const NEEDLE: &str = "latency_ms=";
    let mut out = String::with_capacity(msg.len());
    let mut rest = msg;
    while let Some(idx) = rest.find(NEEDLE) {
        let split_at = idx + NEEDLE.len();
        out.push_str(&rest[..split_at]);
        let after = &rest[split_at..];
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 {
            out.push_str("<MS>");
            rest = &after[digits..];
        } else {
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn log_entry(level: Level, message: &str) -> LogEntry {
    LogEntry {
        level,
        target: "rtt_llm::client".to_string(),
        message: message.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Loopback TCP HTTP mock server (copied and self-contained)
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
    addr: SocketAddr,
    base_url: String,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    stop: Arc<AtomicBool>,
    stop_tx: Option<mpsc::Sender<()>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockServer {
    fn spawn<F>(max_connections: usize, handler: F) -> Self
    where
        F: Fn(&RecordedRequest, &mut TcpStream, usize) -> bool + Send + Sync + 'static,
    {
        Self::spawn_with_stop(max_connections, move |req, stream, idx, _stop_rx| {
            handler(req, stream, idx)
        })
    }

    fn spawn_with_stop<F>(max_connections: usize, handler: F) -> Self
    where
        F: Fn(&RecordedRequest, &mut TcpStream, usize, &mpsc::Receiver<()>) -> bool
            + Send
            + Sync
            + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (stop_tx, stop_rx) = mpsc::channel();

        let reqs_bg = Arc::clone(&requests);
        let stop_bg = Arc::clone(&stop);
        let handler = Arc::new(handler);

        let handle = thread::spawn(move || {
            for conn_idx in 0..max_connections {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                if stop_bg.load(Ordering::SeqCst) {
                    break;
                }
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

                while let Some(req) = read_http_request(&mut stream) {
                    reqs_bg.lock().unwrap().push(req.clone());
                    let keep_open = handler(&req, &mut stream, conn_idx, &stop_rx);
                    if !keep_open || stop_bg.load(Ordering::SeqCst) {
                        break;
                    }
                }
            }
        });

        Self {
            addr,
            base_url: format!("http://{addr}/v1"),
            requests,
            stop,
            stop_tx: Some(stop_tx),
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
        self.stop.store(true, Ordering::SeqCst);
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(());
        }
        let _ = TcpStream::connect(self.addr);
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
) {
    let body_bytes = body.as_bytes();
    let mut head = format!(
        "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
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

fn write_sse_chunks(stream: &mut TcpStream, chunks: &[&[u8]]) {
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
    let _ = stream.write_all(head.as_bytes());
    for chunk in chunks {
        write_http_chunk(stream, chunk);
    }
    let _ = stream.write_all(b"0\r\n\r\n");
    let _ = stream.flush();
}

// ---------------------------------------------------------------------------
// Shared test fixtures
// ---------------------------------------------------------------------------

const PIN_KEY: &str = "sk-pin-test-key-0123456789";

fn extra_with_four_reserved_and_one_normal() -> BTreeMap<String, Value> {
    let mut extra = BTreeMap::new();
    extra.insert("model".to_string(), json!("override-model"));
    extra.insert(
        "messages".to_string(),
        json!([{"role": "user", "content": "override"}]),
    );
    extra.insert("stream".to_string(), json!(false));
    extra.insert(
        "stream_options".to_string(),
        json!({"include_usage": false}),
    );
    extra.insert("temperature".to_string(), json!(0.2));
    extra
}

fn make_client(
    base_url: &str,
    key_source: KeySource,
    timeouts: ClientTimeouts,
    extra: BTreeMap<String, Value>,
) -> OpenAiClient {
    let cfg = Config {
        provider: Provider::Custom,
        api_base: base_url.to_string(),
        translate_model: "pin-translate-model".to_string(),
        translate_extra: extra.clone(),
        reply_model: "pin-reply-model".to_string(),
        reply_extra: extra.clone(),
        notes_model: "pin-notes-model".to_string(),
        notes_extra: extra,
        ..Config::default()
    };
    OpenAiClient::with_timeouts(&cfg, key_source, timeouts)
}

fn make_keyed_client(base_url: &str) -> OpenAiClient {
    let key = ApiKey::new(PIN_KEY).expect("valid fake key");
    make_client(
        base_url,
        KeySource::Static(key),
        ClientTimeouts::default(),
        BTreeMap::new(),
    )
}

fn sample_translate_req() -> TranslateRequest {
    TranslateRequest {
        id: SentenceId(42),
        text: "Good morning.".to_string(),
        context: vec![ContextPair {
            source: "Hello.".to_string(),
            translation: "Hi.".to_string(),
        }],
        source: Some(Lang::En),
        target: Lang::Ja,
        prompt_context: None,
    }
}

fn sample_compose_req() -> ComposeRequest {
    ComposeRequest {
        text: "Let us begin.".to_string(),
        context: vec!["Everyone joined.".to_string(), "Mic check ok.".to_string()],
        source: Lang::Ko,
        target: Lang::En,
        prompt_context: None,
    }
}

fn sample_reply_req() -> ReplyRequest {
    ReplyRequest {
        lines: vec![
            "That match was close.".to_string(),
            "Ready for the next round?".to_string(),
        ],
        conversation: Some(Lang::En),
        gloss: Lang::Ko,
        prompt_context: None,
    }
}

fn sample_keynote_req() -> KeynoteRequest {
    KeynoteRequest {
        target: Lang::En,
        existing: vec!["Existing point".to_string()],
        lines: vec![
            NoteLine {
                at: Timestamp::from_millis(1_000),
                speaker: Some(Speaker::Me),
                text: "Ship on Monday.".to_string(),
                speaker_label: None,
            },
            NoteLine {
                at: Timestamp::from_millis(2_000),
                speaker: Some(Speaker::Them),
                text: "Agreed.".to_string(),
                speaker_label: None,
            },
        ],
    }
}

fn sample_summary_req() -> SummaryRequest {
    SummaryRequest {
        title: "Sprint Review".to_string(),
        target: Lang::En,
        keynotes: vec!["Ship on Monday.".to_string()],
        lines: vec![
            NoteLine {
                at: Timestamp::from_millis(1_000),
                speaker: Some(Speaker::Me),
                text: "All tests pass.".to_string(),
                speaker_label: None,
            },
            NoteLine {
                at: Timestamp::from_millis(2_000),
                speaker: Some(Speaker::Them),
                text: "Let us release.".to_string(),
                speaker_label: None,
            },
        ],
        truncated: true,
    }
}

fn sample_brief_req() -> BriefRequest {
    BriefRequest {
        title: "Release Sync".to_string(),
        target: Lang::En,
        summary_markdown: "## Overview\nRelease on Monday.".to_string(),
        keynotes: vec![Keynote {
            at: Timestamp::from_millis(1_000),
            text: "Release on Monday.".to_string(),
            kind: KeynoteKind::Auto,
        }],
        lines: vec![NoteLine {
            at: Timestamp::from_millis(2_000),
            speaker: Some(Speaker::Me),
            text: "I will draft the notes.".to_string(),
            speaker_label: None,
        }],
    }
}

fn assert_common_request_headers(req: &RecordedRequest, expected_key: &str) {
    assert_eq!(req.method, "POST");
    assert_eq!(req.path, "/v1/chat/completions");
    assert_eq!(
        req.headers.get("authorization").map(String::as_str),
        Some(format!("Bearer {expected_key}").as_str())
    );
    assert_eq!(
        req.headers.get("content-type").map(String::as_str),
        Some("application/json")
    );
}

fn valid_brief_content() -> &'static str {
    r#"{"decisions":["Ship on Monday"],"actions":[{"task":"Draft release notes","owner":"Alex","due":"2026-12-01"},{"task":"Run smoke tests","owner":null,"due":null}],"questions":["Who writes the post?"]}"#
}

fn expected_valid_brief_output() -> BriefOutput {
    BriefOutput {
        decisions: vec!["Ship on Monday".to_string()],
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
        questions: vec!["Who writes the post?".to_string()],
    }
}

// ---------------------------------------------------------------------------
// P-1: T, C, K — 200 OK with 4 reserved extra keys + 1 normal extra key
// ---------------------------------------------------------------------------

#[test]
fn pin_client_p1_translate_ok() {
    clear_thread_logs();
    let server = MockServer::spawn(1, |_req, stream, _| {
        let resp = json!({
            "choices": [{ "message": { "content": "  \u{1f524} Ohayo. \u{1f524}  " } }],
            "usage": {
                "prompt_tokens": 120,
                "completion_tokens": 30,
                "prompt_tokens_details": { "cached_tokens": 16 }
            }
        });
        write_json_response(stream, "200 OK", &[], &resp.to_string());
        false
    });

    let key = ApiKey::new(PIN_KEY).unwrap();
    let client = make_client(
        server.base_url(),
        KeySource::Static(key),
        ClientTimeouts::default(),
        extra_with_four_reserved_and_one_normal(),
    );
    let req = sample_translate_req();
    let out = client
        .translate(&req, &CancelToken::new())
        .expect("translate should succeed");

    let TranslateOutput {
        text,
        usage,
        latency_ms: _latency_ms,
    } = out;
    assert_eq!(text, "Ohayo.");
    assert_eq!(
        usage,
        Usage {
            model: "pin-translate-model".to_string(),
            input_tokens: 120,
            cached_input_tokens: 16,
            output_tokens: 30,
        }
    );

    let reqs = server.requests();
    assert_eq!(reqs.len(), 1);
    assert_common_request_headers(&reqs[0], PIN_KEY);
    assert_eq!(
        reqs[0].body_json(),
        json!({
            "model": "pin-translate-model",
            "messages": [
                { "role": "system", "content": translate_system_prompt(Some(Lang::En), Lang::Ja) },
                { "role": "user", "content": "\u{1f524} Hello. \u{1f524}" },
                { "role": "assistant", "content": "Hi." },
                { "role": "user", "content": "\u{1f524} Good morning. \u{1f524}" },
            ],
            "stream": false,
            "stream_options": { "include_usage": false },
            "temperature": 0.2,
        })
    );

    assert_eq!(
        take_thread_logs(),
        vec![log_entry(
            Level::Debug,
            "translate id=42 model=pin-translate-model in_chars=13 out_chars=6 latency_ms=<MS> tokens=120/30"
        )]
    );
}

#[test]
fn pin_client_p1_compose_ok() {
    clear_thread_logs();
    let server = MockServer::spawn(1, |_req, stream, _| {
        let resp = json!({
            "choices": [{ "message": { "content": " \u{1f524} Let's start. \u{1f524} " } }],
            "usage": {
                "prompt_tokens": 90,
                "completion_tokens": 25,
                "prompt_tokens_details": { "cached_tokens": 8 }
            }
        });
        write_json_response(stream, "200 OK", &[], &resp.to_string());
        false
    });

    let key = ApiKey::new(PIN_KEY).unwrap();
    let client = make_client(
        server.base_url(),
        KeySource::Static(key),
        ClientTimeouts::default(),
        extra_with_four_reserved_and_one_normal(),
    );
    let req = sample_compose_req();
    let out = client
        .compose(&req, &CancelToken::new())
        .expect("compose should succeed");

    let TranslateOutput {
        text,
        usage,
        latency_ms: _latency_ms,
    } = out;
    assert_eq!(text, "Let's start.");
    assert_eq!(
        usage,
        Usage {
            model: "pin-translate-model".to_string(),
            input_tokens: 90,
            cached_input_tokens: 8,
            output_tokens: 25,
        }
    );

    let reqs = server.requests();
    assert_eq!(reqs.len(), 1);
    assert_common_request_headers(&reqs[0], PIN_KEY);
    assert_eq!(
        reqs[0].body_json(),
        json!({
            "model": "pin-translate-model",
            "messages": [
                { "role": "system", "content": compose_system_prompt(Lang::Ko, Lang::En) },
                { "role": "user", "content": "Recent conversation (for reference only, do not translate):\n- Everyone joined.\n- Mic check ok.\n\nSentence to translate:\nLet us begin." },
            ],
            "stream": false,
            "stream_options": { "include_usage": false },
            "temperature": 0.2,
        })
    );

    assert_eq!(
        take_thread_logs(),
        vec![log_entry(
            Level::Debug,
            "compose model=pin-translate-model src=ko dst=en ctx_lines=2 in_chars=13 out_chars=12 latency_ms=<MS> tokens=90/25"
        )]
    );
}

#[test]
fn pin_client_p1_keynotes_ok() {
    clear_thread_logs();
    let server = MockServer::spawn(1, |_req, stream, _| {
        let resp = json!({
            "choices": [{ "message": { "content": "- Ship on Monday\n- Team agreed" } }],
            "usage": {
                "prompt_tokens": 150,
                "completion_tokens": 40,
                "prompt_tokens_details": { "cached_tokens": 12 }
            }
        });
        write_json_response(stream, "200 OK", &[], &resp.to_string());
        false
    });

    let key = ApiKey::new(PIN_KEY).unwrap();
    let client = make_client(
        server.base_url(),
        KeySource::Static(key),
        ClientTimeouts::default(),
        extra_with_four_reserved_and_one_normal(),
    );
    let req = sample_keynote_req();
    let out = client
        .keynotes(&req, &CancelToken::new())
        .expect("keynotes should succeed");

    assert_eq!(
        out,
        KeynoteOutput {
            items: vec!["Ship on Monday".to_string(), "Team agreed".to_string()],
            usage: Usage {
                model: "pin-notes-model".to_string(),
                input_tokens: 150,
                cached_input_tokens: 12,
                output_tokens: 40,
            },
        }
    );

    let reqs = server.requests();
    assert_eq!(reqs.len(), 1);
    assert_common_request_headers(&reqs[0], PIN_KEY);
    // keynotes filters stream and stream_options even though it is non-streaming.
    assert_eq!(
        reqs[0].body_json(),
        json!({
            "model": "pin-notes-model",
            "messages": [
                { "role": "system", "content": keynotes_system_prompt(Lang::En) },
                { "role": "user", "content": "Existing key points (do not repeat):\n- Existing point\n\nNew transcript lines (oldest first):\n- Me: Ship on Monday.\n- Them: Agreed." },
            ],
            "temperature": 0.2,
        })
    );

    assert_eq!(
        take_thread_logs(),
        vec![log_entry(
            Level::Debug,
            "keynotes model=pin-notes-model existing=1 lines=2 items=2 latency_ms=<MS> tokens=150/40"
        )]
    );
}

// ---------------------------------------------------------------------------
// P-2: S, M — 200 SSE with comments, data:(no space), empty payload, empty
//      delta, usage chunk, and trailing lines after [DONE]
// ---------------------------------------------------------------------------

#[test]
fn pin_client_p2_suggest_sse_ok() {
    clear_thread_logs();
    let server = MockServer::spawn(1, |_req, stream, _| {
        let chunks: &[&[u8]] = &[
            b": keep-alive comment\n\n",
            b"data:{\"choices\":[{\"delta\":{\"content\":\"\xe2\x96\xb6 Ready for the next round?\\n\"}}]}\n",
            b"data:\n",
            b"data:   \n",
            b"data: {\"choices\":[{\"delta\":{\"content\":\"\"}}]}\n",
            b"data: {\"choices\":[{\"delta\":{\"content\":\"Next round ready?\\nSure, let us go.\\nYes, queue up.\"}}]}\n",
            b"data: {\"choices\":[],\"usage\":{\"prompt_tokens\":200,\"completion_tokens\":50,\"prompt_tokens_details\":{\"cached_tokens\":32}}}\n",
            b"data: [DONE]\n",
            b"data: {\"choices\":[{\"delta\":{\"content\":\"TRAILING_IGNORED\"}}]}\n",
            b"data: {broken_after_done\n",
        ];
        write_sse_chunks(stream, chunks);
        false
    });

    let key = ApiKey::new(PIN_KEY).unwrap();
    let client = make_client(
        server.base_url(),
        KeySource::Static(key),
        ClientTimeouts::default(),
        extra_with_four_reserved_and_one_normal(),
    );
    let req = sample_reply_req();
    let mut deltas = Vec::new();
    let out = client
        .suggest(
            &req,
            &mut |acc| deltas.push(acc.to_string()),
            &CancelToken::new(),
        )
        .expect("suggest should succeed");

    let expected_raw =
        "\u{25b6} Ready for the next round?\nNext round ready?\nSure, let us go.\nYes, queue up.";
    assert_eq!(
        out,
        ReplyOutput {
            raw: expected_raw.to_string(),
            parsed: Some(ReplySet {
                target_text: "Ready for the next round?".to_string(),
                target_gloss: Some("Next round ready?".to_string()),
                replies: vec![ReplyPair {
                    text: "Sure, let us go.".to_string(),
                    gloss: Some("Yes, queue up.".to_string()),
                }],
            }),
            usage: Usage {
                model: "pin-reply-model".to_string(),
                input_tokens: 200,
                cached_input_tokens: 32,
                output_tokens: 50,
            },
        }
    );
    assert_eq!(
        deltas,
        vec![
            "\u{25b6} Ready for the next round?\n".to_string(),
            expected_raw.to_string(),
        ]
    );

    let reqs = server.requests();
    assert_eq!(reqs.len(), 1);
    assert_common_request_headers(&reqs[0], PIN_KEY);
    assert_eq!(
        reqs[0].body_json(),
        json!({
            "model": "pin-reply-model",
            "messages": [
                { "role": "system", "content": reply_system_prompt(Some(Lang::En), Lang::Ko) },
                { "role": "user", "content": "Transcript (oldest first):\n- That match was close.\n- Ready for the next round?" },
            ],
            "stream": true,
            "stream_options": { "include_usage": true },
            "temperature": 0.2,
        })
    );

    assert_eq!(
        take_thread_logs(),
        vec![log_entry(
            Level::Debug,
            "reply model=pin-reply-model lines=2 out_chars=77 parsed=true latency_ms=<MS> tokens=200/50"
        )]
    );
}

#[test]
fn pin_client_p2_summarize_sse_ok() {
    clear_thread_logs();
    let server = MockServer::spawn(1, |_req, stream, _| {
        let chunks: &[&[u8]] = &[
            b": heartbeat\n\n",
            b"data:{\"choices\":[{\"delta\":{\"content\":\"# Overview\\n\"}}]}\n",
            b"data:\n",
            b"data:   \n",
            b"data: {\"choices\":[{\"delta\":{\"content\":\"\"}}]}\n",
            b"data: {\"choices\":[{\"delta\":{\"content\":\"Shipped cleanly.\"}}]}\n",
            b"data: {\"choices\":[],\"usage\":{\"prompt_tokens\":210,\"completion_tokens\":60,\"prompt_tokens_details\":{\"cached_tokens\":40}}}\n",
            b"data: [DONE]\n",
            b"data: {\"choices\":[{\"delta\":{\"content\":\"TRAILING_IGNORED\"}}]}\n",
            b"data: {broken_after_done\n",
        ];
        write_sse_chunks(stream, chunks);
        false
    });

    let key = ApiKey::new(PIN_KEY).unwrap();
    let client = make_client(
        server.base_url(),
        KeySource::Static(key),
        ClientTimeouts::default(),
        extra_with_four_reserved_and_one_normal(),
    );
    let req = sample_summary_req();
    let mut deltas = Vec::new();
    let out = client
        .summarize(
            &req,
            &mut |acc| deltas.push(acc.to_string()),
            &CancelToken::new(),
        )
        .expect("summarize should succeed");

    assert_eq!(
        out,
        SummaryOutput {
            markdown: "## Overview\nShipped cleanly.".to_string(),
            usage: Usage {
                model: "pin-notes-model".to_string(),
                input_tokens: 210,
                cached_input_tokens: 40,
                output_tokens: 60,
            },
        }
    );
    assert_eq!(
        deltas,
        vec![
            "# Overview\n".to_string(),
            "# Overview\nShipped cleanly.".to_string(),
        ]
    );

    let reqs = server.requests();
    assert_eq!(reqs.len(), 1);
    assert_common_request_headers(&reqs[0], PIN_KEY);
    assert_eq!(
        reqs[0].body_json(),
        json!({
            "model": "pin-notes-model",
            "messages": [
                { "role": "system", "content": summary_system_prompt(Lang::En) },
                { "role": "user", "content": "Title: Sprint Review\nNote: The transcript was truncated to fit the length limit; earlier lines were omitted and are covered only by the key points below.\n\nKey points so far:\n- Ship on Monday.\n\nTranscript (oldest first):\n- Me: All tests pass.\n- Them: Let us release." },
            ],
            "stream": true,
            "stream_options": { "include_usage": true },
            "temperature": 0.2,
        })
    );

    assert_eq!(
        take_thread_logs(),
        vec![log_entry(
            Level::Debug,
            "summary model=pin-notes-model keynotes=1 lines=2 truncated=true out_chars=28 latency_ms=<MS> tokens=210/60"
        )]
    );
}

// ---------------------------------------------------------------------------
// P-3: B — 200 OK on first attempt
// ---------------------------------------------------------------------------

#[test]
fn pin_client_p3_brief_first_attempt_ok() {
    clear_thread_logs();
    let server = MockServer::spawn(1, |_req, stream, _| {
        let resp = json!({
            "choices": [{ "message": { "content": valid_brief_content() } }],
            "usage": {
                "prompt_tokens": 180,
                "completion_tokens": 45,
                "prompt_tokens_details": { "cached_tokens": 20 }
            }
        });
        write_json_response(stream, "200 OK", &[], &resp.to_string());
        false
    });

    let key = ApiKey::new(PIN_KEY).unwrap();
    let client = make_client(
        server.base_url(),
        KeySource::Static(key),
        ClientTimeouts::default(),
        extra_with_four_reserved_and_one_normal(),
    );
    let req = sample_brief_req();
    let out = client.brief(&req).expect("brief should succeed");
    assert_eq!(out, expected_valid_brief_output());

    let reqs = server.requests();
    assert_eq!(reqs.len(), 1);
    assert_common_request_headers(&reqs[0], PIN_KEY);
    assert_eq!(
        reqs[0].body_json(),
        json!({
            "model": "pin-notes-model",
            "messages": [
                { "role": "system", "content": brief_system_prompt(Lang::En) },
                { "role": "user", "content": "Title: Release Sync\n\nSummary:\n## Overview\nRelease on Monday.\n\nKey points:\n- Release on Monday.\n\nTranscript (oldest first):\n- Me: I will draft the notes." },
            ],
            "temperature": 0.2,
        })
    );

    assert_eq!(
        take_thread_logs(),
        vec![log_entry(
            Level::Debug,
            "brief model=pin-notes-model attempt=1 decisions=1 actions=2 questions=1 latency_ms=<MS> tokens=180/45"
        )]
    );
}

// ---------------------------------------------------------------------------
// P-4: All 6 calls — MissingKey, 0 requests, 0 logs
// ---------------------------------------------------------------------------

#[test]
fn pin_client_p4_missing_key_translate() {
    clear_thread_logs();
    let server = MockServer::spawn(1, |_req, _stream, _| false);
    let client = make_client(
        server.base_url(),
        KeySource::Missing,
        ClientTimeouts::default(),
        BTreeMap::new(),
    );
    let res = client.translate(&sample_translate_req(), &CancelToken::new());
    assert_eq!(res, Err(LlmError::MissingKey));
    assert!(server.requests().is_empty());
    assert!(take_thread_logs().is_empty());
}

#[test]
fn pin_client_p4_missing_key_compose() {
    clear_thread_logs();
    let server = MockServer::spawn(1, |_req, _stream, _| false);
    let client = make_client(
        server.base_url(),
        KeySource::Missing,
        ClientTimeouts::default(),
        BTreeMap::new(),
    );
    let res = client.compose(&sample_compose_req(), &CancelToken::new());
    assert_eq!(res, Err(LlmError::MissingKey));
    assert!(server.requests().is_empty());
    assert!(take_thread_logs().is_empty());
}

#[test]
fn pin_client_p4_missing_key_suggest() {
    clear_thread_logs();
    let server = MockServer::spawn(1, |_req, _stream, _| false);
    let client = make_client(
        server.base_url(),
        KeySource::Missing,
        ClientTimeouts::default(),
        BTreeMap::new(),
    );
    let res = client.suggest(&sample_reply_req(), &mut |_| {}, &CancelToken::new());
    assert_eq!(res, Err(LlmError::MissingKey));
    assert!(server.requests().is_empty());
    assert!(take_thread_logs().is_empty());
}

#[test]
fn pin_client_p4_missing_key_keynotes() {
    clear_thread_logs();
    let server = MockServer::spawn(1, |_req, _stream, _| false);
    let client = make_client(
        server.base_url(),
        KeySource::Missing,
        ClientTimeouts::default(),
        BTreeMap::new(),
    );
    let res = client.keynotes(&sample_keynote_req(), &CancelToken::new());
    assert_eq!(res, Err(LlmError::MissingKey));
    assert!(server.requests().is_empty());
    assert!(take_thread_logs().is_empty());
}

#[test]
fn pin_client_p4_missing_key_summarize() {
    clear_thread_logs();
    let server = MockServer::spawn(1, |_req, _stream, _| false);
    let client = make_client(
        server.base_url(),
        KeySource::Missing,
        ClientTimeouts::default(),
        BTreeMap::new(),
    );
    let res = client.summarize(&sample_summary_req(), &mut |_| {}, &CancelToken::new());
    assert_eq!(res, Err(LlmError::MissingKey));
    assert!(server.requests().is_empty());
    assert!(take_thread_logs().is_empty());
}

#[test]
fn pin_client_p4_missing_key_brief() {
    clear_thread_logs();
    let server = MockServer::spawn(1, |_req, _stream, _| false);
    let client = make_client(
        server.base_url(),
        KeySource::Missing,
        ClientTimeouts::default(),
        BTreeMap::new(),
    );
    let res = client.brief(&sample_brief_req());
    assert_eq!(res, Err(LlmError::MissingKey));
    assert!(server.requests().is_empty());
    assert!(take_thread_logs().is_empty());
}

// ---------------------------------------------------------------------------
// P-5: T, C, S, K, M — Pre-cancelled token -> Cancelled, 0 requests
// ---------------------------------------------------------------------------

fn cancelled_token() -> CancelToken {
    let token = CancelToken::new();
    token.cancel();
    token
}

#[test]
fn pin_client_p5_precancelled_translate() {
    clear_thread_logs();
    let server = MockServer::spawn(1, |_req, _stream, _| false);
    let client = make_keyed_client(server.base_url());
    let res = client.translate(&sample_translate_req(), &cancelled_token());
    assert_eq!(res, Err(LlmError::Cancelled));
    assert!(server.requests().is_empty());
    assert!(take_thread_logs().is_empty());
}

#[test]
fn pin_client_p5_precancelled_compose() {
    clear_thread_logs();
    let server = MockServer::spawn(1, |_req, _stream, _| false);
    let client = make_keyed_client(server.base_url());
    let res = client.compose(&sample_compose_req(), &cancelled_token());
    assert_eq!(res, Err(LlmError::Cancelled));
    assert!(server.requests().is_empty());
    assert!(take_thread_logs().is_empty());
}

#[test]
fn pin_client_p5_precancelled_suggest() {
    clear_thread_logs();
    let server = MockServer::spawn(1, |_req, _stream, _| false);
    let client = make_keyed_client(server.base_url());
    let res = client.suggest(&sample_reply_req(), &mut |_| {}, &cancelled_token());
    assert_eq!(res, Err(LlmError::Cancelled));
    assert!(server.requests().is_empty());
    assert!(take_thread_logs().is_empty());
}

#[test]
fn pin_client_p5_precancelled_keynotes() {
    clear_thread_logs();
    let server = MockServer::spawn(1, |_req, _stream, _| false);
    let client = make_keyed_client(server.base_url());
    let res = client.keynotes(&sample_keynote_req(), &cancelled_token());
    assert_eq!(res, Err(LlmError::Cancelled));
    assert!(server.requests().is_empty());
    assert!(take_thread_logs().is_empty());
}

#[test]
fn pin_client_p5_precancelled_summarize() {
    clear_thread_logs();
    let server = MockServer::spawn(1, |_req, _stream, _| false);
    let client = make_keyed_client(server.base_url());
    let res = client.summarize(&sample_summary_req(), &mut |_| {}, &cancelled_token());
    assert_eq!(res, Err(LlmError::Cancelled));
    assert!(server.requests().is_empty());
    assert!(take_thread_logs().is_empty());
}

// ---------------------------------------------------------------------------
// P-6: T, C, S, K, M — MissingKey + pre-cancelled -> MissingKey wins (C-4)
// ---------------------------------------------------------------------------

#[test]
fn pin_client_p6_missing_key_before_cancel_translate() {
    clear_thread_logs();
    let client = make_client(
        "http://127.0.0.1:1/v1",
        KeySource::Missing,
        ClientTimeouts::default(),
        BTreeMap::new(),
    );
    let res = client.translate(&sample_translate_req(), &cancelled_token());
    assert_eq!(res, Err(LlmError::MissingKey));
    assert!(take_thread_logs().is_empty());
}

#[test]
fn pin_client_p6_missing_key_before_cancel_compose() {
    clear_thread_logs();
    let client = make_client(
        "http://127.0.0.1:1/v1",
        KeySource::Missing,
        ClientTimeouts::default(),
        BTreeMap::new(),
    );
    let res = client.compose(&sample_compose_req(), &cancelled_token());
    assert_eq!(res, Err(LlmError::MissingKey));
    assert!(take_thread_logs().is_empty());
}

#[test]
fn pin_client_p6_missing_key_before_cancel_suggest() {
    clear_thread_logs();
    let client = make_client(
        "http://127.0.0.1:1/v1",
        KeySource::Missing,
        ClientTimeouts::default(),
        BTreeMap::new(),
    );
    let res = client.suggest(&sample_reply_req(), &mut |_| {}, &cancelled_token());
    assert_eq!(res, Err(LlmError::MissingKey));
    assert!(take_thread_logs().is_empty());
}

#[test]
fn pin_client_p6_missing_key_before_cancel_keynotes() {
    clear_thread_logs();
    let client = make_client(
        "http://127.0.0.1:1/v1",
        KeySource::Missing,
        ClientTimeouts::default(),
        BTreeMap::new(),
    );
    let res = client.keynotes(&sample_keynote_req(), &cancelled_token());
    assert_eq!(res, Err(LlmError::MissingKey));
    assert!(take_thread_logs().is_empty());
}

#[test]
fn pin_client_p6_missing_key_before_cancel_summarize() {
    clear_thread_logs();
    let client = make_client(
        "http://127.0.0.1:1/v1",
        KeySource::Missing,
        ClientTimeouts::default(),
        BTreeMap::new(),
    );
    let res = client.summarize(&sample_summary_req(), &mut |_| {}, &cancelled_token());
    assert_eq!(res, Err(LlmError::MissingKey));
    assert!(take_thread_logs().is_empty());
}

// ---------------------------------------------------------------------------
// P-7: All 6 calls — 429 with Retry-After: 2
// ---------------------------------------------------------------------------

fn spawn_429_server() -> MockServer {
    MockServer::spawn(1, |_req, stream, _| {
        write_json_response(
            stream,
            "429 Too Many Requests",
            &[("Retry-After", "2")],
            r#"{"error":{"message":"slow down"}}"#,
        );
        false
    })
}

fn expected_429_logs() -> Vec<LogEntry> {
    vec![log_entry(
        Level::Warn,
        "LLM API rate limited (HTTP 429, retry_after_ms=Some(2000))",
    )]
}

#[test]
fn pin_client_p7_rate_limited_translate() {
    clear_thread_logs();
    let server = spawn_429_server();
    let client = make_keyed_client(server.base_url());
    let res = client.translate(&sample_translate_req(), &CancelToken::new());
    assert_eq!(
        res,
        Err(LlmError::RateLimited {
            retry_after_ms: Some(2_000)
        })
    );
    assert_eq!(server.requests().len(), 1);
    assert_eq!(take_thread_logs(), expected_429_logs());
}

#[test]
fn pin_client_p7_rate_limited_compose() {
    clear_thread_logs();
    let server = spawn_429_server();
    let client = make_keyed_client(server.base_url());
    let res = client.compose(&sample_compose_req(), &CancelToken::new());
    assert_eq!(
        res,
        Err(LlmError::RateLimited {
            retry_after_ms: Some(2_000)
        })
    );
    assert_eq!(server.requests().len(), 1);
    assert_eq!(take_thread_logs(), expected_429_logs());
}

#[test]
fn pin_client_p7_rate_limited_suggest() {
    clear_thread_logs();
    let server = spawn_429_server();
    let client = make_keyed_client(server.base_url());
    let res = client.suggest(&sample_reply_req(), &mut |_| {}, &CancelToken::new());
    assert_eq!(
        res,
        Err(LlmError::RateLimited {
            retry_after_ms: Some(2_000)
        })
    );
    assert_eq!(server.requests().len(), 1);
    assert_eq!(take_thread_logs(), expected_429_logs());
}

#[test]
fn pin_client_p7_rate_limited_keynotes() {
    clear_thread_logs();
    let server = spawn_429_server();
    let client = make_keyed_client(server.base_url());
    let res = client.keynotes(&sample_keynote_req(), &CancelToken::new());
    assert_eq!(
        res,
        Err(LlmError::RateLimited {
            retry_after_ms: Some(2_000)
        })
    );
    assert_eq!(server.requests().len(), 1);
    assert_eq!(take_thread_logs(), expected_429_logs());
}

#[test]
fn pin_client_p7_rate_limited_summarize() {
    clear_thread_logs();
    let server = spawn_429_server();
    let client = make_keyed_client(server.base_url());
    let res = client.summarize(&sample_summary_req(), &mut |_| {}, &CancelToken::new());
    assert_eq!(
        res,
        Err(LlmError::RateLimited {
            retry_after_ms: Some(2_000)
        })
    );
    assert_eq!(server.requests().len(), 1);
    assert_eq!(take_thread_logs(), expected_429_logs());
}

#[test]
fn pin_client_p7_rate_limited_brief() {
    clear_thread_logs();
    let server = spawn_429_server();
    let client = make_keyed_client(server.base_url());
    let res = client.brief(&sample_brief_req());
    assert_eq!(
        res,
        Err(LlmError::RateLimited {
            retry_after_ms: Some(2_000)
        })
    );
    assert_eq!(server.requests().len(), 1);
    assert_eq!(take_thread_logs(), expected_429_logs());
}

// ---------------------------------------------------------------------------
// P-8: All 6 calls — 500 with test key in body -> redacted Api error + warn log
// ---------------------------------------------------------------------------

fn spawn_500_with_key_server() -> MockServer {
    MockServer::spawn(1, |_req, stream, _| {
        let body = format!("  upstream failure for key {PIN_KEY} and Bearer {PIN_KEY}  ");
        write_json_response(stream, "500 Internal Server Error", &[], &body);
        false
    })
}

fn expected_500_err() -> LlmError {
    LlmError::Api {
        status: 500,
        message: "upstream failure for key [REDACTED] and Bearer [REDACTED]]".to_string(),
    }
}

fn expected_500_logs() -> Vec<LogEntry> {
    vec![log_entry(Level::Warn, "LLM API returned HTTP 500")]
}

#[test]
fn pin_client_p8_http_500_redacted_translate() {
    clear_thread_logs();
    let server = spawn_500_with_key_server();
    let client = make_keyed_client(server.base_url());
    let res = client.translate(&sample_translate_req(), &CancelToken::new());
    assert_eq!(res, Err(expected_500_err()));
    assert_eq!(take_thread_logs(), expected_500_logs());
}

#[test]
fn pin_client_p8_http_500_redacted_compose() {
    clear_thread_logs();
    let server = spawn_500_with_key_server();
    let client = make_keyed_client(server.base_url());
    let res = client.compose(&sample_compose_req(), &CancelToken::new());
    assert_eq!(res, Err(expected_500_err()));
    assert_eq!(take_thread_logs(), expected_500_logs());
}

#[test]
fn pin_client_p8_http_500_redacted_suggest() {
    clear_thread_logs();
    let server = spawn_500_with_key_server();
    let client = make_keyed_client(server.base_url());
    let res = client.suggest(&sample_reply_req(), &mut |_| {}, &CancelToken::new());
    assert_eq!(res, Err(expected_500_err()));
    assert_eq!(take_thread_logs(), expected_500_logs());
}

#[test]
fn pin_client_p8_http_500_redacted_keynotes() {
    clear_thread_logs();
    let server = spawn_500_with_key_server();
    let client = make_keyed_client(server.base_url());
    let res = client.keynotes(&sample_keynote_req(), &CancelToken::new());
    assert_eq!(res, Err(expected_500_err()));
    assert_eq!(take_thread_logs(), expected_500_logs());
}

#[test]
fn pin_client_p8_http_500_redacted_summarize() {
    clear_thread_logs();
    let server = spawn_500_with_key_server();
    let client = make_keyed_client(server.base_url());
    let res = client.summarize(&sample_summary_req(), &mut |_| {}, &CancelToken::new());
    assert_eq!(res, Err(expected_500_err()));
    assert_eq!(take_thread_logs(), expected_500_logs());
}

#[test]
fn pin_client_p8_http_500_redacted_brief() {
    clear_thread_logs();
    let server = spawn_500_with_key_server();
    let client = make_keyed_client(server.base_url());
    let res = client.brief(&sample_brief_req());
    assert_eq!(res, Err(expected_500_err()));
    assert_eq!(take_thread_logs(), expected_500_logs());
}

// ---------------------------------------------------------------------------
// P-9: T, C, K — 200 OK with broken JSON
// ---------------------------------------------------------------------------

fn spawn_200_body_server(body: &'static str) -> MockServer {
    MockServer::spawn(1, move |_req, stream, _| {
        write_json_response(stream, "200 OK", &[], body);
        false
    })
}

#[test]
fn pin_client_p9_broken_json_translate() {
    clear_thread_logs();
    let server = spawn_200_body_server("{broken");
    let client = make_keyed_client(server.base_url());
    let res = client.translate(&sample_translate_req(), &CancelToken::new());
    assert_eq!(
        res,
        Err(LlmError::BadResponse(
            "invalid translation JSON: key must be a string at line 1 column 2".to_string()
        ))
    );
    assert_eq!(
        take_thread_logs(),
        vec![log_entry(
            Level::Warn,
            "translate id=42 failed to parse JSON response"
        )]
    );
}

#[test]
fn pin_client_p9_broken_json_compose() {
    clear_thread_logs();
    let server = spawn_200_body_server("{broken");
    let client = make_keyed_client(server.base_url());
    let res = client.compose(&sample_compose_req(), &CancelToken::new());
    assert_eq!(
        res,
        Err(LlmError::BadResponse(
            "invalid compose JSON: key must be a string at line 1 column 2".to_string()
        ))
    );
    assert_eq!(
        take_thread_logs(),
        vec![log_entry(
            Level::Warn,
            "compose failed to parse JSON response"
        )]
    );
}

#[test]
fn pin_client_p9_broken_json_keynotes() {
    clear_thread_logs();
    let server = spawn_200_body_server("{broken");
    let client = make_keyed_client(server.base_url());
    let res = client.keynotes(&sample_keynote_req(), &CancelToken::new());
    assert_eq!(
        res,
        Err(LlmError::BadResponse(
            "invalid keynotes JSON: key must be a string at line 1 column 2".to_string()
        ))
    );
    assert_eq!(
        take_thread_logs(),
        vec![log_entry(
            Level::Warn,
            "keynotes failed to parse JSON response"
        )]
    );
}

// ---------------------------------------------------------------------------
// P-10: T, C, K — 200 OK with empty choices and missing content
// ---------------------------------------------------------------------------

#[test]
fn pin_client_p10_empty_choices_translate() {
    clear_thread_logs();
    let server = spawn_200_body_server(r#"{"choices":[]}"#);
    let client = make_keyed_client(server.base_url());
    let res = client.translate(&sample_translate_req(), &CancelToken::new());
    assert_eq!(
        res,
        Err(LlmError::BadResponse(
            "missing choices[0].message.content".to_string()
        ))
    );
    assert_eq!(
        take_thread_logs(),
        vec![log_entry(
            Level::Warn,
            "translate id=42 missing choices[0].message.content"
        )]
    );
}

#[test]
fn pin_client_p10_missing_content_translate() {
    clear_thread_logs();
    let server = spawn_200_body_server(r#"{"choices":[{"message":{}}]}"#);
    let client = make_keyed_client(server.base_url());
    let res = client.translate(&sample_translate_req(), &CancelToken::new());
    assert_eq!(
        res,
        Err(LlmError::BadResponse(
            "missing choices[0].message.content".to_string()
        ))
    );
    assert_eq!(
        take_thread_logs(),
        vec![log_entry(
            Level::Warn,
            "translate id=42 missing choices[0].message.content"
        )]
    );
}

#[test]
fn pin_client_p10_empty_choices_compose() {
    clear_thread_logs();
    let server = spawn_200_body_server(r#"{"choices":[]}"#);
    let client = make_keyed_client(server.base_url());
    let res = client.compose(&sample_compose_req(), &CancelToken::new());
    assert_eq!(
        res,
        Err(LlmError::BadResponse(
            "missing choices[0].message.content".to_string()
        ))
    );
    assert_eq!(
        take_thread_logs(),
        vec![log_entry(
            Level::Warn,
            "compose missing choices[0].message.content"
        )]
    );
}

#[test]
fn pin_client_p10_missing_content_compose() {
    clear_thread_logs();
    let server = spawn_200_body_server(r#"{"choices":[{"message":{}}]}"#);
    let client = make_keyed_client(server.base_url());
    let res = client.compose(&sample_compose_req(), &CancelToken::new());
    assert_eq!(
        res,
        Err(LlmError::BadResponse(
            "missing choices[0].message.content".to_string()
        ))
    );
    assert_eq!(
        take_thread_logs(),
        vec![log_entry(
            Level::Warn,
            "compose missing choices[0].message.content"
        )]
    );
}

#[test]
fn pin_client_p10_empty_choices_keynotes() {
    clear_thread_logs();
    let server = spawn_200_body_server(r#"{"choices":[]}"#);
    let client = make_keyed_client(server.base_url());
    let res = client.keynotes(&sample_keynote_req(), &CancelToken::new());
    assert_eq!(
        res,
        Err(LlmError::BadResponse(
            "missing choices[0].message.content".to_string()
        ))
    );
    assert_eq!(
        take_thread_logs(),
        vec![log_entry(
            Level::Warn,
            "keynotes missing choices[0].message.content"
        )]
    );
}

#[test]
fn pin_client_p10_missing_content_keynotes() {
    clear_thread_logs();
    let server = spawn_200_body_server(r#"{"choices":[{"message":{}}]}"#);
    let client = make_keyed_client(server.base_url());
    let res = client.keynotes(&sample_keynote_req(), &CancelToken::new());
    assert_eq!(
        res,
        Err(LlmError::BadResponse(
            "missing choices[0].message.content".to_string()
        ))
    );
    assert_eq!(
        take_thread_logs(),
        vec![log_entry(
            Level::Warn,
            "keynotes missing choices[0].message.content"
        )]
    );
}

// ---------------------------------------------------------------------------
// P-11: S, M — Broken SSE chunk mid-stream
// ---------------------------------------------------------------------------

fn spawn_broken_mid_sse_server() -> MockServer {
    MockServer::spawn(1, |_req, stream, _| {
        let chunks: &[&[u8]] = &[
            b"data: {\"choices\":[{\"delta\":{\"content\":\"Part1 \"}}]}\n\n",
            b"data: {\"choices\":[{\"delta\":{\"content\":\"Part2\"}}]}\n\n",
            b"data: {broken_chunk\n\n",
        ];
        write_sse_chunks(stream, chunks);
        false
    })
}

#[test]
fn pin_client_p11_broken_sse_mid_stream_suggest() {
    clear_thread_logs();
    let server = spawn_broken_mid_sse_server();
    let client = make_keyed_client(server.base_url());
    let mut deltas = Vec::new();
    let res = client.suggest(
        &sample_reply_req(),
        &mut |acc| deltas.push(acc.to_string()),
        &CancelToken::new(),
    );
    assert_eq!(
        res,
        Err(LlmError::BadResponse(
            "invalid SSE chunk JSON: key must be a string at line 1 column 2".to_string()
        ))
    );
    assert_eq!(
        deltas,
        vec!["Part1 ".to_string(), "Part1 Part2".to_string()]
    );
    assert_eq!(
        take_thread_logs(),
        vec![log_entry(
            Level::Warn,
            "reply stream failed to parse SSE JSON chunk"
        )]
    );
}

#[test]
fn pin_client_p11_broken_sse_mid_stream_summarize() {
    clear_thread_logs();
    let server = spawn_broken_mid_sse_server();
    let client = make_keyed_client(server.base_url());
    let mut deltas = Vec::new();
    let res = client.summarize(
        &sample_summary_req(),
        &mut |acc| deltas.push(acc.to_string()),
        &CancelToken::new(),
    );
    assert_eq!(
        res,
        Err(LlmError::BadResponse(
            "invalid SSE chunk JSON: key must be a string at line 1 column 2".to_string()
        ))
    );
    assert_eq!(
        deltas,
        vec!["Part1 ".to_string(), "Part1 Part2".to_string()]
    );
    assert_eq!(
        take_thread_logs(),
        vec![log_entry(
            Level::Warn,
            "summary stream failed to parse SSE JSON chunk"
        )]
    );
}

// ---------------------------------------------------------------------------
// P-12: M — Valid SSE stream with empty content -> empty summary error
// ---------------------------------------------------------------------------

#[test]
fn pin_client_p12_empty_sse_summarize() {
    clear_thread_logs();
    let server = MockServer::spawn(1, |_req, stream, _| {
        let chunks: &[&[u8]] = &[
            b"data: {\"choices\":[{\"delta\":{\"content\":\"\"}}]}\n\n",
            b"data: [DONE]\n\n",
        ];
        write_sse_chunks(stream, chunks);
        false
    });

    let client = make_keyed_client(server.base_url());
    let mut deltas = Vec::new();
    let res = client.summarize(
        &sample_summary_req(),
        &mut |acc| deltas.push(acc.to_string()),
        &CancelToken::new(),
    );
    assert_eq!(
        res,
        Err(LlmError::BadResponse("empty summary response".to_string()))
    );
    assert!(deltas.is_empty());
    assert!(take_thread_logs().is_empty());
}

// ---------------------------------------------------------------------------
// P-13: B — 3 first-attempt failures x {second succeeds, same failure} = 6 cases
// ---------------------------------------------------------------------------

fn expected_brief_retry_body() -> Value {
    json!({
        "model": "pin-notes-model",
        "messages": [
            { "role": "system", "content": brief_system_prompt(Lang::En) },
            { "role": "user", "content": "Title: Release Sync\n\nSummary:\n## Overview\nRelease on Monday.\n\nKey points:\n- Release on Monday.\n\nTranscript (oldest first):\n- Me: I will draft the notes." },
            { "role": "user", "content": "Your previous response was not valid JSON matching the required schema. Return ONLY the single valid JSON object with keys decisions, actions, and questions." },
        ],
    })
}

fn spawn_two_response_server(first_body: String, second_body: String) -> MockServer {
    let attempt = Arc::new(AtomicUsize::new(0));
    MockServer::spawn(2, move |_req, stream, _| {
        let n = attempt.fetch_add(1, Ordering::SeqCst);
        let body = if n == 0 { &first_body } else { &second_body };
        write_json_response(stream, "200 OK", &[], body);
        false
    })
}

fn ok_brief_envelope() -> String {
    json!({
        "choices": [{ "message": { "content": valid_brief_content() } }],
        "usage": { "prompt_tokens": 180, "completion_tokens": 45 }
    })
    .to_string()
}

#[test]
fn pin_client_p13_brief_broken_envelope_then_ok() {
    clear_thread_logs();
    let server = spawn_two_response_server("{broken".to_string(), ok_brief_envelope());
    let client = make_keyed_client(server.base_url());
    let out = client
        .brief(&sample_brief_req())
        .expect("second attempt should succeed");
    assert_eq!(out, expected_valid_brief_output());

    let reqs = server.requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[1].body_json(), expected_brief_retry_body());
    assert_eq!(
        take_thread_logs(),
        vec![
            log_entry(
                Level::Warn,
                "brief failed to parse chat completion JSON envelope"
            ),
            log_entry(
                Level::Warn,
                "brief attempt 1 returned invalid envelope; retrying once: bad LLM response: invalid brief API response JSON"
            ),
            log_entry(
                Level::Debug,
                "brief model=pin-notes-model attempt=2 decisions=1 actions=2 questions=1 latency_ms=<MS> tokens=180/45"
            ),
        ]
    );
}

#[test]
fn pin_client_p13_brief_broken_envelope_then_fail() {
    clear_thread_logs();
    let server = spawn_two_response_server("{broken".to_string(), "{still_broken".to_string());
    let client = make_keyed_client(server.base_url());
    let res = client.brief(&sample_brief_req());
    assert_eq!(
        res,
        Err(LlmError::BadResponse(
            "invalid brief API response JSON".to_string()
        ))
    );

    let reqs = server.requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[1].body_json(), expected_brief_retry_body());
    assert_eq!(
        take_thread_logs(),
        vec![
            log_entry(
                Level::Warn,
                "brief failed to parse chat completion JSON envelope"
            ),
            log_entry(
                Level::Warn,
                "brief attempt 1 returned invalid envelope; retrying once: bad LLM response: invalid brief API response JSON"
            ),
            log_entry(
                Level::Warn,
                "brief failed to parse chat completion JSON envelope"
            ),
        ]
    );
}

#[test]
fn pin_client_p13_brief_missing_content_then_ok() {
    clear_thread_logs();
    let missing = r#"{"choices":[{"message":{}}]}"#.to_string();
    let server = spawn_two_response_server(missing, ok_brief_envelope());
    let client = make_keyed_client(server.base_url());
    let out = client
        .brief(&sample_brief_req())
        .expect("second attempt should succeed");
    assert_eq!(out, expected_valid_brief_output());

    let reqs = server.requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[1].body_json(), expected_brief_retry_body());
    assert_eq!(
        take_thread_logs(),
        vec![
            log_entry(
                Level::Warn,
                "brief attempt 1 missing content; retrying once"
            ),
            log_entry(
                Level::Debug,
                "brief model=pin-notes-model attempt=2 decisions=1 actions=2 questions=1 latency_ms=<MS> tokens=180/45"
            ),
        ]
    );
}

#[test]
fn pin_client_p13_brief_missing_content_then_fail() {
    clear_thread_logs();
    let missing = r#"{"choices":[{"message":{}}]}"#.to_string();
    let server = spawn_two_response_server(missing.clone(), missing);
    let client = make_keyed_client(server.base_url());
    let res = client.brief(&sample_brief_req());
    assert_eq!(
        res,
        Err(LlmError::BadResponse(
            "missing choices[0].message.content".to_string()
        ))
    );

    let reqs = server.requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[1].body_json(), expected_brief_retry_body());
    assert_eq!(
        take_thread_logs(),
        vec![
            log_entry(
                Level::Warn,
                "brief attempt 1 missing content; retrying once"
            ),
            log_entry(
                Level::Warn,
                "brief missing choices[0].message.content after retry"
            ),
        ]
    );
}

#[test]
fn pin_client_p13_brief_malformed_json_then_ok() {
    clear_thread_logs();
    let malformed = json!({
        "choices": [{ "message": { "content": "not json at all" } }]
    })
    .to_string();
    let server = spawn_two_response_server(malformed, ok_brief_envelope());
    let client = make_keyed_client(server.base_url());
    let out = client
        .brief(&sample_brief_req())
        .expect("second attempt should succeed");
    assert_eq!(out, expected_valid_brief_output());

    let reqs = server.requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[1].body_json(), expected_brief_retry_body());
    assert_eq!(
        take_thread_logs(),
        vec![
            log_entry(
                Level::Warn,
                "brief attempt 1 returned malformed JSON; retrying once"
            ),
            log_entry(
                Level::Debug,
                "brief model=pin-notes-model attempt=2 decisions=1 actions=2 questions=1 latency_ms=<MS> tokens=180/45"
            ),
        ]
    );
}

#[test]
fn pin_client_p13_brief_malformed_json_then_fail() {
    clear_thread_logs();
    let malformed = json!({
        "choices": [{ "message": { "content": "not json at all" } }]
    })
    .to_string();
    let server = spawn_two_response_server(malformed.clone(), malformed);
    let client = make_keyed_client(server.base_url());
    let res = client.brief(&sample_brief_req());
    assert_eq!(
        res,
        Err(LlmError::BadResponse(
            "brief response missing JSON object".to_string()
        ))
    );

    let reqs = server.requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[1].body_json(), expected_brief_retry_body());
    assert_eq!(
        take_thread_logs(),
        vec![
            log_entry(
                Level::Warn,
                "brief attempt 1 returned malformed JSON; retrying once"
            ),
            log_entry(Level::Warn, "brief failed JSON parsing after retry"),
        ]
    );
}

// ---------------------------------------------------------------------------
// P-14: All 6 calls — per-call timeout field = 300ms, others = 10s, server 1.5s
// ---------------------------------------------------------------------------

fn spawn_delayed_ok_server(body: String) -> MockServer {
    MockServer::spawn_with_stop(1, move |_req, stream, _, stop_rx| {
        if stop_rx.recv_timeout(Duration::from_millis(1_500)).is_ok() {
            return false;
        }
        write_json_response(stream, "200 OK", &[], &body);
        false
    })
}

fn long_timeouts() -> ClientTimeouts {
    ClientTimeouts {
        connect: Duration::from_secs(10),
        translate: Duration::from_secs(10),
        reply: Duration::from_secs(10),
        keynotes: Duration::from_secs(10),
        summary: Duration::from_secs(10),
    }
}

#[test]
fn pin_client_p14_timeout_field_translate() {
    let body = json!({"choices":[{"message":{"content":"late"}}]}).to_string();
    let server = spawn_delayed_ok_server(body);
    let mut timeouts = long_timeouts();
    timeouts.translate = Duration::from_millis(300);
    let key = ApiKey::new(PIN_KEY).unwrap();
    let client = make_client(
        server.base_url(),
        KeySource::Static(key),
        timeouts,
        BTreeMap::new(),
    );
    let res = client.translate(&sample_translate_req(), &CancelToken::new());
    assert_eq!(res, Err(LlmError::Timeout));
}

#[test]
fn pin_client_p14_timeout_field_compose() {
    let body = json!({"choices":[{"message":{"content":"late"}}]}).to_string();
    let server = spawn_delayed_ok_server(body);
    let mut timeouts = long_timeouts();
    timeouts.translate = Duration::from_millis(300);
    let key = ApiKey::new(PIN_KEY).unwrap();
    let client = make_client(
        server.base_url(),
        KeySource::Static(key),
        timeouts,
        BTreeMap::new(),
    );
    let res = client.compose(&sample_compose_req(), &CancelToken::new());
    assert_eq!(res, Err(LlmError::Timeout));
}

#[test]
fn pin_client_p14_timeout_field_suggest() {
    let body = json!({"choices":[{"message":{"content":"late"}}]}).to_string();
    let server = spawn_delayed_ok_server(body);
    let mut timeouts = long_timeouts();
    timeouts.reply = Duration::from_millis(300);
    let key = ApiKey::new(PIN_KEY).unwrap();
    let client = make_client(
        server.base_url(),
        KeySource::Static(key),
        timeouts,
        BTreeMap::new(),
    );
    let res = client.suggest(&sample_reply_req(), &mut |_| {}, &CancelToken::new());
    assert_eq!(res, Err(LlmError::Timeout));
}

#[test]
fn pin_client_p14_timeout_field_keynotes() {
    let body = json!({"choices":[{"message":{"content":"- late"}}]}).to_string();
    let server = spawn_delayed_ok_server(body);
    let mut timeouts = long_timeouts();
    timeouts.keynotes = Duration::from_millis(300);
    let key = ApiKey::new(PIN_KEY).unwrap();
    let client = make_client(
        server.base_url(),
        KeySource::Static(key),
        timeouts,
        BTreeMap::new(),
    );
    let res = client.keynotes(&sample_keynote_req(), &CancelToken::new());
    assert_eq!(res, Err(LlmError::Timeout));
}

#[test]
fn pin_client_p14_timeout_field_summarize() {
    let body = json!({"choices":[{"message":{"content":"## Late"}}]}).to_string();
    let server = spawn_delayed_ok_server(body);
    let mut timeouts = long_timeouts();
    timeouts.summary = Duration::from_millis(300);
    let key = ApiKey::new(PIN_KEY).unwrap();
    let client = make_client(
        server.base_url(),
        KeySource::Static(key),
        timeouts,
        BTreeMap::new(),
    );
    let res = client.summarize(&sample_summary_req(), &mut |_| {}, &CancelToken::new());
    assert_eq!(res, Err(LlmError::Timeout));
}

#[test]
fn pin_client_p14_timeout_field_brief() {
    let server = spawn_delayed_ok_server(ok_brief_envelope());
    let mut timeouts = long_timeouts();
    timeouts.summary = Duration::from_millis(300);
    let key = ApiKey::new(PIN_KEY).unwrap();
    let client = make_client(
        server.base_url(),
        KeySource::Static(key),
        timeouts,
        BTreeMap::new(),
    );
    let res = client.brief(&sample_brief_req());
    assert_eq!(res, Err(LlmError::Timeout));
}
