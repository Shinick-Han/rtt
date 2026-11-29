//! Pin tests for `rtt_llm::catalog` public API (`docs/llm-plan.md` section 4.3, K-P1..K-P10).

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use rtt_core::{Lang, ModelInfo, ModelKind, ModelPurpose, Price, PriceTable, Provider};
use rtt_llm::catalog::{
    fetch_public_prices_from, list_models, probe_model, CatalogError, ModelCatalog,
};
use rtt_llm::ApiKey;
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
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        _ => "Error",
    };
    let resp = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

fn write_truncated_json(stream: &mut TcpStream, partial_body: &str, declared_len: usize) {
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {declared_len}\r\nConnection: close\r\n\r\n{partial_body}"
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Both);
}

fn write_sse(stream: &mut TcpStream, body: &str) {
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

fn closed_loopback_base_url() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local addr");
    drop(listener);
    format!("http://{addr}/v1")
}

#[test]
fn pin_catalog_k_p1_custom_list_models() {
    let key = ApiKey::new("sk-pin-custom-0001").expect("key");
    let srv = MockServer::spawn(|_req, stream, _| {
        write_json(
            stream,
            200,
            r#"{
              "data": [
                {"id": ""},
                {"id": "   "},
                {"id": "  custom-alpha  "},
                {"id": "custom-mini"},
                {"id": "custom-alpha-2026-01-01"},
                {"id": "whisper-local"},
                {"id": "text-embedding-local"}
              ]
            }"#,
        );
    });

    let cat = list_models(Provider::Custom, srv.base_url(), &key).expect("custom list");
    assert_eq!(
        cat,
        ModelCatalog {
            chat: vec![
                ModelInfo {
                    id: "custom-mini".to_string(),
                    kind: ModelKind::Chat,
                    price: None,
                    suggested: true,
                },
                ModelInfo {
                    id: "custom-alpha".to_string(),
                    kind: ModelKind::Chat,
                    price: None,
                    suggested: false,
                },
            ],
            speech: vec![ModelInfo {
                id: "whisper-local".to_string(),
                kind: ModelKind::Speech,
                price: None,
                suggested: false,
            }],
            other_count: 1,
        }
    );

    let reqs = srv.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].method, "GET");
    assert_eq!(reqs[0].path, "/v1/models");
    assert_eq!(
        reqs[0].headers.get("authorization").map(String::as_str),
        Some("Bearer sk-pin-custom-0001")
    );
    assert!(!reqs[0].headers.contains_key("x-api-key"));
    assert!(!reqs[0].headers.contains_key("anthropic-version"));
}

#[test]
fn pin_catalog_k_p2_gemini_list_models() {
    let key = ApiKey::new("sk-pin-gemini-0002").expect("key");
    let srv = MockServer::spawn(|_req, stream, _| {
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

    let cat = list_models(Provider::Gemini, srv.base_url(), &key).expect("gemini list");
    assert_eq!(
        cat,
        ModelCatalog {
            chat: vec![
                ModelInfo {
                    id: "gemini-2.5-flash-lite".to_string(),
                    kind: ModelKind::Chat,
                    price: None,
                    suggested: true,
                },
                ModelInfo {
                    id: "gemini-2.5-flash".to_string(),
                    kind: ModelKind::Chat,
                    price: None,
                    suggested: false,
                },
                ModelInfo {
                    id: "gemini-2.5-pro".to_string(),
                    kind: ModelKind::Chat,
                    price: None,
                    suggested: false,
                },
            ],
            speech: vec![ModelInfo {
                id: "gemini-2.0-flash-live-001".to_string(),
                kind: ModelKind::Speech,
                price: None,
                suggested: false,
            }],
            other_count: 1,
        }
    );

    let reqs = srv.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].method, "GET");
    assert_eq!(reqs[0].path, "/v1/models");
    assert_eq!(
        reqs[0].headers.get("authorization").map(String::as_str),
        Some("Bearer sk-pin-gemini-0002")
    );
}

