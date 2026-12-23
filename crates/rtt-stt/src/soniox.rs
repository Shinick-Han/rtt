use super::{
    Details, KeyProvider, Output, SonioxLiveOptions, SonioxOptionsProvider, SonioxTranslation,
    StreamMeta, SttConfig, Turn, Window, DEFAULT_SONIOX_STT_MODEL,
};
use crate::{
    audio::f32_to_i16,
    stream::{Provider, Source},
    ws::WsConnectError,
};
use rtt_core::{CaptionSink, CaptionSource, Clock, Phase, SecretText, StopToken, Timestamp};
use rtt_session_core::SttAudioFrame;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{mpsc::Receiver, Arc};
use tungstenite::Message;

/// Streaming caption source backed by Soniox real-time transcription.
pub struct SonioxSttSource(Source);

impl SonioxSttSource {
    /// Creates a source driven by 16 kHz capture frames and the session clock.
    pub fn new(
        api_key: SecretText,
        config: SttConfig,
        audio_rx: Receiver<SttAudioFrame>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self(Source::new(api_key, config, audio_rx, clock))
    }

    /// Creates a source that follows key and option changes and tags sentences with their stream.
    pub fn new_live(
        key: KeyProvider,
        config: SttConfig,
        audio_rx: Receiver<SttAudioFrame>,
        clock: Arc<dyn Clock>,
        options: SonioxOptionsProvider,
        meta: StreamMeta,
    ) -> Self {
        let mut source = Source::new_with_key_provider(key, config, audio_rx, clock);
        source.options = options;
        source.meta = meta;
        Self(source)
    }
}

impl CaptionSource for SonioxSttSource {
    fn run(self: Box<Self>, sink: CaptionSink, stop: StopToken) {
        self.0.run::<SonioxProtocolState>(sink, stop);
    }
}

type Span = (u64, u64);

fn union(a: Option<Span>, b: Option<Span>) -> Option<Span> {
    match (a, b) {
        (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.max(b.1))),
        _ => a.or(b),
    }
}

/// One speaker's turn: finalized text plus the interim tail replaced by each response.
#[derive(Default)]
struct Utterance {
    turn: Turn,
    speaker: Option<String>,
    start: Option<Timestamp>,
    /// Fixed once closed, so a late translation does not move it.
    window: Option<Window>,
    final_buf: String,
    interim: String,
    final_span: Option<Span>,
    interim_span: Option<Span>,
    trans_final_buf: String,
    trans_interim: String,
    languages: BTreeMap<String, usize>,
}

impl Utterance {
    fn emit(&mut self, phase: Phase, out: &mut Output<'_>) {
        let Some(start) = self.start else { return };
        let text = format!("{}{}", self.final_buf, self.interim);
        let translation = format!("{}{}", self.trans_final_buf, self.trans_interim);
        let source_speaker = self
            .speaker
            .as_ref()
            .map(|s| format!("{}:{}:{s}", out.meta.speaker_prefix, out.conn.id));
        let window = self.window.unwrap_or_else(|| {
            union(self.final_span, self.interim_span)
                .and_then(|span| out.conn.anchors.window(span))
                .unwrap_or((start, out.now))
        });
        if phase == Phase::Closed {
            self.window = Some(window);
        }
        let details = Details {
            window: Some(window),
            lang: self
                .languages
                .iter()
                .max_by_key(|(_, n)| *n)
                .map(|(s, _)| s.as_str()),
            translation: Some(translation.trim()).filter(|s| !s.is_empty()),
            source_speaker: source_speaker.as_deref(),
        };
        self.turn.emit(&text, phase, details, out);
    }

    fn clear_interim(&mut self) {
        self.interim.clear();
        self.interim_span = None;
    }

    fn has_final_text(&self) -> bool {
        !self.final_buf.trim().is_empty()
    }
}

#[derive(Default)]
pub(crate) struct SonioxProtocolState {
    current: Utterance,
    /// Each speaker's last closed turn, which may still receive its translation.
    last_closed: BTreeMap<Option<String>, Utterance>,
}

impl SonioxProtocolState {
    fn emit_late_translations(&mut self, out: &mut Output<'_>) {
        for closed in self.last_closed.values_mut() {
            closed.emit(Phase::Closed, out);
        }
    }

    fn finish(&mut self, out: &mut Output<'_>) {
        self.emit_late_translations(out);
        let mut done = std::mem::take(&mut self.current);
        if done.turn.0.is_empty() {
            done.emit(Phase::Open, out);
        }
        if done.has_final_text() {
            done.clear_interim();
        }
        done.emit(Phase::Closed, out);
        if !done.turn.0.is_empty() {
            self.last_closed.insert(done.speaker.clone(), done);
        }
    }

