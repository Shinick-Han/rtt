#![warn(missing_docs)]

//! Windows Live Captions control, UI Automation reading, text preprocessing, and segmentation.
//!
//! This crate implements W1 of the RTT workspace (`rtt-captions`):
//! - [`LiveCaptionsController`]: discovers or launches `LiveCaptionsDesktopWindow` and hides/restores it.
//! - [`UiaCaptionReader`]: caches and reads `CaptionsTextBlock` via Windows UI Automation.
//! - [`preprocess_caption`]: normalizes acronyms, abbreviations, punctuation spacing, and newlines.
//! - [`Segmenter`]: pure state machine turning raw caption snapshots into [`rtt_core::SentenceUpdate`]
//!   events while enforcing invariants S1–S7.
//! - [`LiveCaptionsSource`]: [`rtt_core::CaptionSource`] wiring the above components together.

pub mod controller;
mod mic_menu;
pub mod preprocess;
pub mod segmenter;
pub mod snapshot;
pub mod source;
pub mod uia;

pub use controller::{
    find_live_captions_window, ControllerError, LiveCaptionsController, LIVE_CAPTIONS_EXE,
    LIVE_CAPTIONS_WINDOW_CLASS,
};
pub use preprocess::{
    is_cj_char, is_idle_guidance_text, is_same_sentence, levenshtein_distance, preprocess_caption,
    replace_newlines, similarity, MEDIUM_THRESHOLD, SIM_THRESHOLD,
};
pub use segmenter::{Segmenter, CLOSE_SETTLE_MS, MAX_SENTENCE_CHARS};
pub use snapshot::{
    format_snapshots_jsonl, load_snapshots_file, parse_snapshots_jsonl, SnapshotIoError,
    SnapshotRecord,
};
pub use source::{
    current_caption_locale, installed_caption_locales, LiveCaptionsConfig, LiveCaptionsSource,
    RECONNECT_BACKOFF_SECS,
};
pub use uia::{UiaCaptionReader, UiaError, CAPTIONS_AUTOMATION_ID, READY_AUTOMATION_ID};
