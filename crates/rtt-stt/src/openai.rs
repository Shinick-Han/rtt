use super::{
    Details, KeyProvider, Output, SonioxLiveOptions, StreamMeta, SttConfig, Turn, Window,
    DEFAULT_OPENAI_STT_MODEL,
};
use crate::{
    audio::upsample_16k_to_24k,
    stream::{Provider, Source},
    ws::WsConnectError,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use rtt_core::{CaptionSink, CaptionSource, Clock, Phase, SecretText, StopToken, Timestamp};
use rtt_session_core::SttAudioFrame;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{mpsc::Receiver, Arc};
use tungstenite::Message;

/// Streaming caption source backed by OpenAI Realtime transcription.
pub struct OpenAiSttSource(Source);

impl OpenAiSttSource {
    /// Creates a source driven by 16 kHz capture frames and the session clock.
    pub fn new(
        api_key: SecretText,
        config: SttConfig,
        audio_rx: Receiver<SttAudioFrame>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self(Source::new(api_key, config, audio_rx, clock))
    }

    /// Creates a source that follows key changes and tags sentences with their stream.
    pub fn new_live(
        key: KeyProvider,
        config: SttConfig,
        audio_rx: Receiver<SttAudioFrame>,
        clock: Arc<dyn Clock>,
        meta: StreamMeta,
    ) -> Self {
        let mut source = Source::new_with_key_provider(key, config, audio_rx, clock);
        source.meta = meta;
        Self(source)
    }
}

impl CaptionSource for OpenAiSttSource {
    fn run(self: Box<Self>, sink: CaptionSink, stop: StopToken) {
        self.0.run::<OpenAiProtocolState>(sink, stop);
    }
}

#[derive(Default)]
struct Item {
    turn: Turn,
    text: String,
    window: Option<Window>,
}

#[derive(Default)]
pub(crate) struct OpenAiProtocolState {
    start: Option<Timestamp>,
    stop: Option<Timestamp>,
    items: HashMap<String, Item>,
}

fn before(now: Timestamp, ms: i64) -> Timestamp {
    Timestamp(now.0.saturating_sub(ms).max(0))
}

impl Provider for OpenAiProtocolState {
    const MODEL: &'static str = DEFAULT_OPENAI_STT_MODEL;
    const URL: &'static str = "wss://api.openai.com/v1/realtime?intent=transcription";

    fn init(model: &str, terms: &[String], _: SonioxLiveOptions) -> Value {
        let terms = &terms[..terms.len().min(super::MAX_STT_TERMS)];
        let mut transcription = json!({"model":model});
        if !terms.is_empty() {
            transcription["prompt"] = json!(format!("Domain terms: {}", terms.join(", ")));
        }
        json!({"type":"session.update","session":{"type":"transcription","audio":{"input":{
            "format":{"type":"audio/pcm","rate":24000},"transcription":transcription,
            "turn_detection":{"type":"server_vad"}
        }}}})
    }

    fn audio(samples: &[f32]) -> Message {
        let bytes = super::stream::le_bytes(upsample_16k_to_24k(samples));
        Message::text(
            json!({"type":"input_audio_buffer.append","audio":STANDARD.encode(bytes)}).to_string(),
        )
    }

    fn receive(&mut self, msg: Value, out: &mut Output<'_>) -> Result<(), WsConnectError> {
        let field = |name: &str| msg[name].as_str().ok_or("invalid OpenAI event");
        let fallback = (before(out.now, 1000), out.now);
        match field("type")? {
            "input_audio_buffer.speech_started" => self.start = Some(before(out.now, 300)),
            "input_audio_buffer.speech_stopped" => self.stop = Some(out.now),
            "input_audio_buffer.committed" => {
                self.items
                    .entry(field("item_id")?.to_owned())
                    .or_default()
                    .window = Some(self.start.take().zip(self.stop.take()).unwrap_or(fallback));
            }
            "conversation.item.input_audio_transcription.delta" => {
                let item = self.items.entry(field("item_id")?.to_owned()).or_default();
                item.text.push_str(field("delta")?);
                let details = Details {
                    window: item.window,
                    ..Details::default()
                };
                item.turn.emit(&item.text, Phase::Open, details, out);
            }
            "conversation.item.input_audio_transcription.completed" => {
                let mut item = self.items.remove(field("item_id")?).unwrap_or_default();
                let details = Details {
                    window: Some(item.window.unwrap_or(fallback)),
                    ..Details::default()
                };
                item.turn
                    .emit(field("transcript")?, Phase::Closed, details, out);
            }
            "error" | "conversation.item.input_audio_transcription.failed" => {
                let e = &msg["error"];
                for status in [&e["status"], &e["status_code"], &e["code"], &msg["status"]] {
                    if let Some(code) = super::stream::status_code(status) {
                        return Err(WsConnectError::status(code));
                    }
                }
                return Err(match (e["type"].as_str(), e["code"].as_str()) {
                    (Some("authentication_error"), _)
                    | (
                        _,
                        Some("invalid_api_key" | "invalid_authentication" | "not_authenticated"),
                    ) => WsConnectError::AuthRejected(401),
                    (Some("permission_error"), _)
                    | (_, Some("permission_denied" | "insufficient_permissions")) => {
                        WsConnectError::AuthRejected(403)
                    }
                    _ => "OpenAI transcription failed".into(),
                });
            }
            _ => {}
        }
        Ok(())
    }
}
