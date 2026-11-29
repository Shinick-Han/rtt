//! OpenAI Chat Completions HTTP client implementing [`Translator`] and [`ReplySuggester`].

use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, BufRead, BufReader};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rtt_core::{
    BriefOutput, BriefRequest, CancelToken, ComposeRequest, Config, KeynoteOutput, KeynoteRequest,
    LlmError, NoteLine, NoteTaker, Provider, ReplyOutput, ReplyRequest, ReplySuggester, Speaker,
    SummaryOutput, SummaryRequest, TranslateOutput, TranslateRequest, Translator, Usage,
};
use serde::Deserialize;
use serde_json::{Map, Value};
use ureq::http::Response;
use ureq::{Agent, Body};

use crate::key::{sanitize_message, ApiKey, KeySource};
use crate::parse::{
    clean_translation, parse_brief, parse_keynotes, parse_reply, parse_summary, TRANSLATE_MARKER,
};
use crate::prompts::{
    brief_system_prompt, compose_system_prompt, keynotes_system_prompt, reply_system_prompt,
    summary_system_prompt, translate_system_prompt,
};
use crate::transport::{build_agent, is_cancelled_io_error, is_cancelled_ureq_error, ActiveCalls};

/// Default TCP/TLS connection timeout (implementation plan section 7.2).
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Default total timeout for translation requests (implementation plan section 7.2).
pub const DEFAULT_TRANSLATE_TIMEOUT: Duration = Duration::from_secs(10);
/// Default total timeout for streaming reply requests (implementation plan section 7.2).
pub const DEFAULT_REPLY_TIMEOUT: Duration = Duration::from_secs(30);
/// Default total timeout for non-streaming live keynotes requests (`notes-plan` N-L4).
pub const DEFAULT_KEYNOTES_TIMEOUT: Duration = Duration::from_secs(45);
/// Default total timeout for streaming summary requests (`notes-plan` N-L4).
pub const DEFAULT_SUMMARY_TIMEOUT: Duration = Duration::from_secs(180);

/// Maximum error response body bytes read before sanitization and truncation.
const MAX_ERROR_BODY_BYTES: u64 = 64 * 1024;
/// Maximum translation/keynotes response body bytes read.
const MAX_TRANSLATE_BODY_BYTES: u64 = 2 * 1024 * 1024;
/// Maximum character length of [`LlmError::Api::message`] (section 6.3).
const MAX_API_ERROR_CHARS: usize = 300;

/// Timeout budgets for [`OpenAiClient`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientTimeouts {
    /// Connection setup (TCP + TLS) timeout.
    pub connect: Duration,
    /// Total end-to-end timeout for a translation call.
    pub translate: Duration,
    /// Total end-to-end timeout for a streaming reply suggestion call.
    pub reply: Duration,
    /// Total end-to-end timeout for a live keynotes call.
    pub keynotes: Duration,
    /// Total end-to-end timeout for a streaming summary call.
    pub summary: Duration,
}

impl Default for ClientTimeouts {
    fn default() -> Self {
        Self {
            connect: DEFAULT_CONNECT_TIMEOUT,
            translate: DEFAULT_TRANSLATE_TIMEOUT,
            reply: DEFAULT_REPLY_TIMEOUT,
            keynotes: DEFAULT_KEYNOTES_TIMEOUT,
            summary: DEFAULT_SUMMARY_TIMEOUT,
        }
    }
}

struct ClientInner {
    provider: Provider,
    endpoint: String,
    translate_model: String,
    translate_extra: BTreeMap<String, Value>,
    reply_model: String,
    reply_extra: BTreeMap<String, Value>,
    notes_model: String,
    notes_extra: BTreeMap<String, Value>,
    api_key: Option<ApiKey>,
    timeouts: ClientTimeouts,
    active_calls: ActiveCalls,
    agent: Agent,
}

/// Blocking OpenAI Chat Completions client with keep-alive connection reuse and
/// cooperative cancellation.
///
/// Cloning is cheap (backed by an internal [`Arc`]) and shares the underlying
/// keep-alive connection pool across translation and reply worker threads.
/// Implements both [`Translator`] and [`ReplySuggester`].
#[derive(Clone)]
pub struct OpenAiClient {
    inner: Arc<ClientInner>,
}

impl fmt::Debug for OpenAiClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAiClient")
            .field("endpoint", &self.inner.endpoint)
            .field("translate_model", &self.inner.translate_model)
            .field("reply_model", &self.inner.reply_model)
            .field("notes_model", &self.inner.notes_model)
            .field("has_key", &self.inner.api_key.is_some())
            .field("timeouts", &self.inner.timeouts)
            .finish()
    }
}

impl OpenAiClient {
    /// Creates a new [`OpenAiClient`] from application [`Config`] and a [`KeySource`].
    ///
    /// Uses default timeouts (5s connect, 10s translate, 30s reply, 45s keynotes, 180s summary).
    /// If no key can be resolved, construction succeeds and subsequent requests return
    /// [`LlmError::MissingKey`].
    #[must_use]
    pub fn new(config: &Config, key_source: KeySource) -> Self {
        Self::with_timeouts(config, key_source, ClientTimeouts::default())
    }

