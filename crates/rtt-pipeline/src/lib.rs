#![forbid(unsafe_code)]
#![warn(missing_docs)]

//! Single-threaded state machine for translation scheduling (P1-P11), reply flow (R1-R5),
//! cost metering (T4.5), and history loading (T4.6).
//!
//! Depends only on `rtt-core` traits/types and `rtt-store` persistence.

pub mod cost;
pub mod engine;
pub mod runtime;
pub mod speaker;

pub use cost::CostMeter;
pub use engine::{
    PipelineAction, PipelineEngine, PipelineInput, TranslateKind, TranslationSwitch,
    DEFAULT_HISTORY_LOAD_LIMIT, DEFAULT_MAX_RETAINED_SENTENCES, MISSING_KEY_NOTICE,
    MISSING_KEY_REPLY_MESSAGE, NO_CAPTIONS_MESSAGE,
};
pub use runtime::{
    spawn_pipeline, spawn_pipeline_gated, spawn_pipeline_with_prices, spawn_pipeline_with_speaker,
    InlineSpawner, ManualSpawner, PipelineDeps, PipelineDriver, PipelineHandle, ThreadSpawner,
    WorkerKind, WorkerSpawner,
};
pub use speaker::SpeakerAttribution;
