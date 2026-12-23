#![forbid(unsafe_code)]
#![warn(missing_docs)]

//! Streaming speech-to-text caption sources for RTT.

pub mod audio;
mod dictate;
mod dual;
mod openai;
mod soniox;
mod stream;
mod ws;

pub use dictate::{
    transcribe_soniox_utterance, transcribe_soniox_utterance_with_updates, DictationError,
    DictationOptions, DictationResult, DictationUpdate,
};
pub use dual::{DualCaptionSource, MicSourceFactory};
pub use openai::OpenAiSttSource;
use rtt_core::{
    AudioOrigin, CaptionEvent, CaptionSink, CaptionSource, Phase, SecretText, SentenceId,
    SentenceUpdate, SourceStatus, Speaker, StopToken, Timestamp,
};
pub use soniox::SonioxSttSource;
use std::{
    sync::{atomic::AtomicU64, Arc},
    thread,
    time::Duration,
};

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

/// Translation performed by Soniox within the transcription stream.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SonioxTranslation {
    /// Transcription only.
    #[default]
    Off,
    /// Translates every other language into `target`.
    OneWay {
        /// Soniox code of the language to translate into.
        target: &'static str,
    },
    /// Translates each of two languages into the other.
    TwoWay {
        /// Soniox code of the first language.
        lang_a: &'static str,
        /// Soniox code of the second language.
        lang_b: &'static str,
    },
}

impl SonioxTranslation {
    /// Whether the stream carries translations, which also sets its price.
    #[must_use]
    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Off)
    }
}

/// Soniox options that may change while captions run; a change reconnects the stream.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SonioxLiveOptions {
    /// Native translation mode.
    pub translation: SonioxTranslation,
    /// Whether tokens are labeled with the speaker who said them.
    pub diarize: bool,
}

/// Returns the current key and a generation that changes whenever the key is replaced.
pub type KeyProvider = Arc<dyn Fn() -> (u64, Option<SecretText>) + Send + Sync>;

/// Returns the options the Soniox stream should currently be using.
pub type SonioxOptionsProvider = Arc<dyn Fn() -> SonioxLiveOptions + Send + Sync>;

/// Identity and connection policy of one audio stream.
#[derive(Debug, Clone)]
pub struct StreamMeta {
    /// Audio stream recorded on every sentence.
    pub audio_origin: Option<AudioOrigin>,
    /// Speaker side recorded on every sentence.
    pub speaker: Option<Speaker>,
    /// First part of `source_speaker`, before the connection and speaker numbers.
    pub speaker_prefix: &'static str,
    /// Opens a connection only once speech is heard.
    pub lazy_connect: bool,
    /// Connection counter, shared by streams whose speaker labels must not collide.
    pub conn_ids: Arc<AtomicU64>,
}

impl Default for StreamMeta {
    fn default() -> Self {
        Self {
            audio_origin: None,
            speaker: None,
            speaker_prefix: "stt",
            lazy_connect: false,
            conn_ids: Arc::default(),
        }
    }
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

/// What a provider knows about a turn besides its text.
#[derive(Clone, Copy, Default)]
struct Details<'a> {
    window: Option<Window>,
    lang: Option<&'a str>,
    translation: Option<&'a str>,
    source_speaker: Option<&'a str>,
}

/// Stable IDs for the successive 400-character pieces of a single provider turn.
#[derive(Default)]
struct Turn(Vec<SentenceUpdate>);

impl Turn {
    fn emit(&mut self, text: &str, phase: Phase, details: Details<'_>, out: &mut Output<'_>) {
        let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut rest = normalized.as_str();
        let mut index = 0;
        while !rest.is_empty() {
            let boundary = rest.char_indices().nth(400).map_or(rest.len(), |(i, _)| i);
            let (part, tail) = rest.split_at(boundary);
            rest = tail.trim_start();
            // Only the last piece is still active, so it alone carries the translation.
            let (phase, translation) = if rest.is_empty() {
                (phase, details.translation)
            } else {
                (Phase::Closed, None)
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
                speech_window: details.window,
                detected_lang: details.lang.map(str::to_owned),
                translation: translation.map(str::to_owned),
                native_translation: out.conn.options.translation.is_active(),
                speaker: out.meta.speaker,
                source_speaker: details.source_speaker.map(str::to_owned),
                audio_origin: out.meta.audio_origin,
            };
            if let Some(old) = self.0.get_mut(index) {
                // Everything but the observation time and window counts as a change.
                let unchanged = SentenceUpdate {
                    at: old.at,
                    speech_window: old.speech_window,
                    ..update.clone()
                } == *old;
                if unchanged {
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
        // Pieces left behind by a shrinking turn keep their text but not the translation.
        for old in &mut self.0[index..] {
            if old.translation.is_some() || (old.phase == Phase::Open && phase == Phase::Closed) {
                old.translation = None;
                old.at = out.now;
                if phase == Phase::Closed {
                    old.phase = phase;
                }
                (out.sink)(CaptionEvent::Sentence(old.clone()));
            }
        }
    }
}

struct Output<'a> {
    next: &'a mut SentenceId,
    now: Timestamp,
    sink: &'a CaptionSink,
    meta: &'a StreamMeta,
    conn: &'a stream::Connection,
}

#[cfg(test)]
mod tests;
