//! Configurable fake implementations of [`rtt_core::Translator`] and
//! [`rtt_core::ReplySuggester`] with delay, error, and cancellation injection.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use rtt_core::{
    CancelToken, ComposeRequest, LlmError, ReplyOutput, ReplyPair, ReplyRequest, ReplySet,
    ReplySuggester, TranslateOutput, TranslateRequest, Translator, Usage,
};

const CANCEL_POLL_SLICE: Duration = Duration::from_millis(5);

fn sleep_cancellable(delay: Duration, cancel: &CancelToken) -> bool {
    if cancel.is_cancelled() {
        return true;
    }
    if delay.is_zero() {
        return false;
    }
    let deadline = Instant::now() + delay;
    while !cancel.is_cancelled() {
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        let remaining = deadline.saturating_duration_since(now);
        thread::sleep(remaining.min(CANCEL_POLL_SLICE));
    }
    true
}

/// Scripted behavior for a single [`FakeTranslator::translate`] call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FakeTranslateAction {
    /// Artificial delay before returning.
    pub delay: Duration,
    /// Outcome returned unless cancelled first.
    pub result: Result<TranslateOutput, LlmError>,
}

impl FakeTranslateAction {
    /// Builds a successful translation action with default synthetic token usage.
    #[must_use]
    pub fn ok(text: impl Into<String>) -> Self {
        Self {
            delay: Duration::ZERO,
            result: Ok(TranslateOutput {
                text: text.into(),
                usage: Usage {
                    model: "gpt-5.4-mini".to_string(),
                    input_tokens: 50,
                    cached_input_tokens: 0,
                    output_tokens: 20,
                },
                latency_ms: 10,
            }),
        }
    }

    /// Builds a successful translation action with a caller-supplied [`TranslateOutput`].
    #[must_use]
    pub fn ok_with_output(output: TranslateOutput) -> Self {
        Self {
            delay: Duration::ZERO,
            result: Ok(output),
        }
    }

    /// Builds a failing translation action returning `err`.
    #[must_use]
    pub fn err(err: LlmError) -> Self {
        Self {
            delay: Duration::ZERO,
            result: Err(err),
        }
    }

    /// Adds an artificial delay to this action.
    #[must_use]
    pub fn with_delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }
}

#[derive(Debug, Default)]
struct TranslatorState {
    actions: VecDeque<FakeTranslateAction>,
    compose_actions: VecDeque<FakeTranslateAction>,
    requests: Vec<TranslateRequest>,
    compose_requests: Vec<ComposeRequest>,
    default_delay: Duration,
    default_error: Option<LlmError>,
}

/// Configurable fake [`Translator`] that records requests and supports scripted responses,
/// artificial delays, error injection, and cancellation.
#[derive(Debug, Default)]
pub struct FakeTranslator {
    state: Mutex<TranslatorState>,
}

impl FakeTranslator {
    /// Creates a fake translator whose default behavior echoes `"[ko] <source>"`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a fake translator with a default delay applied when no scripted action is queued.
    #[must_use]
    pub fn with_default_delay(delay: Duration) -> Self {
        Self {
            state: Mutex::new(TranslatorState {
                default_delay: delay,
                ..TranslatorState::default()
            }),
        }
    }

    /// Creates a fake translator that returns `err` whenever no scripted action is queued.
    #[must_use]
    pub fn with_default_error(err: LlmError) -> Self {
        Self {
            state: Mutex::new(TranslatorState {
                default_error: Some(err),
                ..TranslatorState::default()
            }),
        }
    }