    /// Creates a new [`OpenAiClient`] with custom [`ClientTimeouts`].
    #[must_use]
    pub fn with_timeouts(config: &Config, key_source: KeySource, timeouts: ClientTimeouts) -> Self {
        let effective_base = config.effective_api_base();
        let endpoint = format!("{}/chat/completions", effective_base.trim_end_matches('/'));
        let active_calls = ActiveCalls::default();
        let agent = build_agent(active_calls.clone(), timeouts.connect);
        let api_key = key_source.resolve();
        let (notes_model, notes_extra) = config.effective_notes_model();

        Self {
            inner: Arc::new(ClientInner {
                provider: config.provider,
                endpoint,
                translate_model: config.translate_model.clone(),
                translate_extra: config.translate_extra.clone(),
                reply_model: config.reply_model.clone(),
                reply_extra: config.reply_extra.clone(),
                notes_model: notes_model.to_string(),
                notes_extra: notes_extra.clone(),
                api_key,
                timeouts,
                active_calls,
                agent,
            }),
        }
    }

    /// Returns `true` if a non-empty API key was resolved for this client.
    #[must_use]
    pub fn has_key(&self) -> bool {
        self.inner.api_key.is_some()
    }

    /// Splits this client into boxed [`Translator`] and [`ReplySuggester`] trait
    /// objects that share the same keep-alive connection pool.
    #[must_use]
    pub fn into_services(self) -> (Box<dyn Translator>, Box<dyn ReplySuggester>) {
        let reply_client = self.clone();
        (Box::new(self), Box::new(reply_client))
    }

    fn require_key(&self) -> Result<&ApiKey, LlmError> {
        self.inner.api_key.as_ref().ok_or(LlmError::MissingKey)
    }

    fn build_translate_body(&self, req: &TranslateRequest) -> Result<Vec<u8>, LlmError> {
        let system_prompt = translate_system_prompt(req.source, req.target);
        let mut messages = Vec::with_capacity(2 + req.context.len() * 2);
        messages.push(json_message("system", &system_prompt));
        for pair in &req.context {
            messages.push(json_message(
                "user",
                &format!("{TRANSLATE_MARKER} {} {TRANSLATE_MARKER}", pair.source),
            ));
            messages.push(json_message("assistant", &pair.translation));
        }
        messages.push(json_message(
            "user",
            &format!("{TRANSLATE_MARKER} {} {TRANSLATE_MARKER}", req.text),
        ));

        let mut root = Map::new();
        root.insert(
            "model".to_string(),
            Value::String(self.inner.translate_model.clone()),
        );
        root.insert("messages".to_string(), Value::Array(messages));
        for (k, v) in &self.inner.translate_extra {
            if k != "model" && k != "messages" {
                root.insert(k.clone(), v.clone());
            }
        }

        serde_json::to_vec(&Value::Object(root))
            .map_err(|e| LlmError::BadResponse(format!("failed to serialize request: {e}")))
    }

    fn build_compose_body(&self, req: &ComposeRequest) -> Result<Vec<u8>, LlmError> {
        let system_prompt = compose_system_prompt(req.source, req.target);
        let user_content = if req.context.is_empty() {
            req.text.clone()
        } else {
            let mut buf =
                String::from("Recent conversation (for reference only, do not translate):");
            for line in &req.context {
                buf.push_str("\n- ");
                buf.push_str(line);
            }
            buf.push_str("\n\nSentence to translate:\n");
            buf.push_str(&req.text);
            buf
        };

        let messages = vec![
            json_message("system", &system_prompt),
            json_message("user", &user_content),
        ];

        let mut root = Map::new();
        root.insert(
            "model".to_string(),
            Value::String(self.inner.translate_model.clone()),
        );
        root.insert("messages".to_string(), Value::Array(messages));
        for (k, v) in &self.inner.translate_extra {
            if k != "model" && k != "messages" {
                root.insert(k.clone(), v.clone());
            }
        }

        serde_json::to_vec(&Value::Object(root))
            .map_err(|e| LlmError::BadResponse(format!("failed to serialize request: {e}")))
    }

    fn build_reply_body(&self, req: &ReplyRequest) -> Result<Vec<u8>, LlmError> {
        let mut user = String::from("Transcript (oldest first):");
        for line in &req.lines {
            user.push_str("\n- ");
            user.push_str(line);
        }

        let system_prompt = reply_system_prompt(req.conversation, req.gloss);
        let messages = vec![
            json_message("system", &system_prompt),
            json_message("user", &user),
        ];

        let mut stream_options = Map::new();
        stream_options.insert("include_usage".to_string(), Value::Bool(true));

        let mut root = Map::new();
        root.insert(
            "model".to_string(),
            Value::String(self.inner.reply_model.clone()),
        );
        root.insert("messages".to_string(), Value::Array(messages));
        root.insert("stream".to_string(), Value::Bool(true));
        root.insert("stream_options".to_string(), Value::Object(stream_options));
        for (k, v) in &self.inner.reply_extra {
            if !matches!(
                k.as_str(),
                "model" | "messages" | "stream" | "stream_options"
            ) {
                root.insert(k.clone(), v.clone());
            }
        }

        serde_json::to_vec(&Value::Object(root))
            .map_err(|e| LlmError::BadResponse(format!("failed to serialize request: {e}")))
    }

