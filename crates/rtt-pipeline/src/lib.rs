#![forbid(unsafe_code)]
#![warn(missing_docs)]

//! Single-threaded state machine for translation scheduling (P1-P11), reply flow (R1-R5),
//! cost metering (T4.5), and history loading (T4.6).
//!
//! Depends only on `rtt-core` traits/types and `rtt-store` persistence.

pub mod cost;
pub mod diarize;
pub mod engine;
pub mod lang_skip;
pub mod notes;
pub mod range_summary;
pub mod runtime;
pub mod speaker;
pub mod vault;

pub use cost::CostMeter;
pub use diarize::{
    AssignOutcome, RenameOutcome, SpeakerTracker, CLUSTER_MERGE_THRESHOLD, MAX_EMBED_AUDIO_MS,
    MAX_PROTOTYPES_PER_PROFILE, PROFILE_CONFIRM_THRESHOLD, PROFILE_TENTATIVE_THRESHOLD,
};
pub use engine::{
    resolve_compose_languages, PipelineAction, PipelineEngine, PipelineInput, TranslateKind,
    TranslationSwitch, COMPOSE_SET_LISTENING_LANGUAGE_MESSAGE, DEFAULT_HISTORY_LOAD_LIMIT,
    DEFAULT_MAX_RETAINED_SENTENCES, MAX_IN_FLIGHT_COMPOSE, MAX_OLDER_HISTORY_LIMIT,
    MISSING_KEY_NOTICE, MISSING_KEY_REPLY_MESSAGE, NO_CAPTIONS_MESSAGE, REPLY_SEED_LIMIT,
};
pub use notes::{
    format_note_id_and_title, format_notes_error, format_notes_update_error_notice,
    format_summary_saved_notice, load_annotations_in_range, AUTO_SUMMARY_MIN_LINES,
    KEYNOTE_EXISTING_LIMIT, KEYNOTE_FAILURE_NOTICE_THRESHOLD, KEYNOTE_FAST_NEW_LINES,
    KEYNOTE_MIN_NEW_LINES, MAX_NOTES_ERROR_CHARS, MEMO_MAX_CHARS, NO_CAPTIONS_TO_SUMMARIZE_MESSAGE,
    NO_SAVED_CAPTIONS_FOR_NOTE_MESSAGE, PIN_MAX_CHARS,
};
pub use range_summary::{
    format_range_summary_title, EMPTY_RANGE_SUMMARY_MESSAGE, HISTORY_OFF_RANGE_SUMMARY_MESSAGE,
};
pub use runtime::{
    spawn_pipeline, spawn_pipeline_gated, spawn_pipeline_with_prices, spawn_pipeline_with_speaker,
    InlineSpawner, ManualSpawner, PipelineDeps, PipelineDriver, PipelineHandle, ThreadSpawner,
    WorkerKind, WorkerSpawner,
};
pub use speaker::SpeakerAttribution;
pub use vault::{
    extract_query_terms, merge_prompt_glossary, VAULT_MAX_QUERY_TERMS, VAULT_PROMPT_GLOSSARY_CAP,
    VAULT_REFRESH_COOLDOWN_MS,
};
