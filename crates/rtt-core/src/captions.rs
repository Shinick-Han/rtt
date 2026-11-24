//! Caption source contract (W1 -> W4).

use serde::{Deserialize, Serialize};

use crate::{SentenceId, StopToken, Timestamp};

/// Lifecycle phase of a caption sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Phase {
    /// The sentence is still being spoken and may grow or change.
    Open,
    /// The sentence reached a terminal boundary (may still be revised within S3/S4).
    Closed,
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
}

/// Non-blocking callback receiving caption events from a [`CaptionSource`].
pub type CaptionSink = Box<dyn Fn(CaptionEvent) + Send>;

/// Producer of [`CaptionEvent`] values.
pub trait CaptionSource: Send {
    /// Blocks until stop is requested. Emits events through `sink`.
    fn run(self: Box<Self>, sink: CaptionSink, stop: StopToken);
}
