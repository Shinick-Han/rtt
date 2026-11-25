#![warn(missing_docs)]

//! Shared UI-toolkit-independent formatting, history indexing, global hotkey, and clipboard
//! helpers used by both `rtt-ui` (Slint) and `rtt-tui` (ratatui).

pub mod clipboard;
pub mod format;
pub mod history;
pub mod hotkey;
