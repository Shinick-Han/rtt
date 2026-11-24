#![forbid(unsafe_code)]
#![warn(missing_docs)]

//! Test doubles, caption replay source, recording UI sink, and manual clock for RTT crates.

pub mod clock;
pub mod llm;
pub mod replay;
pub mod ui;

pub use clock::ManualClock;
pub use llm::{FakeReplyAction, FakeReplySuggester, FakeTranslateAction, FakeTranslator};
pub use replay::{
    format_jsonl, load_jsonl_file, parse_jsonl, ReplayLoadError, ReplayMode, ReplayRecord,
    ReplaySource,
};
pub use ui::RecordingUiSink;