    fn build_keynotes_body(&self, req: &KeynoteRequest) -> Result<Vec<u8>, LlmError> {
        let system_prompt = keynotes_system_prompt(req.target);
        let mut user = String::new();
        if !req.existing.is_empty() {
            user.push_str("Existing key points (do not repeat):");
            for point in &req.existing {
                user.push_str("\n- ");
                user.push_str(point);
            }
            user.push_str("\n\n");
        }
        user.push_str("New transcript lines (oldest first):");
        for line in &req.lines {
            user.push_str("\n- ");
            user.push_str(&format_note_line(line));
        }

        let messages = vec![
            json_message("system", &system_prompt),
            json_message("user", &user),
        ];

        let mut root = Map::new();
        root.insert(
            "model".to_string(),
            Value::String(self.inner.notes_model.clone()),
        );
        root.insert("messages".to_string(), Value::Array(messages));
        for (k, v) in &self.inner.notes_extra {
            if !matches!(
                k.as_str(),
                "model" | "messages" | "stream" | "stream_options"
            ) {
                root.insert(k.clone(), v.clone());
            }
        }

        serde_json::to_vec(&Value::Object(root))
            .map_err(|e| LlmError::BadResponse(format!("failed to serialize request: {e}")))
    }

    fn build_summary_body(&self, req: &SummaryRequest) -> Result<Vec<u8>, LlmError> {
        let system_prompt = summary_system_prompt(req.target);
        let mut user = format!("Title: {}", req.title);
        if req.truncated {
            user.push_str(
                "\nNote: The transcript was truncated to fit the length limit; earlier lines were omitted and are covered only by the key points below.",
            );
        }
        if !req.keynotes.is_empty() {
            user.push_str("\n\nKey points so far:");
            for point in &req.keynotes {
                user.push_str("\n- ");
                user.push_str(point);
            }
        }
        user.push_str("\n\nTranscript (oldest first):");
        for line in &req.lines {
            user.push_str("\n- ");
            user.push_str(&format_note_line(line));
        }

        let messages = vec![
            json_message("system", &system_prompt),
            json_message("user", &user),
        ];

        let mut stream_options = Map::new();
        stream_options.insert("include_usage".to_string(), Value::Bool(true));

        let mut root = Map::new();
        root.insert(
            "model".to_string(),
            Value::String(self.inner.notes_model.clone()),
        );
        root.insert("messages".to_string(), Value::Array(messages));
        root.insert("stream".to_string(), Value::Bool(true));
        root.insert("stream_options".to_string(), Value::Object(stream_options));
        for (k, v) in &self.inner.notes_extra {
            if !matches!(
                k.as_str(),
                "model" | "messages" | "stream" | "stream_options"
            ) {
                root.insert(k.clone(), v.clone());
            }
        }

        serde_json::to_vec(&Value::Object(root))
            .map_err(|e| LlmError::BadResponse(format!("failed to serialize request: {e}")))
    }

    fn build_brief_body(&self, req: &BriefRequest, retry_hint: bool) -> Result<Vec<u8>, LlmError> {
        let system_prompt = brief_system_prompt(req.target);
        let mut user = format!("Title: {}\n\nSummary:\n{}", req.title, req.summary_markdown);
        if !req.keynotes.is_empty() {
            user.push_str("\n\nKey points:");
            for point in &req.keynotes {
                user.push_str("\n- ");
                user.push_str(&point.text);
            }
        }
        if !req.lines.is_empty() {
            user.push_str("\n\nTranscript (oldest first):");
            for line in &req.lines {
                user.push_str("\n- ");
                user.push_str(&format_note_line(line));
            }
        }

        let mut messages = vec![
            json_message("system", &system_prompt),
            json_message("user", &user),
        ];
        if retry_hint {
            messages.push(json_message(
                "user",
                "Your previous response was not valid JSON matching the required schema. Return ONLY the single valid JSON object with keys decisions, actions, and questions.",
            ));
        }

        let mut root = Map::new();
        root.insert(
            "model".to_string(),
            Value::String(self.inner.notes_model.clone()),
        );
        root.insert("messages".to_string(), Value::Array(messages));
        if supports_json_object_mode(self.inner.provider) {
            let mut rf = Map::new();
            rf.insert("type".to_string(), Value::String("json_object".to_string()));
            root.insert("response_format".to_string(), Value::Object(rf));
        }
        for (k, v) in &self.inner.notes_extra {
            if !matches!(
                k.as_str(),
                "model" | "messages" | "stream" | "stream_options"
            ) {
                root.insert(k.clone(), v.clone());
            }
        }

        serde_json::to_vec(&Value::Object(root))
            .map_err(|e| LlmError::BadResponse(format!("failed to serialize request: {e}")))
    }

