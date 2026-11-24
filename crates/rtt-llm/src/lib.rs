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
mod transport;

pub use client::{
    ClientTimeouts, OpenAiClient, DEFAULT_CONNECT_TIMEOUT, DEFAULT_REPLY_TIMEOUT,
    DEFAULT_TRANSLATE_TIMEOUT,
};
pub use key::{ApiKey, KeySource};
pub use parse::parse_reply;

/// System prompt sent for sentence translation, loaded verbatim from `prompts/translate_system.txt`.
pub const TRANSLATE_SYSTEM_PROMPT: &str = include_str!("../prompts/translate_system.txt");

/// System prompt sent for reply suggestions, loaded verbatim from `prompts/reply_system.txt`.
pub const REPLY_SYSTEM_PROMPT: &str = include_str!("../prompts/reply_system.txt");
