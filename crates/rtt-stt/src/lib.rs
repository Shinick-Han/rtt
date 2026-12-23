#![forbid(unsafe_code)]
#![warn(missing_docs)]

//! Streaming speech-to-text caption sources for RTT.

pub mod audio;
mod openai;
mod soniox;
mod stream;
mod ws;

pub use openai::OpenAiSttSource;
use rtt_core::{
    CaptionEvent, CaptionSink, CaptionSource, Phase, SentenceId, SentenceUpdate, SourceStatus,
    StopToken, Timestamp,
};
pub use soniox::SonioxSttSource;
use std::{thread, time::Duration};

/// Default transcription model for OpenAI Realtime.
pub const DEFAULT_OPENAI_STT_MODEL: &str = "gpt-4o-mini-transcribe";
/// Default transcription model for Soniox.
pub const DEFAULT_SONIOX_STT_MODEL: &str = "stt-rt-v6";
/// Maximum number of glossary terms sent to either provider.
pub const MAX_STT_TERMS: usize = 50;

/// Configuration shared by streaming STT caption sources.
#[derive(Clone, Debug, Default)]
pub struct SttConfig {
    /// Provider model name, or empty to use its default.
    pub model: String,
    /// Domain terms used to bias recognition, capped at fifty per session.
    pub terms: Vec<String>,
}

/// Reports one unavailable status and waits for shutdown.
pub struct UnavailableCaptionSource(String);

impl UnavailableCaptionSource {
    /// Creates a source with a displayable reason for unavailability.
    pub fn new(reason: impl Into<String>) -> Self {
        Self(reason.into())
    }
}

impl CaptionSource for UnavailableCaptionSource {
    fn run(self: Box<Self>, sink: CaptionSink, stop: StopToken) {
        sink(CaptionEvent::Status(SourceStatus::Unavailable {
            reason: self.0,
        }));
        while !stop.is_stopped() {
            thread::sleep(Duration::from_millis(50));
        }
    }
}

type Window = (Timestamp, Timestamp);

/// Stable IDs for the successive 400-character pieces of a single provider turn.
#[derive(Default)]
struct Turn(Vec<SentenceUpdate>);

impl Turn {
    fn emit(
        &mut self,
        text: &str,
        phase: Phase,
        window: Option<Window>,
        lang: Option<&str>,
        out: &mut Output<'_>,
    ) {
        let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut rest = normalized.as_str();
        let mut index = 0;
        while !rest.is_empty() {
            let boundary = rest.char_indices().nth(400).map_or(rest.len(), |(i, _)| i);
            let (part, tail) = rest.split_at(boundary);
            rest = tail.trim_start();
            let phase = if rest.is_empty() {
                phase
            } else {
                Phase::Closed
            };
            let id = self.0.get(index).map(|s| s.id).unwrap_or_else(|| {
                let id = *out.next;
                *out.next = id.next();
                id
            });
            let update = SentenceUpdate {
                id,
                text: part.trim_end().to_owned(),
                phase,
                at: out.now,
                speech_window: window,
                detected_lang: lang.map(str::to_owned),
                translation: None,
                native_translation: false,
                speaker: None,
                source_speaker: None,
                audio_origin: None,
            };
            if let Some(old) = self.0.get_mut(index) {
                if old.text == update.text && old.phase == phase {
                    index += 1;
                    continue;
                }
                *old = update.clone();
            } else {
                self.0.push(update.clone());
            }
            (out.sink)(CaptionEvent::Sentence(update));
            index += 1;
        }
    }
}

struct Output<'a> {
    next: &'a mut SentenceId,
    now: Timestamp,
    sink: &'a CaptionSink,
}

#[cfg(test)]
mod tests;