    fn original(&mut self, text: &str, is_final: bool, token: &Value, out: &mut Output<'_>) {
        let speaker = token["speaker"].as_str();
        let switched = speaker.is_some() && speaker != self.current.speaker.as_deref();
        // Interim speaker labels fluctuate, so only finalized ones split a turn.
        if is_final && switched && self.current.has_final_text() {
            self.finish(out);
        }
        let turn = &mut self.current;
        if switched && (is_final || (!turn.has_final_text() && turn.interim.trim().is_empty())) {
            turn.speaker = speaker.map(str::to_owned);
        }
        if !text.trim().is_empty() {
            turn.start.get_or_insert(out.now);
        }
        let span = token["start_ms"].as_u64().zip(token["end_ms"].as_u64());
        if is_final {
            turn.final_buf.push_str(text);
            turn.final_span = union(turn.final_span, span);
            let weight = text.chars().filter(|c| !c.is_whitespace()).count();
            if let Some(lang) = token["language"].as_str().filter(|_| weight > 0) {
                *turn.languages.entry(lang.into()).or_default() += weight;
            }
        } else {
            turn.interim.push_str(text);
            turn.interim_span = union(turn.interim_span, span);
        }
    }

    fn translation(&mut self, text: &str, is_final: bool, token: &Value) {
        let speaker = token["speaker"].as_str().map(str::to_owned);
        let late = !self.current.has_final_text() || self.current.speaker != speaker;
        let turn = match self.last_closed.get_mut(&speaker) {
            Some(closed) if late => closed,
            _ => &mut self.current,
        };
        if is_final {
            turn.trans_final_buf.push_str(text);
        } else {
            turn.trans_interim.push_str(text);
        }
    }
}

impl Provider for SonioxProtocolState {
    const MODEL: &'static str = DEFAULT_SONIOX_STT_MODEL;
    const URL: &'static str = "wss://stt-rt.soniox.com/transcribe-websocket";

    fn init(model: &str, terms: &[String], options: SonioxLiveOptions) -> Value {
        let terms = &terms[..terms.len().min(super::MAX_STT_TERMS)];
        let mut config = json!({"model":model,"audio_format":"pcm_s16le","sample_rate":16000,
            "num_channels":1,"language_hints":["ko","en"],"enable_endpoint_detection":true,
            "enable_language_identification":true});
        if !terms.is_empty() {
            config["context"] = json!({"terms":terms});
        }
        if options.diarize {
            config["enable_speaker_diarization"] = json!(true);
        }
        match options.translation {
            SonioxTranslation::Off => {}
            SonioxTranslation::OneWay { target } => {
                config["translation"] = json!({"type":"one_way","target_language":target});
            }
            SonioxTranslation::TwoWay { lang_a, lang_b } => {
                config["translation"] =
                    json!({"type":"two_way","language_a":lang_a,"language_b":lang_b});
            }
        }
        config
    }

    fn audio(samples: &[f32]) -> Message {
        Message::binary(super::stream::le_bytes(f32_to_i16(samples)))
    }

    fn receive(&mut self, msg: Value, out: &mut Output<'_>) -> Result<(), WsConnectError> {
        if let Some(code) = super::stream::status_code(&msg["error_code"]) {
            return Err(WsConnectError::status(code));
        }
        if (!msg["error_code"].is_null() && msg["error_code"] != "")
            || msg["error_message"].as_str().is_some_and(|s| !s.is_empty())
        {
            return Err("Soniox transcription failed".into());
        }
        if let Some(tokens) = msg["tokens"].as_array() {
            let mut replace_orig_tail = true;
            let mut replace_trans_tail = true;
            for token in tokens {
                let text = token["text"].as_str().ok_or("invalid Soniox token")?;
                if matches!(text, "<end>" | "<fin>") {
                    self.finish(out);
                    continue;
                }
                let is_final = token["is_final"].as_bool().ok_or("invalid Soniox token")?;
                if token["translation_status"] == "translation" {
                    if std::mem::take(&mut replace_trans_tail) {
                        self.current.trans_interim.clear();
                        for closed in self.last_closed.values_mut() {
                            closed.trans_interim.clear();
                        }
                    }
                    self.translation(text, is_final, token);
                } else {
                    if std::mem::take(&mut replace_orig_tail) {
                        self.current.clear_interim();
                    }
                    self.original(text, is_final, token, out);
                }
            }
        }
        self.emit_late_translations(out);
        self.current.emit(Phase::Open, out);
        if msg["finished"] == true {
            self.finish(out);
        }
        Ok(())
    }

    fn flush_open(&mut self, out: &mut Output<'_>) {
        self.finish(out);
    }
}