    /// Sends a JSON POST request with at most one automatic reconnect when an idle
    /// pooled keep-alive connection was closed by the server (section 6.3).
    fn post_json(
        &self,
        body_bytes: &[u8],
        total_timeout: Duration,
        api_key: &ApiKey,
        cancel: &CancelToken,
    ) -> Result<Response<Body>, LlmError> {
        for attempt in 0..2 {
            if cancel.is_cancelled() {
                return Err(LlmError::Cancelled);
            }

            self.inner.active_calls.reset_opened_fresh();

            let result = self
                .inner
                .agent
                .post(&self.inner.endpoint)
                .config()
                .timeout_global(Some(total_timeout))
                .build()
                .header("Content-Type", "application/json")
                .header("Authorization", &api_key.authorization_header())
                .send(body_bytes);

            match result {
                Ok(resp) => return Ok(resp),
                Err(err) => {
                    let can_reconnect_once = attempt == 0
                        && !cancel.is_cancelled()
                        && !self.inner.active_calls.was_opened_fresh()
                        && is_stale_keepalive_error(&err);
                    if can_reconnect_once {
                        log::debug!("reconnecting once after stale keep-alive socket closure");
                        continue;
                    }
                    return Err(map_ureq_error(err, Some(api_key), cancel));
                }
            }
        }

        Err(LlmError::Network(
            "failed after keep-alive reconnect".to_string(),
        ))
    }

    fn handle_non_success(
        &self,
        mut resp: Response<Body>,
        api_key: &ApiKey,
        cancel: &CancelToken,
    ) -> LlmError {
        let status = resp.status().as_u16();
        if status == 429 {
            let retry_after_ms = resp
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(parse_retry_after_ms);
            // Best-effort drain so the keep-alive connection can be reused.
            let _ = resp
                .body_mut()
                .with_config()
                .limit(MAX_ERROR_BODY_BYTES)
                .read_to_vec();
            log::warn!("LLM API rate limited (HTTP 429, retry_after_ms={retry_after_ms:?})");
            return LlmError::RateLimited { retry_after_ms };
        }

        let body_text = match resp
            .body_mut()
            .with_config()
            .limit(MAX_ERROR_BODY_BYTES)
            .read_to_string()
        {
            Ok(text) => text,
            Err(err) => {
                if cancel.is_cancelled() || is_cancelled_ureq_error(&err) {
                    return LlmError::Cancelled;
                }
                if matches!(err, ureq::Error::Timeout(_)) {
                    return LlmError::Timeout;
                }
                String::new()
            }
        };

        let message = sanitize_message(body_text.trim(), Some(api_key), Some(MAX_API_ERROR_CHARS));
        log::warn!("LLM API returned HTTP {status}");
        LlmError::Api { status, message }
    }
}

impl Translator for OpenAiClient {
    fn translate(
        &self,
        req: &TranslateRequest,
        cancel: &CancelToken,
    ) -> Result<TranslateOutput, LlmError> {
        let api_key = self.require_key()?;
        if cancel.is_cancelled() {
            return Err(LlmError::Cancelled);
        }

        let started = Instant::now();
        let body_bytes = self.build_translate_body(req)?;
        let _guard = self.inner.active_calls.register(cancel.clone());

        let mut resp =
            self.post_json(&body_bytes, self.inner.timeouts.translate, api_key, cancel)?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(self.handle_non_success(resp, api_key, cancel));
        }

        let raw_body = resp
            .body_mut()
            .with_config()
            .limit(MAX_TRANSLATE_BODY_BYTES)
            .read_to_string()
            .map_err(|e| map_ureq_error(e, Some(api_key), cancel))?;

        if cancel.is_cancelled() {
            return Err(LlmError::Cancelled);
        }

        let parsed: ChatCompletionResponse = serde_json::from_str(&raw_body).map_err(|e| {
            let msg = sanitize_message(
                &format!("invalid translation JSON: {e}"),
                Some(api_key),
                Some(MAX_API_ERROR_CHARS),
            );
            log::warn!("translate id={} failed to parse JSON response", req.id);
            LlmError::BadResponse(msg)
        })?;

        let content = parsed
            .choices
            .first()
            .and_then(|c| c.message.as_ref())
            .and_then(|m| m.content.as_deref())
            .ok_or_else(|| {
                log::warn!("translate id={} missing choices[0].message.content", req.id);
                LlmError::BadResponse("missing choices[0].message.content".to_string())
            })?;