#[test]
fn pin_catalog_k_p3_anthropic_list_models() {
    let key = ApiKey::new("sk-pin-anthropic-0003").expect("key");
    let srv = MockServer::spawn(|_req, stream, _| {
        write_json(
            stream,
            200,
            r#"{
              "data": [
                {"id": ""},
                {"id": "claude-sonnet-4-5"},
                {"id": "claude-sonnet-4-5-20250929"},
                {"id": "claude-haiku-4-5-20251001"}
              ]
            }"#,
        );
    });

    let cat = list_models(Provider::Anthropic, srv.base_url(), &key).expect("anthropic list");
    assert_eq!(
        cat,
        ModelCatalog {
            chat: vec![
                ModelInfo {
                    id: "claude-haiku-4-5-20251001".to_string(),
                    kind: ModelKind::Chat,
                    price: None,
                    suggested: true,
                },
                ModelInfo {
                    id: "claude-sonnet-4-5".to_string(),
                    kind: ModelKind::Chat,
                    price: None,
                    suggested: false,
                },
            ],
            speech: vec![],
            other_count: 0,
        }
    );

    let reqs = srv.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].method, "GET");
    assert_eq!(reqs[0].path, "/v1/models?limit=1000");
    assert_eq!(
        reqs[0].headers.get("x-api-key").map(String::as_str),
        Some("sk-pin-anthropic-0003")
    );
    assert_eq!(
        reqs[0].headers.get("anthropic-version").map(String::as_str),
        Some("2023-06-01")
    );
    assert!(!reqs[0].headers.contains_key("authorization"));
}

#[test]
fn pin_catalog_k_p4_openrouter_list_models() {
    let key = ApiKey::new("sk-pin-openrouter-0004").expect("key");
    let srv = MockServer::spawn(|req, stream, _| match req.path.as_str() {
        "/v1/key" => write_json(stream, 200, r#"{"data":{"label":"ok"}}"#),
        "/v1/models" => write_json(
            stream,
            200,
            r#"{
              "data": [
                {
                  "id": "openai/gpt-5.4-mini",
                  "architecture": {"output_modalities": ["text"]},
                  "pricing": {"prompt": "0.000001", "completion": "0.000004", "input_cache_read": "0.00000025"}
                },
                {
                  "id": "vendor/alpha-chat",
                  "architecture": {"output_modalities": ["text"]},
                  "pricing": {"prompt": "0.000002", "completion": "0.000008"}
                },
                {
                  "id": "vendor/audio-model",
                  "architecture": {"output_modalities": ["audio"]},
                  "pricing": {"prompt": "0", "completion": "0"}
                },
                {
                  "id": "vendor/image-gen",
                  "architecture": {"output_modalities": ["image"]},
                  "pricing": {"prompt": "0.000001", "completion": "0.000002"}
                }
              ]
            }"#,
        ),
        other => panic!("unexpected path: {other}"),
    });

    let cat = list_models(Provider::OpenRouter, srv.base_url(), &key).expect("openrouter list");
    assert_eq!(
        cat,
        ModelCatalog {
            chat: vec![
                ModelInfo {
                    id: "openai/gpt-5.4-mini".to_string(),
                    kind: ModelKind::Chat,
                    price: Some(Price {
                        input: 1.0,
                        cached_input: 0.25,
                        output: 4.0,
                    }),
                    suggested: true,
                },
                ModelInfo {
                    id: "vendor/alpha-chat".to_string(),
                    kind: ModelKind::Chat,
                    price: Some(Price {
                        input: 2.0,
                        cached_input: 2.0,
                        output: 8.0,
                    }),
                    suggested: false,
                },
            ],
            speech: vec![ModelInfo {
                id: "vendor/audio-model".to_string(),
                kind: ModelKind::Speech,
                price: Some(Price {
                    input: 0.0,
                    cached_input: 0.0,
                    output: 0.0,
                }),
                suggested: false,
            }],
            other_count: 1,
        }
    );

    let reqs = srv.requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].method, "GET");
    assert_eq!(reqs[0].path, "/v1/key");
    assert_eq!(
        reqs[0].headers.get("authorization").map(String::as_str),
        Some("Bearer sk-pin-openrouter-0004")
    );
    assert!(!reqs[0].headers.contains_key("x-api-key"));
    assert_eq!(reqs[1].method, "GET");
    assert_eq!(reqs[1].path, "/v1/models");
    assert_eq!(
        reqs[1].headers.get("authorization").map(String::as_str),
        Some("Bearer sk-pin-openrouter-0004")
    );
    assert!(!reqs[1].headers.contains_key("x-api-key"));
}

