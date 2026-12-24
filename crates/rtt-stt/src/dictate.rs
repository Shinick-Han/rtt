//! Single-utterance Soniox streaming dictation (`docs/dictate-plan.md` v5, section 2.3).

use crate::{
    soniox::SonioxProtocolState,
    stream::{status_code, writable, Provider},
    ws::{self, WsConnectError},
    SonioxLiveOptions, SonioxTranslation, DEFAULT_SONIOX_STT_MODEL,
};
use rtt_core::{SecretText, StopToken};
use rtt_session_core::SttAudioFrame;
use serde_json::Value;
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket};

const POLL: Duration = Duration::from_millis(20);
const CHUNK_SAMPLES: usize = 1600; // 100 ms at 16 kHz
const MAX_BUFFERED_FRAMES: usize = 750; // ~15 s cap during slow connect/backpressure
const DEFAULT_STALL_TIMEOUT: Duration = Duration::from_secs(15);

/// Options for one Soniox dictation utterance.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DictationOptions {
    /// Soniox real-time model name (empty uses [`DEFAULT_SONIOX_STT_MODEL`]).
    pub model: String,
    /// Optional domain/code vocabulary terms (capped by `SonioxProtocolState::init`).
    pub terms: Vec<String>,
    /// Optional Soniox target language code (e.g. `"en"`) for one-way translated dictation.
    pub translate_to: Option<&'static str>,
    /// Soniox `max_endpoint_delay_ms` (500 to 3000); `None` keeps the server default.
    pub max_endpoint_delay_ms: Option<u32>,
}

/// Finalized result of a single dictation utterance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictationResult {
    /// Final transcribed (or translated) text, trimmed and ready to inject.
    pub text: String,
    /// Total milliseconds of audio sent to Soniox.
    pub audio_ms: u64,
}

/// Failure or cancellation outcome for a dictation utterance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DictationError {
    /// Stopped by user cancellation (`StopToken` / `Ctrl+C`).
    Cancelled,
    /// Utterance failed before clean server finalization; must not be injected or submitted.
    Failed(String),
}

impl std::fmt::Display for DictationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("cancelled"),
            Self::Failed(msg) => f.write_str(msg),
        }
    }
}

/// Atomic transcript state delta emitted per Soniox message during streaming dictation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictationUpdate {
    /// Newly finalized text since the previous update (verbatim Soniox spacing).
    pub final_delta: String,
    /// Full current non-final tail after `final_delta` (empty when cleared).
    pub interim: String,
    /// `true` when `interim` is source-language fallback before translation arrives (`--to`).
    pub interim_is_source_fallback: bool,
    /// `true` on the terminal `"finished": true` server packet; `--live` defers applying it
    /// until `PendingUtterance::wait()` confirms clean capture and translation verification.
    pub is_final_packet: bool,
}

/// Accumulates strictly finalized Soniox tokens across an entire dictation utterance.
#[derive(Default)]
struct DictationAccumulator {
    translating: bool,
    final_out: String,
    saw_original_final: bool,
    saw_translation_final: bool,
    last_final_proc_ms: u64,
    last_total_proc_ms: u64,
    finished: bool,
    final_emitted_len: usize,
    /// Last sent `(interim, interim_is_source_fallback)`.
    last_interim: (String, bool),
}

impl DictationAccumulator {
    fn new(translating: bool) -> Self {
        Self {
            translating,
            ..Self::default()
        }
    }

    /// Processes one Soniox JSON message and returns `true` only if meaningful forward progress
    /// occurred (new final token, advancing audio processed timestamp, or `finished: true`).
    /// Text changes are also sent to `updates` when present.
    fn push_message(
        &mut self,
        msg: &Value,
        updates: Option<&mpsc::Sender<DictationUpdate>>,
    ) -> Result<bool, WsConnectError> {
        if let Some(code) = status_code(&msg["error_code"]) {
            return Err(WsConnectError::status(code));
        }
        if (!msg["error_code"].is_null() && msg["error_code"] != "")
            || msg["error_message"].as_str().is_some_and(|s| !s.is_empty())
        {
            return Err(WsConnectError::Transient(
                "Soniox transcription error".to_owned(),
            ));
        }

        let is_final_packet = msg["finished"] == true;
        let mut progressed = false;
        let mut msg_interim = String::new();
        let mut original_interim = String::new();

        if let Some(ms) = msg["final_audio_proc_ms"].as_u64() {
            if ms > self.last_final_proc_ms {
                self.last_final_proc_ms = ms;
                progressed = true;
            }
        }
        if let Some(ms) = msg["total_audio_proc_ms"].as_u64() {
            if ms > self.last_total_proc_ms {
                self.last_total_proc_ms = ms;
                progressed = true;
            }
        }

        if let Some(tokens) = msg["tokens"].as_array() {
            for token in tokens {
                let text = token["text"].as_str().ok_or("invalid Soniox token")?;
                if matches!(text, "<end>" | "<fin>") {
                    continue;
                }
                let is_final = token["is_final"].as_bool().ok_or("invalid Soniox token")?;
                let status = token["translation_status"].as_str().unwrap_or("none");
                if !is_final {
                    if updates.is_some() && !is_final_packet {
                        match (self.translating, status) {
                            (true, "original") => original_interim.push_str(text),
                            (true, "translation" | "none") => msg_interim.push_str(text),
                            (false, status) if status != "translation" => {
                                msg_interim.push_str(text)
                            }
                            _ => {}
                        }
                    }
                    continue;
                }
                let non_ws = !text.trim().is_empty();

                if !self.translating {
                    if status != "translation" {
                        self.final_out.push_str(text);
                        progressed = true;
                    }
                } else {
                    match status {
                        "translation" => {
                            self.final_out.push_str(text);
                            if non_ws {
                                self.saw_translation_final = true;
                            }
                            progressed = true;
                        }
                        "none" => {
                            self.final_out.push_str(text);
                            progressed = true;
                        }
                        "original" => {
                            if non_ws {
                                self.saw_original_final = true;
                            }
                            progressed = true;
                        }
                        _ => {}
                    }
                }
            }
        }

        if is_final_packet {
            self.finished = true;
            progressed = true;
        }
        if let Some(tx) = updates {
            // Until a translation arrives, preview the original speech instead.
            let interim = if msg_interim.is_empty() && !original_interim.is_empty() {
                (original_interim, true)
            } else {
                (msg_interim, false)
            };
            self.emit_updates(interim, is_final_packet, tx)?;
        }
        Ok(progressed)
    }