        let text = clean_translation(content);
        let usage = build_usage(&self.inner.translate_model, parsed.usage);
        let latency_ms = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);

        // C-SEC-4: log metadata only (id, lengths, token counts, latency), never caption text.
        log::debug!(
            "translate id={} model={} in_chars={} out_chars={} latency_ms={} tokens={}/{}",
            req.id,
            usage.model,
            req.text.chars().count(),
            text.chars().count(),
            latency_ms,
            usage.input_tokens,
            usage.output_tokens
        );

        Ok(TranslateOutput {
            text,
            usage,
            latency_ms,
        })
    }

    fn compose(
        &self,
        req: &ComposeRequest,
        cancel: &CancelToken,
    ) -> Result<TranslateOutput, LlmError> {
        let api_key = self.require_key()?;
        if cancel.is_cancelled() {
            return Err(LlmError::Cancelled);
        }

        let started = Instant::now();
        let body_bytes = self.build_compose_body(req)?;
        let _guard = self.inner.active_calls.register(cancel.clone());

        let mut resp =
            self.post_json(&body_bytes, self.inner.timeouts.translate, api_key, cancel)?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(self.handle_non_success(resp, api_key, cancel));
        }

        let raw_body = resp
            .body_mut()
            .with_config()
            .limit(MAX_TRANSLATE_BODY_BYTES)
            .read_to_string()
            .map_err(|e| map_ureq_error(e, Some(api_key), cancel))?;

        if cancel.is_cancelled() {
            return Err(LlmError::Cancelled);
        }

        let parsed: ChatCompletionResponse = serde_json::from_str(&raw_body).map_err(|e| {
            let msg = sanitize_message(
                &format!("invalid compose JSON: {e}"),
                Some(api_key),
                Some(MAX_API_ERROR_CHARS),
            );
            log::warn!("compose failed to parse JSON response");
            LlmError::BadResponse(msg)
        })?;

        let content = parsed
            .choices
            .first()
            .and_then(|c| c.message.as_ref())
            .and_then(|m| m.content.as_deref())
            .ok_or_else(|| {
                log::warn!("compose missing choices[0].message.content");
                LlmError::BadResponse("missing choices[0].message.content".to_string())
            })?;

        let text = clean_translation(content);
        let usage = build_usage(&self.inner.translate_model, parsed.usage);
        let latency_ms = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);

        // C-SEC-4: log metadata only (languages, counts, latency), never user text.
        log::debug!(
            "compose model={} src={} dst={} ctx_lines={} in_chars={} out_chars={} latency_ms={} tokens={}/{}",
            usage.model,
            req.source.code(),
            req.target.code(),
            req.context.len(),
            req.text.chars().count(),
            text.chars().count(),
            latency_ms,
            usage.input_tokens,
            usage.output_tokens
        );

        Ok(TranslateOutput {
            text,
            usage,
            latency_ms,
        })
    }
}

impl ReplySuggester for OpenAiClient {
    fn suggest(
        &self,
        req: &ReplyRequest,
        on_delta: &mut dyn FnMut(&str),
        cancel: &CancelToken,
    ) -> Result<ReplyOutput, LlmError> {
        let api_key = self.require_key()?;
        if cancel.is_cancelled() {
            return Err(LlmError::Cancelled);
        }

        let started = Instant::now();
        let body_bytes = self.build_reply_body(req)?;
        let _guard = self.inner.active_calls.register(cancel.clone());

        let resp = self.post_json(&body_bytes, self.inner.timeouts.reply, api_key, cancel)?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(self.handle_non_success(resp, api_key, cancel));
        }

        let reader = resp.into_body().into_reader();
        let mut buf_reader = BufReader::new(reader);
        let mut raw_line = Vec::new();
        let mut accumulated = String::new();
        let mut last_usage: Option<ApiUsage> = None;

        loop {
            if cancel.is_cancelled() {
                return Err(LlmError::Cancelled);
            }

            raw_line.clear();
            let bytes_read = buf_reader
                .read_until(b'\n', &mut raw_line)
                .map_err(|e| map_io_error(e, Some(api_key), cancel))?;

            if bytes_read == 0 {
                break;
            }

            if cancel.is_cancelled() {
                return Err(LlmError::Cancelled);
            }

            let line = String::from_utf8_lossy(&raw_line);
            let trimmed = line.trim_end_matches(['\r', '\n']);

            let Some(rest) = trimmed.strip_prefix("data:") else {
                continue;
            };
            let payload = rest.strip_prefix(' ').unwrap_or(rest).trim();
            if payload.is_empty() {
                continue;
            }
            if payload == "[DONE]" {
                break;
            }

            let chunk: StreamChunk = serde_json::from_str(payload).map_err(|e| {
                let msg = sanitize_message(
                    &format!("invalid SSE chunk JSON: {e}"),
                    Some(api_key),
                    Some(MAX_API_ERROR_CHARS),
                );
                log::warn!("reply stream failed to parse SSE JSON chunk");
                LlmError::BadResponse(msg)
            })?;

            if let Some(chunk_usage) = chunk.usage {
                last_usage = Some(chunk_usage);
            }

            if let Some(delta) = chunk
                .choices
                .first()
                .and_then(|c| c.delta.as_ref())
                .and_then(|d| d.content.as_deref())
            {
                if !delta.is_empty() {
                    accumulated.push_str(delta);
                    on_delta(&accumulated);
                }
            }
        }

        let usage = build_usage(&self.inner.reply_model, last_usage);
        let glossed = req.conversation != Some(req.gloss);
        let parsed = parse_reply(&accumulated, glossed);
        let latency_ms = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);

        log::debug!(
            "reply model={} lines={} out_chars={} parsed={} latency_ms={} tokens={}/{}",
            usage.model,
            req.lines.len(),
            accumulated.chars().count(),
            parsed.is_some(),
            latency_ms,
            usage.input_tokens,
            usage.output_tokens
        );

        Ok(ReplyOutput {
            raw: accumulated,
            parsed,
            usage,
        })
    }
}

impl NoteTaker for OpenAiClient {
    fn keynotes(
        &self,
        req: &KeynoteRequest,
        cancel: &CancelToken,
    ) -> Result<KeynoteOutput, LlmError> {
        let api_key = self.require_key()?;
        if cancel.is_cancelled() {
            return Err(LlmError::Cancelled);
        }

        let started = Instant::now();
        let body_bytes = self.build_keynotes_body(req)?;
        let _guard = self.inner.active_calls.register(cancel.clone());

        let mut resp =
            self.post_json(&body_bytes, self.inner.timeouts.keynotes, api_key, cancel)?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(self.handle_non_success(resp, api_key, cancel));
        }

