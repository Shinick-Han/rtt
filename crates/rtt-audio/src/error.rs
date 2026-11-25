//! Internal audio error types mapped to `rtt_session_core::AudioError`.

use std::fmt;

use rtt_session_core::{AudioError, AudioErrorKind};

/// Category of an audio subsystem failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InternalErrorKind {
    /// Required capture or output device is not present.
    NoDevice,
    /// Requested codec, format, or operation is unsupported.
    Unsupported,
    /// Filesystem or stream I/O failure.
    Io,
    /// OS audio backend (`cpal`/`rodio`/decoder) error.
    Backend,
    /// Resource is already active or busy.
    Busy,
    /// Operation requires an active recording or loaded media.
    NotLoaded,
}

/// Error returned by internal audio components.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InternalError {
    /// Error category.
    pub kind: InternalErrorKind,
    /// Human-readable error description (never includes private paths or transcripts).
    pub message: String,
}

impl InternalError {
    /// Creates a new error with the given kind and message.
    #[must_use]
    pub fn new(kind: InternalErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    /// Creates an I/O error.
    #[must_use]
    pub fn io(err: &std::io::Error) -> Self {
        Self::new(InternalErrorKind::Io, format!("audio I/O error: {err}"))
    }
}

impl fmt::Display for InternalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for InternalError {}

impl From<InternalErrorKind> for AudioErrorKind {
    fn from(kind: InternalErrorKind) -> Self {
        match kind {
            InternalErrorKind::NoDevice => Self::NoDevice,
            InternalErrorKind::Unsupported => Self::Unsupported,
            InternalErrorKind::Io => Self::Io,
            InternalErrorKind::Backend => Self::Backend,
            InternalErrorKind::Busy => Self::Busy,
            InternalErrorKind::NotLoaded => Self::NotLoaded,
        }
    }
}

impl From<InternalError> for AudioError {
    fn from(err: InternalError) -> Self {
        Self::new(err.kind.into(), err.message)
    }
}
