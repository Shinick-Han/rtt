#![forbid(unsafe_code)]
#![warn(missing_docs)]

//! OpenAI API client, translation and reply prompts, SSE streaming, and response parsing.
//!
//! Implements [`rtt_core::Translator`] and [`rtt_core::ReplySuggester`] using blocking
//! HTTP (`ureq` 3.x) with keep-alive connection reuse, cooperative cancellation, and
//! isolated API key handling.

pub mod catalog;
pub mod cli_reply;
pub mod cli_sessions;

pub use cli_reply::{
    resolve_cli_entrypoint, CliProcessSpawner, ProcessTreeHandle, ReplyRouter, SpawnSpec,
    SpawnedPipes, StdProcessSpawner,
};
pub use cli_sessions::{resolve_cli_session, SessionSelector, SystemCliSessionLister};
mod client;
mod key;
mod keystore;
mod parse;
mod prompts;
mod switch;
mod transport;

pub use client::{
    ClientTimeouts, OpenAiClient, DEFAULT_CONNECT_TIMEOUT, DEFAULT_KEYNOTES_TIMEOUT,
    DEFAULT_REPLY_TIMEOUT, DEFAULT_SUMMARY_TIMEOUT, DEFAULT_TRANSLATE_TIMEOUT,
};
pub use key::{ApiKey, KeySource};
pub use keystore::{
    resolve_key, KeyStore, KeyStoreError, MemoryKeyStore, ResolvedKey, StoredKey,
    PROVIDER_MISMATCH_NOTICE,
};
pub use parse::{
    parse_brief, parse_keynotes, parse_reply, parse_summary, MAX_KEYNOTE_ITEMS,
    MAX_KEYNOTE_ITEM_CHARS,
};
pub use prompts::{
    brief_system_prompt, compose_system_prompt, format_cli_reply_stdin, format_prompt_context,
    keynotes_system_prompt, reply_system_prompt, summary_system_prompt, translate_system_prompt,
    BRIEF_SYSTEM_TEMPLATE, COMPOSE_SYSTEM_TEMPLATE, KEYNOTES_SYSTEM_TEMPLATE,
    MAX_PROMPT_CONTEXT_CHARS, SUMMARY_SYSTEM_TEMPLATE,
};
pub use switch::LlmSwitch;

/// Legacy static translation prompt kept for reference (`prompts/translate_system.txt`).
pub const TRANSLATE_SYSTEM_PROMPT: &str = include_str!("../prompts/translate_system.txt");

/// Legacy static reply prompt kept for reference (`prompts/reply_system.txt`).
pub const REPLY_SYSTEM_PROMPT: &str = include_str!("../prompts/reply_system.txt");