        let raw_body = resp
            .body_mut()
            .with_config()
            .limit(MAX_TRANSLATE_BODY_BYTES)
            .read_to_string()
            .map_err(|e| map_ureq_error(e, Some(api_key), cancel))?;

        if cancel.is_cancelled() {
            return Err(LlmError::Cancelled);
        }

        let parsed: ChatCompletionResponse = serde_json::from_str(&raw_body).map_err(|e| {
            let msg = sanitize_message(
                &format!("invalid keynotes JSON: {e}"),
                Some(api_key),
                Some(MAX_API_ERROR_CHARS),
            );
            log::warn!("keynotes failed to parse JSON response");
            LlmError::BadResponse(msg)
        })?;

        let content = parsed
            .choices
            .first()
            .and_then(|c| c.message.as_ref())
            .and_then(|m| m.content.as_deref())
            .ok_or_else(|| {
                log::warn!("keynotes missing choices[0].message.content");
                LlmError::BadResponse("missing choices[0].message.content".to_string())
            })?;

        let items = parse_keynotes(content);
        let usage = build_usage(&self.inner.notes_model, parsed.usage);
        let latency_ms = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);

        // N-L6 / C-SEC-4: log metadata only, never transcript text, note text, or key.
        log::debug!(
            "keynotes model={} existing={} lines={} items={} latency_ms={} tokens={}/{}",
            usage.model,
            req.existing.len(),
            req.lines.len(),
            items.len(),
            latency_ms,
            usage.input_tokens,
            usage.output_tokens
        );

        Ok(KeynoteOutput { items, usage })
    }

    fn summarize(
        &self,
        req: &SummaryRequest,
        on_delta: &mut dyn FnMut(&str),
        cancel: &CancelToken,
    ) -> Result<SummaryOutput, LlmError> {
        let api_key = self.require_key()?;
        if cancel.is_cancelled() {
            return Err(LlmError::Cancelled);
        }

        let started = Instant::now();
        let body_bytes = self.build_summary_body(req)?;
        let _guard = self.inner.active_calls.register(cancel.clone());

        let resp = self.post_json(&body_bytes, self.inner.timeouts.summary, api_key, cancel)?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(self.handle_non_success(resp, api_key, cancel));
        }

        let reader = resp.into_body().into_reader();
        let mut buf_reader = BufReader::new(reader);
        let mut raw_line = Vec::new();
        let mut accumulated = String::new();
        let mut last_usage: Option<ApiUsage> = None;

        loop {
            if cancel.is_cancelled() {
                return Err(LlmError::Cancelled);
            }

            raw_line.clear();
            let bytes_read = buf_reader
                .read_until(b'\n', &mut raw_line)
                .map_err(|e| map_io_error(e, Some(api_key), cancel))?;

            if bytes_read == 0 {
                break;
            }

            if cancel.is_cancelled() {
                return Err(LlmError::Cancelled);
            }

            let line = String::from_utf8_lossy(&raw_line);
            let trimmed = line.trim_end_matches(['\r', '\n']);

            let Some(rest) = trimmed.strip_prefix("data:") else {
                continue;
            };
            let payload = rest.strip_prefix(' ').unwrap_or(rest).trim();
            if payload.is_empty() {
                continue;
            }
            if payload == "[DONE]" {
                break;
            }

            let chunk: StreamChunk = serde_json::from_str(payload).map_err(|e| {
                let msg = sanitize_message(
                    &format!("invalid SSE chunk JSON: {e}"),
                    Some(api_key),
                    Some(MAX_API_ERROR_CHARS),
                );
                log::warn!("summary stream failed to parse SSE JSON chunk");
                LlmError::BadResponse(msg)
            })?;

            if let Some(chunk_usage) = chunk.usage {
                last_usage = Some(chunk_usage);
            }

            if let Some(delta) = chunk
                .choices
                .first()
                .and_then(|c| c.delta.as_ref())
                .and_then(|d| d.content.as_deref())
            {
                if !delta.is_empty() {
                    accumulated.push_str(delta);
                    on_delta(&accumulated);
                }
            }
        }

        let markdown = parse_summary(&accumulated)?;
        let usage = build_usage(&self.inner.notes_model, last_usage);
        let latency_ms = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);

        // N-L6 / C-SEC-4: log metadata only, never transcript text, summary text, or key.
        log::debug!(
            "summary model={} keynotes={} lines={} truncated={} out_chars={} latency_ms={} tokens={}/{}",
            usage.model,
            req.keynotes.len(),
            req.lines.len(),
            req.truncated,
            markdown.chars().count(),
            latency_ms,
            usage.input_tokens,
            usage.output_tokens
        );

        Ok(SummaryOutput { markdown, usage })
    }

    fn brief(&self, req: &BriefRequest) -> Result<BriefOutput, LlmError> {
        let api_key = self.require_key()?;
        let cancel = CancelToken::new();
        let started = Instant::now();
        let _guard = self.inner.active_calls.register(cancel.clone());

        // R-3 / R-L1: Retry once when the returned JSON is malformed; fail if retry also fails.
        for attempt in 0..2 {
            let body_bytes = self.build_brief_body(req, attempt > 0)?;
            let mut resp =
                self.post_json(&body_bytes, self.inner.timeouts.summary, api_key, &cancel)?;
            let status = resp.status().as_u16();
            if !(200..300).contains(&status) {
                return Err(self.handle_non_success(resp, api_key, &cancel));
            }

            let raw_body = resp
                .body_mut()
                .with_config()
                .limit(MAX_TRANSLATE_BODY_BYTES)
                .read_to_string()
                .map_err(|e| map_ureq_error(e, Some(api_key), &cancel))?;

            let parsed_resp: Result<ChatCompletionResponse, LlmError> =
                serde_json::from_str(&raw_body).map_err(|_| {
                    log::warn!("brief failed to parse chat completion JSON envelope");
                    LlmError::BadResponse("invalid brief API response JSON".to_string())
                });
            let parsed_resp = match parsed_resp {
                Ok(v) => v,
                Err(err) if attempt == 0 => {
                    log::warn!("brief attempt 1 returned invalid envelope; retrying once: {err}");
                    continue;
                }
                Err(err) => return Err(err),
            };

            let content = parsed_resp
                .choices
                .first()
                .and_then(|c| c.message.as_ref())
                .and_then(|m| m.content.as_deref());
            let Some(content) = content else {
                let err = LlmError::BadResponse("missing choices[0].message.content".to_string());
                if attempt == 0 {
                    log::warn!("brief attempt 1 missing content; retrying once");
                    continue;
                }
                log::warn!("brief missing choices[0].message.content after retry");
                return Err(err);
            };

            match parse_brief(content) {
                Ok(brief) => {
                    let usage = build_usage(&self.inner.notes_model, parsed_resp.usage);
                    let latency_ms =
                        u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);
                    // R-L1 / C-SEC-4: log metadata only, never key, transcript, summary, or brief text.
                    log::debug!(
                        "brief model={} attempt={} decisions={} actions={} questions={} latency_ms={} tokens={}/{}",
                        usage.model,
                        attempt + 1,
                        brief.decisions.len(),
                        brief.actions.len(),
                        brief.questions.len(),
                        latency_ms,
                        usage.input_tokens,
                        usage.output_tokens
                    );
                    return Ok(brief);
                }
                Err(_) if attempt == 0 => {
                    log::warn!("brief attempt 1 returned malformed JSON; retrying once");
                    continue;
                }
                Err(err) => {
                    log::warn!("brief failed JSON parsing after retry");
                    return Err(err);
                }
            }
        }

        Err(LlmError::BadResponse(
            "brief generation failed after retry".to_string(),
        ))
    }
}

