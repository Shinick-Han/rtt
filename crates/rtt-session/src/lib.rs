#![forbid(unsafe_code)]
#![warn(missing_docs)]

//! Session storage, configuration (`tui.json`), single-threaded [`SessionController`],
//! live transcript tapping, and public [`testing`] fakes (`session-plan` sections 4.1 and 4.2).

pub mod config;
pub mod controller;
pub mod media_probe;
pub mod settings;
pub mod storage;
#[cfg(any(test, feature = "testing"))]
pub mod testing;

use rtt_session_core::SessionId;
use thiserror::Error;

pub use config::{
    default_sessions_dir, load_tui_config, parse_tui_config_str, save_tui_config,
    update_tui_config_key, update_tui_layout_config, update_tui_speaker_translate_me, TuiConfig,
    TuiConfigLoadResult, TuiLayoutConfig, DEFAULT_CAPTION_LATENCY_MS, LAYOUT_PCT_MAX,
    LAYOUT_PCT_MIN,
};
pub use controller::{current_line_index, SessionController, SessionControllerConfig};
pub use media_probe::{probe_audio_file, ProbedAudio};
pub use settings::SettingsController;
pub use storage::{
    external_paths_equal, format_session_id_base, format_transcript_txt, is_valid_session_id,
    mic_part_filename, normalize_external_path, part_filename, sort_transcript_lines,
    upsert_transcript_line, MicTrackRecord, PartRecord, ScanResult, SessionManifest, SessionStore,
    TranscriptLoadResult, MANIFEST_VERSION,
};
pub use time::UtcOffset;

/// Returns the system's current local UTC offset, falling back to UTC if unavailable.
#[must_use]
pub fn local_utc_offset() -> UtcOffset {
    UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC)
}

/// Errors returned by `rtt-session` storage and configuration operations.
///
/// Error messages intentionally omit full filesystem paths (which may contain user names, S-10).
#[derive(Debug, Error)]
pub enum SessionError {
    /// Filesystem I/O failure.
    #[error("session storage I/O error during {op}: {source}")]
    Io {
        /// Short operation label without user-identifying paths.
        op: &'static str,
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },
    /// JSON serialization or deserialization failure.
    #[error("session JSON error: {0}")]
    Json(#[from] serde_json::Error),
    /// Requested session ID does not exist.
    #[error("session not found: {0}")]
    NotFound(SessionId),
    /// Session identifier contains disallowed path traversal or separator characters.
    #[error("invalid session id")]
    InvalidSessionId,
}