#[test]
fn pin_catalog_k_p5_http_status_errors_all_four_get_sites() {
    let key = ApiKey::new("sk-pin-secret-500-key").expect("key");
    let cases: [(u16, &str, CatalogError); 6] = [
        (
            401,
            r#"{"error":{"message":"invalid key"}}"#,
            CatalogError::BadKey,
        ),
        (
            403,
            r#"{"error":{"message":"forbidden"}}"#,
            CatalogError::Denied("This key cannot access this model.".to_string()),
        ),
        (
            404,
            r#"{"error":{"message":"not found"}}"#,
            CatalogError::NotFound("Model not found.".to_string()),
        ),
        (
            429,
            r#"{"error":{"message":"too many requests"}}"#,
            CatalogError::Limited("Check your rate limit or account balance.".to_string()),
        ),
        (
            500,
            r#"{"error":{"message":"upstream failure for sk-pin-secret-500-key"}}"#,
            CatalogError::Other("upstream failure for [REDACTED]".to_string()),
        ),
        (502, "", CatalogError::Other("HTTP 502 error".to_string())),
    ];

    for (status, body, expected) in cases {
        let body_owned = body.to_string();

        // 1. OpenAI-compatible GET /v1/models
        let b1 = body_owned.clone();
        let srv_custom = MockServer::spawn(move |_req, stream, _| {
            write_json(stream, status, &b1);
        });
        let err_custom = list_models(Provider::Custom, srv_custom.base_url(), &key).unwrap_err();
        assert_eq!(err_custom, expected);
        assert_eq!(srv_custom.requests().len(), 1);
        assert_eq!(srv_custom.requests()[0].path, "/v1/models");

        // 2. Anthropic GET /v1/models?limit=1000
        let b2 = body_owned.clone();
        let srv_anth = MockServer::spawn(move |_req, stream, _| {
            write_json(stream, status, &b2);
        });
        let err_anth = list_models(Provider::Anthropic, srv_anth.base_url(), &key).unwrap_err();
        assert_eq!(err_anth, expected);
        assert_eq!(srv_anth.requests().len(), 1);
        assert_eq!(srv_anth.requests()[0].path, "/v1/models?limit=1000");

        // 3. OpenRouter GET /v1/key failure (stops after 1 request)
        let b3 = body_owned.clone();
        let srv_or_key = MockServer::spawn(move |req, stream, _| {
            assert_eq!(req.path, "/v1/key");
            write_json(stream, status, &b3);
        });
        let err_or_key =
            list_models(Provider::OpenRouter, srv_or_key.base_url(), &key).unwrap_err();
        assert_eq!(err_or_key, expected);
        assert_eq!(srv_or_key.requests().len(), 1);
        assert_eq!(srv_or_key.requests()[0].path, "/v1/key");

        // 4. OpenRouter GET /v1/models failure (after /v1/key succeeds -> 2 requests)
        let b4 = body_owned.clone();
        let srv_or_models = MockServer::spawn(move |req, stream, _| match req.path.as_str() {
            "/v1/key" => write_json(stream, 200, r#"{"data":{"label":"ok"}}"#),
            "/v1/models" => write_json(stream, status, &b4),
            other => panic!("unexpected path: {other}"),
        });
        let err_or_models =
            list_models(Provider::OpenRouter, srv_or_models.base_url(), &key).unwrap_err();
        assert_eq!(err_or_models, expected);
        let reqs = srv_or_models.requests();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].path, "/v1/key");
        assert_eq!(reqs[1].path, "/v1/models");
    }
}