const fn supports_json_object_mode(provider: Provider) -> bool {
    matches!(
        provider,
        Provider::OpenAi | Provider::Gemini | Provider::Groq | Provider::OpenRouter
    )
}

fn format_note_line(line: &NoteLine) -> String {
    match line.speaker {
        Some(Speaker::Me) => format!("Me: {}", line.text),
        Some(Speaker::Them | Speaker::Unknown) => format!("Them: {}", line.text),
        None => line.text.clone(),
    }
}

fn json_message(role: &str, content: &str) -> Value {
    let mut map = Map::new();
    map.insert("role".to_string(), Value::String(role.to_string()));
    map.insert("content".to_string(), Value::String(content.to_string()));
    Value::Object(map)
}

/// Converts OpenAI API usage into [`Usage`] keyed by the configured model name
/// so [`rtt_core::PriceTable::cost_usd`] matches configured pricing even when the
/// API returns a dated model snapshot identifier.
fn build_usage(configured_model: &str, api_usage: Option<ApiUsage>) -> Usage {
    match api_usage {
        Some(u) => Usage {
            model: configured_model.to_string(),
            input_tokens: u.prompt_tokens,
            cached_input_tokens: u.prompt_tokens_details.map_or(0, |d| d.cached_tokens),
            output_tokens: u.completion_tokens,
        },
        None => Usage {
            model: configured_model.to_string(),
            input_tokens: 0,
            cached_input_tokens: 0,
            output_tokens: 0,
        },
    }
}

fn is_stale_keepalive_error(err: &ureq::Error) -> bool {
    matches!(
        err,
        ureq::Error::Io(io_err)
            if matches!(
                io_err.kind(),
                io::ErrorKind::UnexpectedEof
                    | io::ErrorKind::ConnectionReset
                    | io::ErrorKind::ConnectionAborted
                    | io::ErrorKind::BrokenPipe
            )
    )
}

fn map_ureq_error(err: ureq::Error, api_key: Option<&ApiKey>, cancel: &CancelToken) -> LlmError {
    if cancel.is_cancelled() || is_cancelled_ureq_error(&err) {
        return LlmError::Cancelled;
    }
    match err {
        ureq::Error::Timeout(_) => LlmError::Timeout,
        ureq::Error::Io(io_err) if io_err.kind() == io::ErrorKind::TimedOut => LlmError::Timeout,
        other => {
            let sanitized =
                sanitize_message(&other.to_string(), api_key, Some(MAX_API_ERROR_CHARS));
            log::warn!("LLM transport error: {sanitized}");
            LlmError::Network(sanitized)
        }
    }
}