    /// Sends one update if text was finalized, `(interim, is_source_fallback)` changed, or this is
    /// the final packet. A dropped receiver is ignored because the final result is still returned
    /// to the caller.
    fn emit_updates(
        &mut self,
        interim: (String, bool),
        is_final_packet: bool,
        tx: &mpsc::Sender<DictationUpdate>,
    ) -> Result<(), WsConnectError> {
        let delta = &self.final_out[self.final_emitted_len..];
        // Consumers type deltas immediately, so reject raw CR/LF before sending any of it.
        if delta.contains('\r') || delta.contains('\n') {
            return Err(WsConnectError::Transient(
                "Transcribed text contains line breaks; skipped injection".to_owned(),
            ));
        }
        if !delta.is_empty() || interim != self.last_interim || is_final_packet {
            let _ = tx.send(DictationUpdate {
                final_delta: delta.to_owned(),
                interim: interim.0.clone(),
                interim_is_source_fallback: interim.1,
                is_final_packet,
            });
            self.final_emitted_len = self.final_out.len();
            self.last_interim = interim;
        }
        Ok(())
    }

    fn into_verified_text(self) -> Result<String, DictationError> {
        if !self.finished {
            return Err(DictationError::Failed(
                "Soniox ended before finalizing the utterance".to_owned(),
            ));
        }
        if self.translating && self.saw_original_final && !self.saw_translation_final {
            return Err(DictationError::Failed(
                "Soniox returned no translation for spoken text".to_owned(),
            ));
        }
        // Check raw CR/LF BEFORE trimming so leading/trailing line breaks cannot be stripped (F2).
        if self.final_out.contains('\r') || self.final_out.contains('\n') {
            return Err(DictationError::Failed(
                "Transcribed text contains line breaks; skipped injection".to_owned(),
            ));
        }
        Ok(self.final_out.trim().to_owned())
    }
}

fn format_ws_error(err: WsConnectError) -> DictationError {
    let msg = match err {
        WsConnectError::AuthRejected(code) => {
            format!("Soniox authorization rejected (HTTP {code})")
        }
        WsConnectError::Transient(reason) => reason,
        WsConnectError::MissingKey => "Soniox transcription error".to_owned(),
    };
    DictationError::Failed(msg)
}

fn push_buffered(
    buffered: &mut VecDeque<SttAudioFrame>,
    frame: SttAudioFrame,
) -> Result<(), DictationError> {
    if buffered.len() >= MAX_BUFFERED_FRAMES {
        return Err(DictationError::Failed(
            "Network backlog exceeded; utterance aborted to prevent audio loss".to_owned(),
        ));
    }
    buffered.push_back(frame);
    Ok(())
}

fn is_cancelled(app_stop: &StopToken, utterance_stop: &StopToken) -> bool {
    app_stop.is_stopped() || utterance_stop.is_stopped()
}

fn drain_available_audio(
    audio_rx: &Receiver<SttAudioFrame>,
    buffered: &mut VecDeque<SttAudioFrame>,
    audio_closed: &mut bool,
) -> Result<bool, DictationError> {
    if *audio_closed {
        return Ok(false);
    }
    loop {
        match audio_rx.try_recv() {
            Ok(frame) => push_buffered(buffered, frame)?,
            Err(mpsc::TryRecvError::Empty) => return Ok(false),
            Err(mpsc::TryRecvError::Disconnected) => {
                *audio_closed = true;
                return Ok(true);
            }
        }
    }
}

fn connect_while_buffering(
    api_key: SecretText,
    audio_rx: &Receiver<SttAudioFrame>,
    buffered: &mut VecDeque<SttAudioFrame>,
    app_stop: &StopToken,
    utterance_stop: &StopToken,
    stall_timeout: Duration,
) -> Result<(ws::WssSocket, bool), DictationError> {
    let mut audio_closed = false;
    let mut closed_at: Option<Instant> = None;
    let (tx, rx) = mpsc::sync_channel(0);
    thread::Builder::new()
        .name("rtt-dictate-ws".to_owned())
        .spawn(move || {
            let bearer = format!("Bearer {}", api_key.expose());
            let sock = ws::connect_wss(SonioxProtocolState::URL, &[("Authorization", &bearer)]);
            if let Err(mpsc::SendError(Ok(mut ws))) = tx.send(sock) {
                let _ = ws.close(None);
            }
        })
        .map_err(|e| {
            DictationError::Failed(format!("could not start Soniox connection thread: {e}"))
        })?;

    while !is_cancelled(app_stop, utterance_stop) {
        match rx.try_recv() {
            Ok(Ok(sock)) => return Ok((sock, audio_closed)),
            Ok(Err(err)) => return Err(format_ws_error(err)),
            Err(mpsc::TryRecvError::Disconnected) => {
                return Err(DictationError::Failed(
                    "Soniox connection interrupted".to_owned(),
                ));
            }
            Err(mpsc::TryRecvError::Empty) => {
                if audio_closed {
                    if closed_at.is_some_and(|t| t.elapsed() >= stall_timeout) {
                        return Err(DictationError::Failed(
                            "Soniox connection stalled after recording stopped".to_owned(),
                        ));
                    }
                    thread::sleep(POLL);
                } else {
                    match audio_rx.recv_timeout(POLL) {
                        Ok(frame) => push_buffered(buffered, frame)?,
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => {
                            audio_closed = true;
                            closed_at = Some(Instant::now());
                        }
                    }
                }
            }
        }
    }

    Err(DictationError::Cancelled)
}