    /// Enqueues a scripted action to be consumed by the next call in FIFO order.
    pub fn push_action(&self, action: FakeTranslateAction) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.actions.push_back(action);
    }

    /// Enqueues a successful translation response with zero delay.
    pub fn push_ok(&self, text: impl Into<String>) {
        self.push_action(FakeTranslateAction::ok(text));
    }

    /// Enqueues an error response with zero delay.
    pub fn push_err(&self, err: LlmError) {
        self.push_action(FakeTranslateAction::err(err));
    }

    /// Sets the fallback delay used when the scripted queue is empty.
    pub fn set_default_delay(&self, delay: Duration) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.default_delay = delay;
    }

    /// Sets or clears the fallback error used when the scripted queue is empty.
    pub fn set_default_error(&self, err: Option<LlmError>) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.default_error = err;
    }

    /// Returns a snapshot of all recorded [`TranslateRequest`]s in call order.
    #[must_use]
    pub fn requests(&self) -> Vec<TranslateRequest> {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.requests.clone()
    }

    /// Returns the number of recorded translation calls.
    #[must_use]
    pub fn call_count(&self) -> usize {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.requests.len()
    }

    /// Clears all recorded requests.
    pub fn clear_requests(&self) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.requests.clear();
    }

    /// Enqueues a scripted action specifically for [`Translator::compose`] in FIFO order.
    pub fn push_compose_action(&self, action: FakeTranslateAction) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.compose_actions.push_back(action);
    }

    /// Enqueues a successful compose response with zero delay.
    pub fn push_compose_ok(&self, text: impl Into<String>) {
        self.push_compose_action(FakeTranslateAction::ok(text));
    }

    /// Enqueues a failing compose response with zero delay.
    pub fn push_compose_err(&self, err: LlmError) {
        self.push_compose_action(FakeTranslateAction::err(err));
    }

    /// Returns a snapshot of all recorded [`ComposeRequest`]s in call order.
    #[must_use]
    pub fn compose_requests(&self) -> Vec<ComposeRequest> {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.compose_requests.clone()
    }

    /// Returns the number of recorded compose calls.
    #[must_use]
    pub fn compose_call_count(&self) -> usize {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.compose_requests.len()
    }

    /// Clears all recorded compose requests.
    pub fn clear_compose_requests(&self) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.compose_requests.clear();
    }
}

impl Translator for FakeTranslator {
    fn translate(
        &self,
        req: &TranslateRequest,
        cancel: &CancelToken,
    ) -> Result<TranslateOutput, LlmError> {
        let action = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.requests.push(req.clone());
            if let Some(scripted) = guard.actions.pop_front() {
                scripted
            } else {
                let result = match &guard.default_error {
                    Some(err) => Err(err.clone()),
                    None => Ok(TranslateOutput {
                        text: format!("[ko] {}", req.text),
                        usage: Usage {
                            model: "gpt-5.4-mini".to_string(),
                            input_tokens: 50,
                            cached_input_tokens: 0,
                            output_tokens: 20,
                        },
                        latency_ms: u32::try_from(guard.default_delay.as_millis())
                            .unwrap_or(u32::MAX),
                    }),
                };
                FakeTranslateAction {
                    delay: guard.default_delay,
                    result,
                }
            }
        };

        if sleep_cancellable(action.delay, cancel) {
            return Err(LlmError::Cancelled);
        }

        action.result
    }

    fn compose(
        &self,
        req: &ComposeRequest,
        cancel: &CancelToken,
    ) -> Result<TranslateOutput, LlmError> {
        let action = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.compose_requests.push(req.clone());
            if let Some(scripted) = guard
                .compose_actions
                .pop_front()
                .or_else(|| guard.actions.pop_front())
            {
                scripted
            } else {
                let result = match &guard.default_error {
                    Some(err) => Err(err.clone()),
                    None => Ok(TranslateOutput {
                        text: format!("[{}] {}", req.target.code(), req.text),
                        usage: Usage {
                            model: "gpt-5.4-mini".to_string(),
                            input_tokens: 50,
                            cached_input_tokens: 0,
                            output_tokens: 20,
                        },
                        latency_ms: u32::try_from(guard.default_delay.as_millis())
                            .unwrap_or(u32::MAX),
                    }),
                };
                FakeTranslateAction {
                    delay: guard.default_delay,
                    result,
                }
            }
        };

        if sleep_cancellable(action.delay, cancel) {
            return Err(LlmError::Cancelled);
        }

        action.result
    }
}

/// Scripted behavior for a single [`FakeReplySuggester::suggest`] call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FakeReplyAction {
    /// Delay waited before each streamed chunk (and before returning if `chunks` is empty).
    pub chunk_delay: Duration,
    /// Incremental delta strings accumulated and delivered to `on_delta`.
    pub chunks: Vec<String>,
    /// Final result returned after streaming completes unless cancelled.
    pub result: Result<ReplyOutput, LlmError>,
}

