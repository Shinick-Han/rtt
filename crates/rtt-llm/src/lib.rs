#![forbid(unsafe_code)]
#![warn(missing_docs)]

//! OpenAI API client, translation and reply prompts, SSE streaming, and response parsing.
//!
//! Implements [`rtt_core::Translator`] and [`rtt_core::ReplySuggester`] using blocking
//! HTTP (`ureq` 3.x) with keep-alive connection reuse, cooperative cancellation, and
//! isolated API key handling.

mod client;
mod key;
mod parse;
mod prompts;
mod transport;

pub use client::{
    ClientTimeouts, OpenAiClient, DEFAULT_CONNECT_TIMEOUT, DEFAULT_REPLY_TIMEOUT,
    DEFAULT_TRANSLATE_TIMEOUT,
};
pub use key::{ApiKey, KeySource};
pub use parse::parse_reply;
pub use prompts::{reply_system_prompt, translate_system_prompt};

/// Legacy static translation prompt kept for reference (`prompts/translate_system.txt`).
pub const TRANSLATE_SYSTEM_PROMPT: &str = include_str!("../prompts/translate_system.txt");

/// Legacy static reply prompt kept for reference (`prompts/reply_system.txt`).
pub const REPLY_SYSTEM_PROMPT: &str = include_str!("../prompts/reply_system.txt");