/// Streams microphone frames from `audio_rx` to Soniox until `audio_rx` disconnects (recording
/// stopped) or either `app_stop` or `utterance_stop` is signalled, sends Soniox EOF (`""`), waits
/// for `"finished": true`, and returns the verified finalized utterance text.
pub fn transcribe_soniox_utterance(
    api_key: SecretText,
    options: &DictationOptions,
    audio_rx: Receiver<SttAudioFrame>,
    app_stop: &StopToken,
    utterance_stop: &StopToken,
) -> Result<DictationResult, DictationError> {
    transcribe_soniox_utterance_with_updates(
        api_key,
        options,
        audio_rx,
        app_stop,
        utterance_stop,
        None,
    )
}

/// Same as [`transcribe_soniox_utterance`], additionally sending each [`DictationUpdate`] to
/// `updates` as Soniox produces it. The sender is dropped when this function returns.
///
/// Deltas already sent are not retracted if the utterance later fails, so callers must still check
/// the returned result. With `updates` set, a line break fails the utterance as soon as it is
/// finalized instead of at the end.
pub fn transcribe_soniox_utterance_with_updates(
    api_key: SecretText,
    options: &DictationOptions,
    audio_rx: Receiver<SttAudioFrame>,
    app_stop: &StopToken,
    utterance_stop: &StopToken,
    updates: Option<mpsc::Sender<DictationUpdate>>,
) -> Result<DictationResult, DictationError> {
    let mut buffered = VecDeque::new();
    let (mut ws, audio_closed) = connect_while_buffering(
        api_key,
        &audio_rx,
        &mut buffered,
        app_stop,
        utterance_stop,
        DEFAULT_STALL_TIMEOUT,
    )?;

    let result = run_utterance_session(
        &mut ws,
        options,
        &audio_rx,
        &mut buffered,
        audio_closed,
        app_stop,
        utterance_stop,
        DEFAULT_STALL_TIMEOUT,
        updates.as_ref(),
    );
    let _ = ws.close(None);
    result
}

