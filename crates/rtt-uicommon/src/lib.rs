#![warn(missing_docs)]

//! Shared UI formatting, history indexing, global hotkey, and clipboard
//! helpers used by `rtt-tui`.

pub mod clipboard;
pub mod format;
pub mod history;
pub mod hotkey;
pub mod inject;

pub use clipboard::{copy_text_to_clipboard, read_text_from_clipboard};