#[test]
fn pin_catalog_k_p6_malformed_json_all_three_lists() {
    let key = ApiKey::new("sk-pin-badjson-0006").expect("key");
    let expected = CatalogError::Other(
        "Could not read model list response: key must be a string at line 1 column 2".to_string(),
    );

    // 1. OpenAI-compatible
    let srv_custom = MockServer::spawn(|_req, stream, _| {
        write_json(stream, 200, "{not-json");
    });
    assert_eq!(
        list_models(Provider::Custom, srv_custom.base_url(), &key).unwrap_err(),
        expected
    );

    // 2. Anthropic
    let srv_anth = MockServer::spawn(|_req, stream, _| {
        write_json(stream, 200, "{not-json");
    });
    assert_eq!(
        list_models(Provider::Anthropic, srv_anth.base_url(), &key).unwrap_err(),
        expected
    );

    // 3. OpenRouter
    let srv_or = MockServer::spawn(|req, stream, _| match req.path.as_str() {
        "/v1/key" => write_json(stream, 200, r#"{"data":{"label":"ok"}}"#),
        "/v1/models" => write_json(stream, 200, "{not-json"),
        other => panic!("unexpected path: {other}"),
    });
    assert_eq!(
        list_models(Provider::OpenRouter, srv_or.base_url(), &key).unwrap_err(),
        expected
    );
}

#[test]
fn pin_catalog_k_p7_connection_refused_custom() {
    let key = ApiKey::new("sk-pin-connrefused-0007").expect("key");
    let base = closed_loopback_base_url();
    assert_eq!(
        list_models(Provider::Custom, &base, &key).unwrap_err(),
        CatalogError::Network("Check your internet connection.".to_string())
    );
}

#[test]
fn pin_catalog_k_p7_connection_refused_anthropic() {
    let key = ApiKey::new("sk-pin-connrefused-0007").expect("key");
    let base = closed_loopback_base_url();
    assert_eq!(
        list_models(Provider::Anthropic, &base, &key).unwrap_err(),
        CatalogError::Network("Check your internet connection.".to_string())
    );
}

#[test]
fn pin_catalog_k_p7_connection_refused_openrouter() {
    let key = ApiKey::new("sk-pin-connrefused-0007").expect("key");
    let base = closed_loopback_base_url();
    assert_eq!(
        list_models(Provider::OpenRouter, &base, &key).unwrap_err(),
        CatalogError::Network("Check your internet connection.".to_string())
    );
}

#[test]
fn pin_catalog_k_p7_connection_refused_public_prices() {
    let base = closed_loopback_base_url();
    assert_eq!(
        fetch_public_prices_from(&format!("{base}/models")).unwrap_err(),
        CatalogError::Network("Check your internet connection.".to_string())
    );
}

#[test]
fn pin_catalog_k_p7_connection_refused_probe() {
    let key = ApiKey::new("sk-pin-connrefused-0007").expect("key");
    let base = closed_loopback_base_url();
    assert_eq!(
        probe_model(
            Provider::Custom,
            &base,
            &key,
            "custom-model",
            ModelPurpose::Translate,
            Lang::Ko,
        )
        .unwrap_err(),
        CatalogError::Network("Check your internet connection.".to_string())
    );
}

#[test]
fn pin_catalog_k_p8_truncated_body_all_three_lists_and_public_prices() {
    let key = ApiKey::new("sk-pin-truncated-0008").expect("key");
    let expected = CatalogError::Network("Check your internet connection.".to_string());

    // 1. OpenAI-compatible
    let srv_custom = MockServer::spawn(|_req, stream, _| {
        write_truncated_json(stream, r#"{"data":[{"id":"a""#, 500);
    });
    assert_eq!(
        list_models(Provider::Custom, srv_custom.base_url(), &key).unwrap_err(),
        expected
    );

    // 2. Anthropic
    let srv_anth = MockServer::spawn(|_req, stream, _| {
        write_truncated_json(stream, r#"{"data":[{"id":"a""#, 500);
    });
    assert_eq!(
        list_models(Provider::Anthropic, srv_anth.base_url(), &key).unwrap_err(),
        expected
    );

    // 3. OpenRouter /models
    let srv_or = MockServer::spawn(|req, stream, _| match req.path.as_str() {
        "/v1/key" => write_json(stream, 200, r#"{"data":{"label":"ok"}}"#),
        "/v1/models" => write_truncated_json(stream, r#"{"data":[{"id":"a""#, 500),
        other => panic!("unexpected path: {other}"),
    });
    assert_eq!(
        list_models(Provider::OpenRouter, srv_or.base_url(), &key).unwrap_err(),
        expected
    );

    // 4. Public prices
    let srv_prices = MockServer::spawn(|_req, stream, _| {
        write_truncated_json(stream, r#"{"data":[{"id":"a""#, 500);
    });
    assert_eq!(
        fetch_public_prices_from(&format!("{}/models", srv_prices.base_url())).unwrap_err(),
        expected
    );
}

#[test]
fn pin_catalog_k_p9_public_prices_statuses_and_malformed_json() {
    // 200 OK
    let srv_ok = MockServer::spawn(|_req, stream, _| {
        write_json(
            stream,
            200,
            r#"{
              "data": [
                {
                  "id": "openai/gpt-4o-mini",
                  "pricing": {
                    "prompt": "0.000001",
                    "completion": "0.000004",
                    "input_cache_read": "0.0000005"
                  }
                },
                {
                  "id": "google/gemini-2.5-flash",
                  "pricing": {
                    "prompt": "0.000002",
                    "completion": "0.000006"
                  }
                },
                {
                  "id": "openai/gpt-4o-mini:batch",
                  "pricing": {
                    "prompt": "0.000001",
                    "completion": "0.000002"
                  }
                }
              ]
            }"#,
        );
    });
    let table =
        fetch_public_prices_from(&format!("{}/models", srv_ok.base_url())).expect("public prices");
    let mut expected_table = PriceTable::new();
    expected_table.insert(
        "openai/gpt-4o-mini",
        Price {
            input: 1.0,
            cached_input: 0.5,
            output: 4.0,
        },
    );
    expected_table.insert(
        "google/gemini-2.5-flash",
        Price {
            input: 2.0,
            cached_input: 2.0,
            output: 6.0,
        },
    );
    assert_eq!(table, expected_table);
    let ok_reqs = srv_ok.requests();
    assert_eq!(ok_reqs.len(), 1);
    assert_eq!(ok_reqs[0].method, "GET");
    assert_eq!(ok_reqs[0].path, "/v1/models");
    assert!(!ok_reqs[0].headers.contains_key("authorization"));
    assert!(!ok_reqs[0].headers.contains_key("x-api-key"));

    // Status error cases: 401, 403, 404, 429, 500
    let error_cases: [(u16, CatalogError); 5] = [
        (401, CatalogError::BadKey),
        (
            403,
            CatalogError::Denied("Access denied to public price catalog.".to_string()),
        ),
        (
            404,
            CatalogError::NotFound("Public price catalog not found.".to_string()),
        ),
        (
            429,
            CatalogError::Limited("Rate limit reached for public price catalog.".to_string()),
        ),
        (500, CatalogError::Other("HTTP 500 error".to_string())),
    ];

    for (status, expected) in error_cases {
        let srv_err = MockServer::spawn(move |_req, stream, _| {
            write_json(stream, status, r#"{"error":{"message":"ignored body"}}"#);
        });
        let err = fetch_public_prices_from(&format!("{}/models", srv_err.base_url())).unwrap_err();
        assert_eq!(err, expected);
        let reqs = srv_err.requests();
        assert_eq!(reqs.len(), 1);
        assert!(!reqs[0].headers.contains_key("authorization"));
    }

    // 200 malformed JSON
    let srv_bad = MockServer::spawn(|_req, stream, _| {
        write_json(stream, 200, "{not-json");
    });
    let err_bad = fetch_public_prices_from(&format!("{}/models", srv_bad.base_url())).unwrap_err();
    assert_eq!(
        err_bad,
        CatalogError::Other(
            "Could not read public price catalog: key must be a string at line 1 column 2"
                .to_string()
        )
    );
    let bad_reqs = srv_bad.requests();
    assert_eq!(bad_reqs.len(), 1);
    assert!(!bad_reqs[0].headers.contains_key("authorization"));
}

#[test]
fn pin_catalog_k_p10_probe_translate_and_reply() {
    let key = ApiKey::new("sk-pin-probe-0010").expect("key");

    // 1. Translate 200 OK
    let srv_tr = MockServer::spawn(|_req, stream, _| {
        write_json(
            stream,
            200,
            r#"{"choices":[{"message":{"content":"Hello there"}}]}"#,
        );
    });
    let tr_probe = probe_model(
        Provider::Custom,
        srv_tr.base_url(),
        &key,
        "custom-translate-model",
        ModelPurpose::Translate,
        Lang::Ko,
    )
    .expect("translate probe");
    let mut expected_extra = BTreeMap::new();
    expected_extra.insert(
        "reasoning_effort".to_string(),
        Value::String("none".to_string()),
    );
    assert_eq!(tr_probe.extra, expected_extra);
    let tr_reqs = srv_tr.requests();
    assert_eq!(tr_reqs.len(), 1);
    assert_eq!(tr_reqs[0].method, "POST");
    assert_eq!(tr_reqs[0].path, "/v1/chat/completions");
    assert_eq!(
        tr_reqs[0].headers.get("authorization").map(String::as_str),
        Some("Bearer sk-pin-probe-0010")
    );
    assert_eq!(
        tr_reqs[0].headers.get("content-type").map(String::as_str),
        Some("application/json")
    );
    let tr_body = tr_reqs[0].body_json();
    assert_eq!(
        tr_body.get("model"),
        Some(&Value::String("custom-translate-model".to_string()))
    );
    assert_eq!(
        tr_body.get("reasoning_effort"),
        Some(&Value::String("none".to_string()))
    );

    // 2. Reply 200 SSE OK
    let srv_re = MockServer::spawn(|_req, stream, _| {
        write_sse(
            stream,
            "data: {\"choices\":[{\"delta\":{\"content\":\"Yes, \"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"loud and clear.\"}}]}\n\ndata: [DONE]\n\n",
        );
    });
    let re_probe = probe_model(
        Provider::Custom,
        srv_re.base_url(),
        &key,
        "custom-reply-model",
        ModelPurpose::Reply,
        Lang::Ko,
    )
    .expect("reply probe");
    assert_eq!(re_probe.extra, expected_extra);
    let re_reqs = srv_re.requests();
    assert_eq!(re_reqs.len(), 1);
    assert_eq!(re_reqs[0].method, "POST");
    assert_eq!(re_reqs[0].path, "/v1/chat/completions");
    assert_eq!(
        re_reqs[0].headers.get("authorization").map(String::as_str),
        Some("Bearer sk-pin-probe-0010")
    );
    let re_body = re_reqs[0].body_json();
    assert_eq!(
        re_body.get("model"),
        Some(&Value::String("custom-reply-model".to_string()))
    );
    assert_eq!(re_body.get("stream"), Some(&Value::Bool(true)));
    assert_eq!(
        re_body.get("reasoning_effort"),
        Some(&Value::String("none".to_string()))
    );
}
