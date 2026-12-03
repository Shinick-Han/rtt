use super::{Output, SttConfig, Turn, DEFAULT_SONIOX_STT_MODEL};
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
}

impl CaptionSource for SonioxSttSource {
    fn run(self: Box<Self>, sink: CaptionSink, stop: StopToken) {
        self.0.run::<SonioxProtocolState>(sink, stop);
    }
}

#[derive(Default)]
pub(crate) struct SonioxProtocolState {
    turn: Turn,
    start: Option<Timestamp>,
    final_buf: String,
    interim: String,
    languages: BTreeMap<String, usize>,
}

impl SonioxProtocolState {
    fn emit(&mut self, phase: Phase, out: &mut Output<'_>) {
        let Some(start) = self.start else { return };
        let text = format!("{}{}", self.final_buf, self.interim);
        let lang = self
            .languages
            .iter()
            .max_by_key(|(_, n)| *n)
            .map(|(s, _)| s.as_str());
        self.turn
            .emit(&text, phase, Some((start, out.now)), lang, out);
    }

    fn finish(&mut self, out: &mut Output<'_>) {
        if self.turn.0.is_empty() {
            self.emit(Phase::Open, out);
        }
        if !self.final_buf.trim().is_empty() {
            self.interim.clear();
        }
        self.emit(Phase::Closed, out);
        *self = Self::default();
    }
}

impl Provider for SonioxProtocolState {
    const MODEL: &'static str = DEFAULT_SONIOX_STT_MODEL;
    const URL: &'static str = "wss://stt-rt.soniox.com/transcribe-websocket";

    fn init(model: &str, terms: &[String]) -> Value {
        let terms = &terms[..terms.len().min(super::MAX_STT_TERMS)];
        let mut config = json!({"model":model,"audio_format":"pcm_s16le","sample_rate":16000,
            "num_channels":1,"language_hints":["ko","en"],"enable_endpoint_detection":true,
            "enable_language_identification":true});
        if !terms.is_empty() {
            config["context"] = json!({"terms":terms});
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
            let mut replace_tail = true;
            for token in tokens {
                let text = token["text"].as_str().ok_or("invalid Soniox token")?;
                if matches!(text, "<end>" | "<fin>") {
                    self.finish(out);
                } else {
                    if std::mem::take(&mut replace_tail) {
                        self.interim.clear();
                    }
                    if !text.trim().is_empty() {
                        self.start.get_or_insert(out.now);
                    }
                    if token["is_final"].as_bool().ok_or("invalid Soniox token")? {
                        self.final_buf.push_str(text);
                        let weight = text.chars().filter(|c| !c.is_whitespace()).count();
                        if let Some(lang) = token["language"].as_str().filter(|_| weight > 0) {
                            *self.languages.entry(lang.into()).or_default() += weight;
                        }
                    } else {
                        self.interim.push_str(text);
                    }
                }
            }
        }
        self.emit(Phase::Open, out);
        if msg["finished"] == true {
            self.finish(out);
        }
        Ok(())
    }
}