impl FakeReplyAction {
    /// Builds a successful streaming reply action from incremental chunks.
    #[must_use]
    pub fn ok_chunks(chunks: Vec<String>, parsed: Option<ReplySet>, usage: Usage) -> Self {
        let raw = chunks.concat();
        Self {
            chunk_delay: Duration::ZERO,
            chunks,
            result: Ok(ReplyOutput { raw, parsed, usage }),
        }
    }

    /// Builds a failing reply action returning `err`.
    #[must_use]
    pub fn err(err: LlmError) -> Self {
        Self {
            chunk_delay: Duration::ZERO,
            chunks: Vec::new(),
            result: Err(err),
        }
    }

    /// Sets the delay before each chunk (or before returning an error).
    #[must_use]
    pub fn with_chunk_delay(mut self, delay: Duration) -> Self {
        self.chunk_delay = delay;
        self
    }
}

#[derive(Debug, Default)]
struct ReplyStateInner {
    actions: VecDeque<FakeReplyAction>,
    requests: Vec<ReplyRequest>,
    default_delay: Duration,
    default_error: Option<LlmError>,
}

/// Configurable fake [`ReplySuggester`] that records requests and supports streaming chunks,
/// delays, error injection, and cancellation.
#[derive(Debug, Default)]
pub struct FakeReplySuggester {
    state: Mutex<ReplyStateInner>,
}

impl FakeReplySuggester {
    /// Creates a fake reply suggester with a default 3-reply response.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Enqueues a scripted action to be consumed by the next call in FIFO order.
    pub fn push_action(&self, action: FakeReplyAction) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.actions.push_back(action);
    }

    /// Enqueues an error response with zero delay.
    pub fn push_err(&self, err: LlmError) {
        self.push_action(FakeReplyAction::err(err));
    }

    /// Sets the fallback per-chunk delay used when the scripted queue is empty.
    pub fn set_default_delay(&self, delay: Duration) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.default_delay = delay;
    }

    /// Sets or clears the fallback error used when the scripted queue is empty.
    pub fn set_default_error(&self, err: Option<LlmError>) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.default_error = err;
    }

    /// Returns a snapshot of all recorded [`ReplyRequest`]s in call order.
    #[must_use]
    pub fn requests(&self) -> Vec<ReplyRequest> {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.requests.clone()
    }

    /// Returns the number of recorded reply suggestion calls.
    #[must_use]
    pub fn call_count(&self) -> usize {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.requests.len()
    }

    /// Clears all recorded requests.
    pub fn clear_requests(&self) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.requests.clear();
    }
}

fn default_reply_action(req: &ReplyRequest, delay: Duration) -> FakeReplyAction {
    let target = req
        .lines
        .last()
        .cloned()
        .unwrap_or_else(|| "Hello.".to_string());
    let glossed = req.conversation != Some(req.gloss);
    if glossed {
        let target_gloss = format!("[{}] {target}", req.gloss.code());
        // hangul-ok-begin: B-6 synthetic Korean reply gloss fixtures for fake LLM output
        let replies = vec![
            ReplyPair {
                text: "Sounds good!".to_string(),
                gloss: Some("좋아!".to_string()),
            },
            ReplyPair {
                text: "Yeah, totally.".to_string(),
                gloss: Some("응, 완전.".to_string()),
            },
            ReplyPair {
                text: "Wait, really?".to_string(),
                gloss: Some("잠깐, 진짜?".to_string()),
            },
        ];
        let chunks = vec![
            format!("▶ {target}\n{target_gloss}\n"),
            "Sounds good!\n좋아!\n".to_string(),
            "Yeah, totally.\n응, 완전.\n".to_string(),
            "Wait, really?\n잠깐, 진짜?".to_string(),
        ];
        // hangul-ok-end
        let parsed = ReplySet {
            target_text: target,
            target_gloss: Some(target_gloss),
            replies,
        };
        FakeReplyAction::ok_chunks(
            chunks,
            Some(parsed),
            Usage {
                model: "gpt-5.4-mini".to_string(),
                input_tokens: 180,
                cached_input_tokens: 0,
                output_tokens: 80,
            },
        )
        .with_chunk_delay(delay)
    } else {
        let replies = vec![
            ReplyPair {
                text: "Sounds good!".to_string(),
                gloss: None,
            },
            ReplyPair {
                text: "Yeah, totally.".to_string(),
                gloss: None,
            },
            ReplyPair {
                text: "Wait, really?".to_string(),
                gloss: None,
            },
        ];
        let chunks = vec![
            format!("▶ {target}\n"),
            "Sounds good!\n".to_string(),
            "Yeah, totally.\n".to_string(),
            "Wait, really?".to_string(),
        ];
        let parsed = ReplySet {
            target_text: target,
            target_gloss: None,
            replies,
        };
        FakeReplyAction::ok_chunks(
            chunks,
            Some(parsed),
            Usage {
                model: "gpt-5.4-mini".to_string(),
                input_tokens: 160,
                cached_input_tokens: 0,
                output_tokens: 45,
            },
        )
        .with_chunk_delay(delay)
    }
}