fn map_io_error(err: io::Error, api_key: Option<&ApiKey>, cancel: &CancelToken) -> LlmError {
    if cancel.is_cancelled() || is_cancelled_io_error(&err) {
        return LlmError::Cancelled;
    }
    if err.kind() == io::ErrorKind::TimedOut {
        return LlmError::Timeout;
    }
    if let Some(ureq_err) = err.get_ref().and_then(|e| e.downcast_ref::<ureq::Error>()) {
        if matches!(ureq_err, ureq::Error::Timeout(_)) {
            return LlmError::Timeout;
        }
        if is_cancelled_ureq_error(ureq_err) {
            return LlmError::Cancelled;
        }
    }
    let sanitized = sanitize_message(&err.to_string(), api_key, Some(MAX_API_ERROR_CHARS));
    log::warn!("LLM stream I/O error: {sanitized}");
    LlmError::Network(sanitized)
}

/// Parses an HTTP `Retry-After` header value in seconds (integer or fractional)
/// into milliseconds.
pub(crate) fn parse_retry_after_ms(header_value: &str) -> Option<u64> {
    let trimmed = header_value.trim();
    if let Ok(secs) = trimmed.parse::<u64>() {
        return Some(secs.saturating_mul(1_000));
    }
    if let Ok(secs) = trimmed.parse::<f64>() {
        if secs.is_finite() && secs >= 0.0 {
            let ms = (secs * 1_000.0).ceil();
            if ms <= u64::MAX as f64 {
                return Some(ms as u64);
            }
        }
    }
    None
}

#[derive(Deserialize)]
struct ChatCompletionResponse {
    #[serde(default)]
    choices: Vec<ChatChoice>,
    #[serde(default)]
    usage: Option<ApiUsage>,
}

#[derive(Deserialize)]
struct ChatChoice {
    #[serde(default)]
    message: Option<ChatMessage>,
}

#[derive(Deserialize)]
struct ChatMessage {
    #[serde(default)]
    content: Option<String>,
}

#[derive(Deserialize)]
struct StreamChunk {
    #[serde(default)]
    choices: Vec<StreamChoice>,
    #[serde(default)]
    usage: Option<ApiUsage>,
}

#[derive(Deserialize)]
struct StreamChoice {
    #[serde(default)]
    delta: Option<StreamDelta>,
}

#[derive(Deserialize)]
struct StreamDelta {
    #[serde(default)]
    content: Option<String>,
}

#[derive(Deserialize)]
struct ApiUsage {
    #[serde(default)]
    prompt_tokens: u64,
    #[serde(default)]
    completion_tokens: u64,
    #[serde(default)]
    prompt_tokens_details: Option<PromptTokensDetails>,
}

#[derive(Deserialize)]
struct PromptTokensDetails {
    #[serde(default)]
    cached_tokens: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_retry_after_seconds_variants() {
        assert_eq!(parse_retry_after_ms("3"), Some(3_000));
        assert_eq!(parse_retry_after_ms(" 0 "), Some(0));
        assert_eq!(parse_retry_after_ms("1.5"), Some(1_500));
        assert_eq!(parse_retry_after_ms("0.25"), Some(250));
        assert_eq!(parse_retry_after_ms("-1"), None);
        assert_eq!(parse_retry_after_ms("not-a-number"), None);
    }

    #[test]
    fn open_ai_client_debug_redacts_key() {
        let cfg = Config::default();
        let key = ApiKey::new("sk-debug-should-never-appear").expect("key");
        let client = OpenAiClient::new(&cfg, KeySource::Static(key));
        let dbg = format!("{client:?}");
        assert!(!dbg.contains("sk-debug-should-never-appear"));
        assert!(dbg.contains("has_key: true"));
    }

    #[test]
    fn build_brief_body_sets_json_mode_only_for_supporting_providers() {
        let req = BriefRequest {
            title: "RTT 2026-11-27 12:00".to_string(),
            target: rtt_core::Lang::Ko,
            summary_markdown: "## Overview\nDone.".to_string(),
            keynotes: Vec::new(),
            lines: Vec::new(),
        };

        for provider in [
            Provider::OpenAi,
            Provider::Gemini,
            Provider::Groq,
            Provider::OpenRouter,
        ] {
            let cfg = Config {
                provider,
                ..Config::default()
            };
            let client = OpenAiClient::new(&cfg, KeySource::Missing);
            let body: Value =
                serde_json::from_slice(&client.build_brief_body(&req, false).unwrap()).unwrap();
            assert_eq!(body["response_format"]["type"], "json_object");
        }

        for provider in [Provider::Anthropic, Provider::Nvidia, Provider::Custom] {
            let cfg = Config {
                provider,
                ..Config::default()
            };
            let client = OpenAiClient::new(&cfg, KeySource::Missing);
            let body: Value =
                serde_json::from_slice(&client.build_brief_body(&req, false).unwrap()).unwrap();
            assert!(body.get("response_format").is_none());
        }
    }
}

#[cfg(test)]
mod pin_tests;
