//! Caption source contract (W1 -> W4).

use serde::{Deserialize, Serialize};

use crate::{SentenceId, Speaker, StopToken, Timestamp};

/// Lifecycle phase of a caption sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Phase {
    /// The sentence is still being spoken and may grow or change.
    Open,
    /// The sentence reached a terminal boundary (may still be revised within S3/S4).
    Closed,
}

/// Audio stream a caption sentence was transcribed from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AudioOrigin {
    /// System output.
    System,
    /// Local microphone.
    Mic,
}

/// A single update for a caption sentence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SentenceUpdate {
    /// Session-scoped sentence identifier starting from 1.
    pub id: SentenceId,
    /// Normalized non-empty caption text (at most 400 characters).
    pub text: String,
    /// Whether the sentence is currently open or closed.
    pub phase: Phase,
    /// UTC timestamp when this update was observed.
    pub at: Timestamp,
    /// Speech start and end times reported by the transcription source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speech_window: Option<(Timestamp, Timestamp)>,
    /// Language code reported by the transcription source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_lang: Option<String>,
    /// Translation produced by the transcription source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation: Option<String>,
    /// Whether the transcription source handles translation for this sentence.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub native_translation: bool,
    /// Speaker side already known from the audio stream.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<Speaker>,
    /// Speaker identifier assigned by the transcription source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_speaker: Option<String>,
    /// Audio stream this sentence came from, when the source separates streams.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_origin: Option<AudioOrigin>,
}

/// Health status of the caption source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceStatus {
    /// Caption source is initializing or locating Live Captions.
    Starting,
    /// Caption source is connected and emitting updates.
    Ready,
    /// Caption source lost connection at runtime and will retry automatically.
    Lost {
        /// Human-readable reason for the disconnect.
        reason: String,
    },
    /// Caption source cannot run (for example, Live Captions is not installed); will not retry.
    Unavailable {
        /// Human-readable reason for unavailability.
        reason: String,
    },
}

/// Event emitted by a [`CaptionSource`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptionEvent {
    /// A sentence creation, growth, closure, or revision.
    Sentence(SentenceUpdate),
    /// A source lifecycle status transition.
    Status(SourceStatus),
    /// Incremental usage reported by a streaming caption engine.
    AudioBilled {
        /// Duration of billed audio in milliseconds.
        audio_ms: u64,
        /// Charge in millionths of a US dollar.
        usd_micros: u64,
    },
}

/// Non-blocking callback receiving caption events from a [`CaptionSource`].
pub type CaptionSink = Box<dyn Fn(CaptionEvent) + Send>;

/// Producer of [`CaptionEvent`] values.
pub trait CaptionSource: Send {
    /// Blocks until stop is requested. Emits events through `sink`.
    fn run(self: Box<Self>, sink: CaptionSink, stop: StopToken);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caption_metadata_is_optional_in_legacy_records_and_round_trips_when_present() {
        let legacy = serde_json::json!({"id": 1, "text": "Hi", "phase": "Closed", "at": 50});
        let mut update: SentenceUpdate = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(serde_json::to_value(&update).unwrap(), legacy);
        update.speech_window = Some((Timestamp(0), Timestamp(40)));
        update.detected_lang = Some("en".into());
        update.translation = Some("Salut".into());
        update.native_translation = true;
        update.speaker = Some(Speaker::Them);
        update.source_speaker = Some("sys:1:2".into());
        update.audio_origin = Some(AudioOrigin::System);
        let event = CaptionEvent::Sentence(update);
        let encoded = serde_json::to_string(&event).unwrap();
        assert!(encoded.contains("\"audio_origin\":\"system\""));
        assert_eq!(
            serde_json::from_str::<CaptionEvent>(&encoded).unwrap(),
            event
        );
    }
}