impl ReplySuggester for FakeReplySuggester {
    fn suggest(
        &self,
        req: &ReplyRequest,
        on_delta: &mut dyn FnMut(&str),
        cancel: &CancelToken,
    ) -> Result<ReplyOutput, LlmError> {
        let action = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.requests.push(req.clone());
            if let Some(scripted) = guard.actions.pop_front() {
                scripted
            } else if let Some(err) = guard.default_error.clone() {
                FakeReplyAction::err(err).with_chunk_delay(guard.default_delay)
            } else {
                default_reply_action(req, guard.default_delay)
            }
        };

        if action.chunks.is_empty() {
            if sleep_cancellable(action.chunk_delay, cancel) {
                return Err(LlmError::Cancelled);
            }
            return action.result;
        }

        let mut accumulated = String::new();
        for chunk in &action.chunks {
            if sleep_cancellable(action.chunk_delay, cancel) {
                return Err(LlmError::Cancelled);
            }
            accumulated.push_str(chunk);
            on_delta(&accumulated);
        }

        if cancel.is_cancelled() {
            return Err(LlmError::Cancelled);
        }

        action.result
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rtt_core::{ContextPair, Lang, SentenceId};

    use super::*;

    fn req(id: u64, text: &str) -> TranslateRequest {
        TranslateRequest {
            id: SentenceId(id),
            text: text.to_string(),
            context: vec![ContextPair {
                source: "Prev.".to_string(),
                translation: "이전.".to_string(),
            }],
            source: Some(Lang::En),
            target: Lang::Ko,
            prompt_context: None,
        }
    }

    #[test]
    fn fake_translator_records_requests_and_injects_all_error_variants() {
        let fake = FakeTranslator::new();
        let errors = vec![
            LlmError::Cancelled,
            LlmError::Timeout,
            LlmError::Network("dns failed".to_string()),
            LlmError::RateLimited {
                retry_after_ms: Some(1_500),
            },
            LlmError::Api {
                status: 500,
                message: "server error".to_string(),
            },
            LlmError::MissingKey,
            LlmError::BadResponse("malformed json".to_string()),
            LlmError::Cli("agent unavailable".into()),
        ];

        for err in &errors {
            fake.push_err(err.clone());
        }
        fake.push_ok("커스텀 번역");

        let cancel = CancelToken::new();
        for (i, expected) in errors.iter().enumerate() {
            let actual = fake
                .translate(&req((i + 1) as u64, "test"), &cancel)
                .expect_err("expected injected error");
            assert_eq!(&actual, expected);
        }

        let custom = fake
            .translate(&req(100, "hello"), &cancel)
            .expect("custom ok");
        assert_eq!(custom.text, "커스텀 번역");

        let fallback = fake
            .translate(&req(101, "world"), &cancel)
            .expect("default fallback");
        assert_eq!(fallback.text, "[ko] world");

        assert_eq!(fake.call_count(), errors.len() + 2);
        assert_eq!(fake.requests().last().expect("last").text, "world");
    }