#[allow(clippy::too_many_arguments)]
fn run_utterance_session<S: Read + Write>(
    ws: &mut WebSocket<S>,
    options: &DictationOptions,
    audio_rx: &Receiver<SttAudioFrame>,
    buffered: &mut VecDeque<SttAudioFrame>,
    mut audio_closed: bool,
    app_stop: &StopToken,
    utterance_stop: &StopToken,
    stall_timeout: Duration,
    updates: Option<&mpsc::Sender<DictationUpdate>>,
) -> Result<DictationResult, DictationError> {
    let model = if options.model.is_empty() {
        DEFAULT_SONIOX_STT_MODEL
    } else {
        options.model.as_str()
    };
    let translation = match options.translate_to {
        Some(target) => SonioxTranslation::OneWay { target },
        None => SonioxTranslation::Off,
    };
    let live_opts = SonioxLiveOptions {
        translation,
        diarize: false,
    };
    let mut init = SonioxProtocolState::init(model, &options.terms, live_opts);
    if let Some(ms) = options.max_endpoint_delay_ms {
        init["max_endpoint_delay_ms"] = serde_json::json!(ms);
    }
    let mut pending_write =
        !writable(ws.send(Message::text(init.to_string()))).map_err(format_ws_error)?;

    let mut acc = DictationAccumulator::new(translation.is_active());
    let mut pcm_buf: Vec<f32> = Vec::with_capacity(CHUNK_SAMPLES * 2);
    let mut eof_sent = false;
    let mut eof_flushed = false;
    let mut audio_ms: u64 = 0;
    let mut last_io_progress = Instant::now();

    loop {
        if is_cancelled(app_stop, utterance_stop) {
            return Err(DictationError::Cancelled);
        }

        // 1. Drain any available server messages.
        for _ in 0..32 {
            match ws.read() {
                Ok(Message::Text(text)) => {
                    let msg: Value = serde_json::from_str(&text)
                        .map_err(|_| DictationError::Failed("invalid Soniox JSON".to_owned()))?;
                    if acc.push_message(&msg, updates).map_err(format_ws_error)? {
                        last_io_progress = Instant::now();
                    }
                    if acc.finished {
                        break;
                    }
                }
                Err(e) if ws::is_would_block(&e) => break,
                Ok(Message::Close(_)) => {
                    if acc.finished {
                        break;
                    }
                    return Err(DictationError::Failed(
                        "Soniox closed connection before finalizing".to_owned(),
                    ));
                }
                Err(e) => {
                    return Err(DictationError::Failed(format!(
                        "Soniox socket read failed: {e}"
                    )));
                }
                Ok(_) => {} // Ping/Pong/Binary frames do not refresh `last_io_progress`.
            }
        }
        if acc.finished {
            break;
        }

        // 2. Drive any pending socket write to completion without refreshing on idle flushes.
        if pending_write {
            if drain_available_audio(audio_rx, buffered, &mut audio_closed)? {
                // Anchor post-stop liveness even when audio closes during write backpressure (F4).
                last_io_progress = Instant::now();
            }
            if writable(ws.flush()).map_err(format_ws_error)? {
                pending_write = false;
                last_io_progress = Instant::now();
                if eof_sent {
                    eof_flushed = true;
                }
            } else {
                if audio_closed && last_io_progress.elapsed() >= stall_timeout {
                    return Err(DictationError::Failed(
                        "Soniox stream stalled while flushing audio".to_owned(),
                    ));
                }
                thread::sleep(POLL);
                continue;
            }
        }

        // 3. Send one 100 ms PCM chunk whenever ready (no extra pending queue).
        if pcm_buf.len() >= CHUNK_SAMPLES {
            let tail = pcm_buf.split_off(CHUNK_SAMPLES);
            let chunk = std::mem::replace(&mut pcm_buf, tail);
            let msg = SonioxProtocolState::audio(&chunk);
            pending_write = !writable(ws.send(msg)).map_err(format_ws_error)?;
            if !pending_write {
                last_io_progress = Instant::now();
            }
            audio_ms = audio_ms.saturating_add(100);
            continue;
        }

        // 4. Always drain pre-buffered frames first regardless of `audio_closed` (B1).
        if let Some(frame) = buffered.pop_front() {
            pcm_buf.extend_from_slice(&frame.samples_16k);
            continue;
        }

        // 5. While recording is still active, pull new audio frames.
        if !audio_closed {
            match audio_rx.recv_timeout(POLL) {
                Ok(frame) => pcm_buf.extend_from_slice(&frame.samples_16k),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    audio_closed = true;
                    // Anchor post-stop liveness at recording end (D8).
                    last_io_progress = Instant::now();
                }
            }
            continue;
        }

        // 6. Recording stopped and buffer drained: flush any trailing < 100 ms PCM chunk.
        if !pcm_buf.is_empty() {
            let tail = std::mem::take(&mut pcm_buf);
            let chunk_ms = ((tail.len() as u64) * 1000).div_ceil(16_000);
            let msg = SonioxProtocolState::audio(&tail);
            pending_write = !writable(ws.send(msg)).map_err(format_ws_error)?;
            if !pending_write {
                last_io_progress = Instant::now();
            }
            audio_ms = audio_ms.saturating_add(chunk_ms);
            continue;
        }

        // 7. Send Soniox EOF ("") once after all PCM is queued and flushed.
        if !eof_sent {
            if audio_ms == 0 {
                return Ok(DictationResult {
                    text: String::new(),
                    audio_ms: 0,
                });
            }
            eof_sent = true;
            pending_write =
                !writable(ws.send(Message::text(String::new()))).map_err(format_ws_error)?;
            if !pending_write {
                eof_flushed = true;
                last_io_progress = Instant::now();
            }
            continue;
        }

        // 8. Waiting for server `"finished": true` after EOF flushed.
        if last_io_progress.elapsed() >= stall_timeout {
            return Err(DictationError::Failed(
                "Soniox stream stalled waiting for finalization".to_owned(),
            ));
        }
        thread::sleep(POLL);
    }

    if is_cancelled(app_stop, utterance_stop) {
        return Err(DictationError::Cancelled);
    }
    if audio_ms > 0 && !eof_flushed {
        return Err(DictationError::Failed(
            "Soniox ended before EOF was flushed".to_owned(),
        ));
    }

    let text = acc.into_verified_text()?;
    Ok(DictationResult { text, audio_ms })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtt_core::Timestamp;
    use serde_json::json;
    use std::io;
    use std::net::{TcpListener, TcpStream};

    fn frame(ms: i64) -> SttAudioFrame {
        SttAudioFrame {
            at: Timestamp::from_millis(ms),
            samples_16k: [0.1; 320],
            voiced: true,
        }
    }

    fn loopback_ws(
        server_fn: impl FnOnce(WebSocket<TcpStream>) + Send + 'static,
    ) -> (WebSocket<TcpStream>, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            let (tcp, _) = listener.accept().expect("accept");
            let ws = tungstenite::accept(tcp).expect("ws accept");
            server_fn(ws);
        });
        let tcp = TcpStream::connect(addr).expect("connect");
        let (client_ws, _) = tungstenite::client(format!("ws://{addr}/transcribe-websocket"), tcp)
            .expect("ws client");
        client_ws
            .get_ref()
            .set_nonblocking(true)
            .expect("nonblocking");
        (client_ws, handle)
    }

    #[test]
    fn accumulator_ignores_interim_and_joins_final_korean_english_tokens() {
        let mut acc = DictationAccumulator::new(false);
        assert!(!acc
            .push_message(
                &json!({
                    "tokens": [{"text": "임시", "is_final": false}]
                }),
                None
            )
            .unwrap());
        assert!(acc
            .push_message(
                &json!({
                    "tokens": [
                        {"text": "그", "is_final": true},
                        {"text": " 코드", "is_final": true},
                        {"text": " 수정", "is_final": true},
                        {"text": "<end>", "is_final": true}
                    ]
                }),
                None
            )
            .unwrap());
        assert!(acc
            .push_message(
                &json!({
                    "tokens": [
                        {"text": " Please", "is_final": true},
                        {"text": " check", "is_final": true},
                        {"text": "<fin>", "is_final": true}
                    ],
                    "finished": true
                }),
                None
            )
            .unwrap());
        assert_eq!(
            acc.into_verified_text().unwrap(),
            "그 코드 수정 Please check"
        );
    }

    #[test]
    fn accumulator_one_way_translation_matches_phase0_mixed_tokens_and_rejects_missing() {
        // Real Phase 0 Soniox stt-rt-v6 token pattern (translation -> none -> translation).
        let mut acc = DictationAccumulator::new(true);
        acc.push_message(&json!({
            "tokens": [
                {"text": "그 코드를", "is_final": true, "translation_status": "original"},
                {"text": "Please refactor that code.", "is_final": true, "translation_status": "translation"},
                {"text": "<end>", "is_final": true, "translation_status": "none"},
                {"text": " Please check hot.rs.", "is_final": true, "translation_status": "none"},
                {"text": " 테스트해줘.", "is_final": true, "translation_status": "original"},
                {"text": " Please test it.", "is_final": true, "translation_status": "translation"}
            ],
            "finished": true
        }), None)
        .unwrap();
        assert_eq!(
            acc.into_verified_text().unwrap(),
            "Please refactor that code. Please check hot.rs. Please test it."
        );

        // P11: original + none with NO translation must fail.
        let mut missing = DictationAccumulator::new(true);
        missing
            .push_message(&json!({
                "tokens": [
                    {"text": "이 파일을 수정해줘", "is_final": true, "translation_status": "original"},
                    {"text": " hotkey.rs", "is_final": true, "translation_status": "none"}
                ],
                "finished": true
            }), None)
            .unwrap();
        assert!(matches!(
            missing.into_verified_text(),
            Err(DictationError::Failed(_))
        ));

        // Already target language (none only) succeeds cleanly.
        let mut same_lang = DictationAccumulator::new(true);
        same_lang
            .push_message(&json!({
                "tokens": [{"text": "check hotkey.rs", "is_final": true, "translation_status": "none"}],
                "finished": true
            }), None)
            .unwrap();
        assert_eq!(same_lang.into_verified_text().unwrap(), "check hotkey.rs");
    }

    #[test]
    fn b1_drains_buffered_frames_even_when_audio_closed_before_handshake() {
        let (mut client_ws, server) = loopback_ws(|mut ws| {
            let _init = ws.read().expect("init");
            let mut total_bytes = 0usize;
            loop {
                match ws.read().expect("frame") {
                    Message::Binary(b) => total_bytes += b.len(),
                    Message::Text(t) if t.is_empty() => break,
                    other => panic!("unexpected: {other:?}"),
                }
            }
            // 3 frames * 320 samples * 2 bytes = 1920 bytes (60 ms tail).
            assert_eq!(total_bytes, 1920);
            ws.send(Message::text(
                json!({"tokens": [{"text": "짧은 명령", "is_final": true}], "finished": true})
                    .to_string(),
            ))
            .unwrap();
        });

        let (_tx, rx) = mpsc::channel();
        drop(_tx);
        let mut buffered: VecDeque<SttAudioFrame> = [frame(0), frame(20), frame(40)].into();
        let res = run_utterance_session(
            &mut client_ws,
            &DictationOptions::default(),
            &rx,
            &mut buffered,
            true, // audio_closed ALREADY true before session started!
            &StopToken::new(),
            &StopToken::new(),
            Duration::from_secs(2),
            None,
        )
        .expect("short buffered utterance must succeed");
        server.join().unwrap();
        assert_eq!(res.text, "짧은 명령");
        assert_eq!(res.audio_ms, 60);
    }

    #[test]
    fn f2_accumulator_rejects_leading_trailing_and_embedded_newlines_before_trim() {
        for raw in ["hello\n", "\r\nhello", "hello\nworld", "hello\r", "\n"] {
            let mut acc = DictationAccumulator::new(false);
            acc.push_message(
                &json!({
                    "tokens": [{"text": raw, "is_final": true}],
                    "finished": true
                }),
                None,
            )
            .unwrap();
            assert!(
                matches!(acc.into_verified_text(), Err(DictationError::Failed(_))),
                "expected newline rejection for {raw:?}"
            );
        }

        let mut padded = DictationAccumulator::new(false);
        padded
            .push_message(
                &json!({
                    "tokens": [{"text": "  hello world  ", "is_final": true}],
                    "finished": true
                }),
                None,
            )
            .unwrap();
        assert_eq!(padded.into_verified_text().unwrap(), "hello world");

        let mut spaces = DictationAccumulator::new(false);
        spaces
            .push_message(
                &json!({
                    "tokens": [{"text": "   ", "is_final": true}],
                    "finished": true
                }),
                None,
            )
            .unwrap();
        assert_eq!(spaces.into_verified_text().unwrap(), "");
    }

    #[test]
    fn f4_independent_final_and_total_proc_ms_progress() {
        let mut acc = DictationAccumulator::new(false);
        assert!(acc
            .push_message(
                &json!({"final_audio_proc_ms": 760, "total_audio_proc_ms": 880}),
                None
            )
            .unwrap());
        assert!(acc
            .push_message(
                &json!({"final_audio_proc_ms": 860, "total_audio_proc_ms": 880}),
                None
            )
            .unwrap());
        assert!(!acc
            .push_message(
                &json!({"final_audio_proc_ms": 860, "total_audio_proc_ms": 880}),
                None
            )
            .unwrap());
    }

    #[test]
    fn b2_rejects_early_close_and_interim_only_without_finished() {
        let (mut client_ws, server) = loopback_ws(|mut ws| {
            let _init = ws.read().unwrap();
            loop {
                match ws.read().unwrap() {
                    Message::Binary(_) => {}
                    Message::Text(t) if t.is_empty() => break,
                    _ => {}
                }
            }
            ws.send(Message::text(
                json!({"tokens": [{"text": "미확정", "is_final": false}]}).to_string(),
            ))
            .unwrap();
            ws.close(None).unwrap();
        });

        let (tx, rx) = mpsc::channel();
        for i in 0..5 {
            tx.send(frame(i * 20)).unwrap();
        }
        drop(tx);

        let err = run_utterance_session(
            &mut client_ws,
            &DictationOptions::default(),
            &rx,
            &mut VecDeque::new(),
            false,
            &StopToken::new(),
            &StopToken::new(),
            Duration::from_secs(2),
            None,
        )
        .unwrap_err();
        server.join().unwrap();
        assert!(matches!(err, DictationError::Failed(_)));
    }

    #[test]
    fn d8_empty_responses_and_pings_do_not_reset_stall_timeout() {
        let (mut client_ws, server) = loopback_ws(|mut ws| {
            let _init = ws.read().unwrap();
            loop {
                match ws.read().unwrap() {
                    Message::Binary(_) => {}
                    Message::Text(t) if t.is_empty() => break,
                    _ => {}
                }
            }
            // Keep connection alive past the stall timeout while spamming Pings and empty frames.
            for _ in 0..20 {
                if ws.send(Message::Ping(vec![1, 2].into())).is_err() {
                    break;
                }
                if ws
                    .send(Message::text(json!({"tokens": []}).to_string()))
                    .is_err()
                {
                    break;
                }
                thread::sleep(Duration::from_millis(25));
            }
        });

        let (tx, rx) = mpsc::channel();
        for i in 0..5 {
            tx.send(frame(i * 20)).unwrap();
        }
        drop(tx);

        let started = Instant::now();
        let err = run_utterance_session(
            &mut client_ws,
            &DictationOptions::default(),
            &rx,
            &mut VecDeque::new(),
            false,
            &StopToken::new(),
            &StopToken::new(),
            Duration::from_millis(120),
            None,
        )
        .unwrap_err();
        let elapsed = started.elapsed();
        let _ = server.join();
        assert!(
            matches!(err, DictationError::Failed(ref msg) if msg.contains("stalled")),
            "expected stall error, got {err:?}"
        );
        assert!(
            elapsed < Duration::from_secs(1),
            "stall must trigger promptly despite Ping/empty responses ({elapsed:?})"
        );
    }

    #[test]
    fn b3_stop_token_cancels_within_500ms() {
        let (mut client_ws, server) = loopback_ws(|mut ws| {
            let _init = ws.read().unwrap();
            thread::sleep(Duration::from_millis(400));
            let _ = ws.close(None);
        });

        let (_tx, rx) = mpsc::channel();
        let stop = StopToken::new();
        let stop_clone = stop.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(60));
            stop_clone.stop();
        });

        let started = Instant::now();
        let err = run_utterance_session(
            &mut client_ws,
            &DictationOptions::default(),
            &rx,
            &mut VecDeque::new(),
            false,
            &stop,
            &StopToken::new(),
            Duration::from_secs(5),
            None,
        )
        .unwrap_err();
        assert_eq!(err, DictationError::Cancelled);
        assert!(started.elapsed() < Duration::from_millis(500));
        let _ = server.join();
    }

    #[test]
    fn f1_utterance_stop_cancels_within_500ms_without_stopping_app() {
        let (mut client_ws, server) = loopback_ws(|mut ws| {
            let _init = ws.read().unwrap();
            thread::sleep(Duration::from_millis(400));
            let _ = ws.close(None);
        });

        let (_tx, rx) = mpsc::channel();
        let app_stop = StopToken::new();
        let utterance_stop = StopToken::new();
        let u_clone = utterance_stop.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(60));
            u_clone.stop();
        });

        let started = Instant::now();
        let err = run_utterance_session(
            &mut client_ws,
            &DictationOptions::default(),
            &rx,
            &mut VecDeque::new(),
            false,
            &app_stop,
            &utterance_stop,
            Duration::from_secs(5),
            None,
        )
        .unwrap_err();
        assert_eq!(err, DictationError::Cancelled);
        assert!(started.elapsed() < Duration::from_millis(500));
        assert!(!app_stop.is_stopped());
        let _ = server.join();
    }

    /// Controlled-backpressure mock stream that triggers `WouldBlock` strictly on the targeted
    /// client WebSocket frame opcode (`0x82` = binary PCM, `0x81 0x80` len 6 = empty text EOF).
    struct FlakyWriteStream {
        inner: TcpStream,
        pcm_blocks_left: usize,
        eof_blocks_left: usize,
        pcm_blocks_hit: usize,
        eof_blocks_hit: usize,
        block_pcm_flag: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    }

    impl FlakyWriteStream {
        fn new(inner: TcpStream) -> Self {
            Self {
                inner,
                pcm_blocks_left: 0,
                eof_blocks_left: 0,
                pcm_blocks_hit: 0,
                eof_blocks_hit: 0,
                block_pcm_flag: None,
            }
        }

        fn should_block_frame(&mut self, buf: &[u8]) -> bool {
            let is_pcm = buf.first() == Some(&0x82);
            let is_eof = buf.len() == 6 && buf[0] == 0x81 && buf[1] == 0x80;
            if is_pcm {
                if let Some(flag) = &self.block_pcm_flag {
                    if flag.load(std::sync::atomic::Ordering::Acquire) {
                        self.pcm_blocks_hit += 1;
                        return true;
                    }
                }
                if self.pcm_blocks_left > 0 {
                    self.pcm_blocks_left -= 1;
                    self.pcm_blocks_hit += 1;
                    return true;
                }
            }
            if is_eof && self.eof_blocks_left > 0 {
                self.eof_blocks_left -= 1;
                self.eof_blocks_hit += 1;
                return true;
            }
            false
        }
    }

    impl Read for FlakyWriteStream {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.inner.read(buf)
        }
    }

    impl Write for FlakyWriteStream {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if self.should_block_frame(buf) {
                return Err(io::Error::from(io::ErrorKind::WouldBlock));
            }
            self.inner.write(buf)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.inner.flush()
        }
    }

    #[test]
    fn b7_would_block_on_pcm_and_eof_flushes_without_duplicating_audio() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(tcp).unwrap();
            let _init = ws.read().unwrap();
            let mut total_bytes = 0usize;
            loop {
                match ws.read().unwrap() {
                    Message::Binary(b) => total_bytes += b.len(),
                    Message::Text(t) if t.is_empty() => break,
                    other => panic!("unexpected: {other:?}"),
                }
            }
            // Exactly 10 frames = 200 ms = 6400 bytes, ZERO duplication.
            assert_eq!(total_bytes, 6400);
            ws.send(Message::text(
                json!({"tokens": [{"text": "역압 통과", "is_final": true}], "finished": true})
                    .to_string(),
            ))
            .unwrap();
        });

        let tcp = TcpStream::connect(addr).unwrap();
        let (mut client_ws, _) = tungstenite::client(
            format!("ws://{addr}/transcribe-websocket"),
            FlakyWriteStream::new(tcp),
        )
        .unwrap();
        client_ws.get_ref().inner.set_nonblocking(true).unwrap();
        client_ws.get_mut().pcm_blocks_left = 2;
        client_ws.get_mut().eof_blocks_left = 2;

        let (tx, rx) = mpsc::channel();
        for i in 0..10 {
            tx.send(frame(i * 20)).unwrap();
        }
        drop(tx);

        let res = run_utterance_session(
            &mut client_ws,
            &DictationOptions::default(),
            &rx,
            &mut VecDeque::new(),
            false,
            &StopToken::new(),
            &StopToken::new(),
            Duration::from_secs(2),
            None,
        )
        .expect("backpressure should flush cleanly without duplicates");
        server.join().unwrap();
        assert_eq!(client_ws.get_ref().pcm_blocks_hit, 2);
        assert_eq!(client_ws.get_ref().eof_blocks_hit, 2);
        assert_eq!(res.text, "역압 통과");
        assert_eq!(res.audio_ms, 200);
    }

    #[test]
    fn f4_closing_audio_during_pcm_would_block_resets_stall_anchor() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(tcp).unwrap();
            let _init = ws.read().unwrap();
            loop {
                match ws.read().unwrap() {
                    Message::Binary(_) => {}
                    Message::Text(t) if t.is_empty() => break,
                    other => panic!("unexpected: {other:?}"),
                }
            }
            ws.send(Message::text(
                json!({"tokens": [{"text": "anchor ok", "is_final": true}], "finished": true})
                    .to_string(),
            ))
            .unwrap();
        });

        let block_flag = Arc::new(AtomicBool::new(true));
        let tcp = TcpStream::connect(addr).unwrap();
        let (mut client_ws, _) = tungstenite::client(
            format!("ws://{addr}/transcribe-websocket"),
            FlakyWriteStream::new(tcp),
        )
        .unwrap();
        client_ws.get_ref().inner.set_nonblocking(true).unwrap();
        client_ws.get_mut().block_pcm_flag = Some(block_flag.clone());

        let (tx, rx) = mpsc::channel();
        for i in 0..5 {
            tx.send(frame(i * 20)).unwrap();
        }
        // Keep PCM write blocked past stall_timeout (120ms) while recording is still active,
        // then stop recording (drop tx), keep blocked briefly (<120ms), then unblock.
        let releaser = thread::spawn(move || {
            thread::sleep(Duration::from_millis(160));
            drop(tx);
            thread::sleep(Duration::from_millis(40));
            block_flag.store(false, Ordering::Release);
        });

        let res = run_utterance_session(
            &mut client_ws,
            &DictationOptions::default(),
            &rx,
            &mut VecDeque::new(),
            false,
            &StopToken::new(),
            &StopToken::new(),
            Duration::from_millis(120),
            None,
        )
        .expect("closing audio during write backpressure must reset stall timer");
        releaser.join().unwrap();
        server.join().unwrap();
        assert!(client_ws.get_ref().pcm_blocks_hit > 0);
        assert_eq!(res.text, "anchor ok");
    }

    #[test]
    fn init_payload_includes_max_endpoint_delay_only_when_set() {
        for (delay, expected) in [(Some(500), Some(json!(500))), (None, None)] {
            let (init_tx, init_rx) = mpsc::channel();
            let (mut client_ws, server) = loopback_ws(move |mut ws| {
                let init = ws.read().unwrap().into_text().unwrap();
                init_tx.send(init.to_string()).unwrap();
                // Hold the socket open until the client is done.
                while ws.read().is_ok() {}
            });
            let (audio_tx, audio_rx) = mpsc::channel();
            drop(audio_tx);
            run_utterance_session(
                &mut client_ws,
                &DictationOptions {
                    max_endpoint_delay_ms: delay,
                    ..DictationOptions::default()
                },
                &audio_rx,
                &mut VecDeque::new(),
                true,
                &StopToken::new(),
                &StopToken::new(),
                Duration::from_secs(2),
                None,
            )
            .unwrap();
            drop(client_ws);
            server.join().unwrap();
            let init: Value = serde_json::from_str(&init_rx.recv().unwrap()).unwrap();
            assert_eq!(init.get("max_endpoint_delay_ms"), expected.as_ref());
        }
    }

    fn update(final_delta: &str, interim: &str) -> DictationUpdate {
        DictationUpdate {
            final_delta: final_delta.to_owned(),
            interim: interim.to_owned(),
            interim_is_source_fallback: false,
            is_final_packet: false,
        }
    }

    fn source_fallback(interim: &str) -> DictationUpdate {
        DictationUpdate {
            interim_is_source_fallback: true,
            ..update("", interim)
        }
    }

    fn final_packet(final_delta: &str) -> DictationUpdate {
        DictationUpdate {
            is_final_packet: true,
            ..update(final_delta, "")
        }
    }

    #[test]
    fn updates_emit_final_deltas_in_order_with_verbatim_spacing() {
        let (tx, rx) = mpsc::channel();
        let mut acc = DictationAccumulator::new(false);
        for tokens in [
            json!([{"text": " 그", "is_final": true}, {"text": " 코드", "is_final": true}]),
            json!([]),
            json!([{"text": "를  ", "is_final": true}, {"text": "<end>", "is_final": true}]),
            json!([{"text": " fix", "is_final": true}, {"text": "<fin>", "is_final": true}]),
        ] {
            acc.push_message(&json!({"tokens": tokens}), Some(&tx))
                .unwrap();
        }
        acc.push_message(&json!({"finished": true}), Some(&tx))
            .unwrap();
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            [
                update(" 그 코드", ""),
                update("를  ", ""),
                update(" fix", ""),
                final_packet(""),
            ]
        );
        assert_eq!(acc.into_verified_text().unwrap(), "그 코드를   fix");
    }

    #[test]
    fn updates_dedupe_interim_and_clear_it_when_finalized() {
        let (tx, rx) = mpsc::channel();
        let mut acc = DictationAccumulator::new(false);
        let preview = json!({"tokens": [
            {"text": "안녕", "is_final": false},
            {"text": "<end>", "is_final": false}
        ]});
        // Interim text is not progress, so it must not refresh the stall timer.
        assert!(!acc.push_message(&preview, Some(&tx)).unwrap());
        assert!(!acc.push_message(&preview, Some(&tx)).unwrap());
        acc.push_message(
            &json!({"tokens": [
                {"text": "안녕", "is_final": true},
                {"text": "하세요", "is_final": false}
            ]}),
            Some(&tx),
        )
        .unwrap();
        acc.push_message(
            &json!({"tokens": [{"text": "하세요", "is_final": true}], "finished": true}),
            Some(&tx),
        )
        .unwrap();
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            [
                update("", "안녕"),
                // Final and interim text from one message arrive together.
                update("안녕", "하세요"),
                final_packet("하세요"),
            ]
        );
        assert_eq!(acc.into_verified_text().unwrap(), "안녕하세요");
    }

    #[test]
    fn final_packet_drops_leftover_interim_tokens() {
        for (translating, status) in [(false, "none"), (true, "original"), (true, "translation")] {
            let (tx, rx) = mpsc::channel();
            let mut acc = DictationAccumulator::new(translating);
            acc.push_message(
                &json!({
                    "tokens": [
                        {"text": "ok", "is_final": true, "translation_status": "none"},
                        {"text": "left", "is_final": false, "translation_status": status}
                    ],
                    "finished": true
                }),
                Some(&tx),
            )
            .unwrap();
            assert_eq!(rx.try_iter().collect::<Vec<_>>(), [final_packet("ok")]);
        }
    }

    #[test]
    fn updates_reject_line_breaks_before_trim_without_emitting_the_delta() {
        for raw in ["\n", " next\r", "\r\nnext", "a\nb"] {
            let (tx, rx) = mpsc::channel();
            let mut acc = DictationAccumulator::new(false);
            acc.push_message(
                &json!({"tokens": [{"text": "ok", "is_final": true}]}),
                Some(&tx),
            )
            .unwrap();
            let err = acc
                .push_message(
                    &json!({"tokens": [
                        {"text": raw, "is_final": true},
                        {"text": "later", "is_final": false}
                    ]}),
                    Some(&tx),
                )
                .unwrap_err();
            assert!(matches!(err, WsConnectError::Transient(_)), "{raw:?}");
            assert_eq!(rx.try_iter().collect::<Vec<_>>(), [update("ok", "")]);
        }
    }

    #[test]
    fn session_streams_updates_and_fails_early_on_a_line_break() {
        let (mut client_ws, server) = loopback_ws(|mut ws| {
            let _init = ws.read().unwrap();
            for text in ["first", " second\n"] {
                let msg = json!({"tokens": [{"text": text, "is_final": true}]});
                ws.send(Message::text(msg.to_string())).unwrap();
            }
            // Hold the socket open until the client gives up.
            while ws.read().is_ok() {}
        });
        // The recording is still active (`_audio_tx` alive), so only the line break can end this.
        let (_audio_tx, audio_rx) = mpsc::channel();
        let (tx, rx) = mpsc::channel();
        let err = run_utterance_session(
            &mut client_ws,
            &DictationOptions::default(),
            &audio_rx,
            &mut VecDeque::new(),
            false,
            &StopToken::new(),
            &StopToken::new(),
            Duration::from_secs(2),
            Some(&tx),
        )
        .unwrap_err();
        drop(client_ws);
        server.join().unwrap();
        assert_eq!(
            err,
            DictationError::Failed(
                "Transcribed text contains line breaks; skipped injection".to_owned()
            )
        );
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [update("first", "")]);
    }

    #[test]
    fn updates_in_translation_mode_preview_original_but_only_finalize_target_text() {
        let (tx, rx) = mpsc::channel();
        let mut acc = DictationAccumulator::new(true);
        for tokens in [
            // Only the original is known yet: preview it.
            json!([{"text": "고쳐줘", "is_final": false, "translation_status": "original"}]),
            // A translation preview replaces the original one.
            json!([
                {"text": "고쳐줘", "is_final": true, "translation_status": "original"},
                {"text": " 지금", "is_final": false, "translation_status": "original"},
                {"text": "Fix it", "is_final": false, "translation_status": "translation"}
            ]),
            json!([{"text": "Fix it.", "is_final": true, "translation_status": "translation"}]),
        ] {
            acc.push_message(&json!({"tokens": tokens}), Some(&tx))
                .unwrap();
        }
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            [
                source_fallback("고쳐줘"),
                update("", "Fix it"),
                update("Fix it.", ""),
            ]
        );

        // Identical spelling still re-emits when the fallback flag flips.
        let mut same_text = DictationAccumulator::new(true);
        for status in ["original", "original", "translation", "none"] {
            let token = json!({"text": "README", "is_final": false, "translation_status": status});
            same_text
                .push_message(&json!({"tokens": [token]}), Some(&tx))
                .unwrap();
        }
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            [source_fallback("README"), update("", "README")]
        );

        // Streaming the `none` part does not excuse a missing translation.
        let mut missing = DictationAccumulator::new(true);
        missing
            .push_message(
                &json!({
                    "tokens": [
                        {"text": "수정해줘", "is_final": true, "translation_status": "original"},
                        {"text": " hotkey.rs", "is_final": true, "translation_status": "none"}
                    ],
                    "finished": true
                }),
                Some(&tx),
            )
            .unwrap();
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            [final_packet(" hotkey.rs")]
        );
        assert!(matches!(
            missing.into_verified_text(),
            Err(DictationError::Failed(_))
        ));
    }
}