    #[test]
    fn fake_translator_honors_delay_and_cancellation() {
        let fake = Arc::new(FakeTranslator::new());
        fake.push_action(FakeTranslateAction::ok("late").with_delay(Duration::from_secs(5)));

        let cancel = CancelToken::new();
        let cancel_worker = cancel.clone();
        let fake_worker = Arc::clone(&fake);

        let started = Instant::now();
        let handle =
            thread::spawn(move || fake_worker.translate(&req(1, "cancel me"), &cancel_worker));

        thread::sleep(Duration::from_millis(30));
        cancel.cancel();

        let res = handle.join().expect("thread join");
        assert_eq!(res, Err(LlmError::Cancelled));
        assert!(started.elapsed() < Duration::from_millis(500));
    }

    #[test]
    fn fake_reply_suggester_streams_cumulative_deltas_and_supports_cancel_and_errors() {
        let fake = Arc::new(FakeReplySuggester::new());
        let cancel = CancelToken::new();

        // 1. Default streaming emits cumulative text.
        let mut deltas = Vec::new();
        let reply_req = ReplyRequest {
            lines: vec!["That was awesome!".to_string()],
            conversation: Some(Lang::En),
            gloss: Lang::Ko,
            prompt_context: None,
        };
        let out = fake
            .suggest(
                &reply_req,
                &mut |full| deltas.push(full.to_string()),
                &cancel,
            )
            .expect("default reply");
        assert_eq!(deltas.len(), 4);
        assert!(deltas[1].starts_with(&deltas[0]));
        assert_eq!(deltas.last().expect("last delta"), &out.raw);
        assert_eq!(out.parsed.expect("parsed").replies.len(), 3);

        // 2. Error injection.
        fake.push_err(LlmError::Timeout);
        let err = fake
            .suggest(&reply_req, &mut |_| {}, &cancel)
            .expect_err("expected timeout");
        assert_eq!(err, LlmError::Timeout);

        // 3. Cancellation mid-stream.
        fake.push_action(
            FakeReplyAction::ok_chunks(
                vec!["part1".to_string(), "part2".to_string()],
                None,
                Usage::default(),
            )
            .with_chunk_delay(Duration::from_secs(5)),
        );
        let cancel2 = CancelToken::new();
        let cancel2_worker = cancel2.clone();
        let fake_worker = Arc::clone(&fake);
        let started = Instant::now();
        let handle = thread::spawn(move || {
            fake_worker.suggest(
                &ReplyRequest {
                    lines: vec!["hi".to_string()],
                    conversation: Some(Lang::En),
                    gloss: Lang::Ko,
                    prompt_context: None,
                },
                &mut |_| {},
                &cancel2_worker,
            )
        });
        thread::sleep(Duration::from_millis(30));
        cancel2.cancel();
        let res = handle.join().expect("join");
        assert_eq!(res, Err(LlmError::Cancelled));
        assert!(started.elapsed() < Duration::from_millis(500));
        assert_eq!(fake.call_count(), 3);
    }

    #[test]
    fn fake_translator_records_compose_requests_and_supports_scripted_compose_actions() {
        let fake = FakeTranslator::new();
        fake.push_compose_ok("Hold on a sec.");
        fake.push_compose_err(LlmError::Timeout);

        let req = ComposeRequest {
            text: "잠깐만".to_string(),
            context: vec!["Are you ready?".to_string()],
            source: Lang::Ko,
            target: Lang::En,
            prompt_context: None,
        };
        let cancel = CancelToken::new();

        let first = fake.compose(&req, &cancel).expect("scripted compose ok");
        assert_eq!(first.text, "Hold on a sec.");

        let second = fake
            .compose(&req, &cancel)
            .expect_err("scripted compose err");
        assert_eq!(second, LlmError::Timeout);

        let third = fake.compose(&req, &cancel).expect("default compose ok");
        assert_eq!(third.text, "[en] 잠깐만");

        assert_eq!(fake.compose_call_count(), 3);
        assert_eq!(fake.call_count(), 0);
        assert_eq!(fake.compose_requests()[0], req);

        fake.clear_compose_requests();
        assert_eq!(fake.compose_call_count(), 0);
    }
}
