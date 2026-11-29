//! Sessions list, inline rename, trash confirmation, and audio file explorer screen.

pub(crate) mod keys;
pub(crate) mod mouse;
pub(crate) mod render;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::time::Instant;

use rtt_session_core::{SessionId, SessionSummary};

use crate::explorer::{AudioFileExplorer, DEFAULT_SUPPORTED_EXTENSIONS};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RenameInput {
    pub(crate) id: SessionId,
    pub(crate) buffer: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PendingTrash {
    pub(crate) id: SessionId,
    pub(crate) expires_at: Instant,
}

/// Sessions tab state (session list, selection/scroll, inline rename, trash confirm, file explorer).
#[derive(Debug)]
pub(crate) struct SessionsScreen {
    pub(crate) dir_display: String,
    pub(crate) last_open_dir: Option<PathBuf>,
    pub(crate) supported_extensions: Vec<String>,
    pub(crate) items: Vec<SessionSummary>,
    pub(crate) selected: usize,
    pub(crate) scroll_top: usize,
    pub(crate) viewport_height: usize,
    pub(crate) rename_input: Option<RenameInput>,
    pub(crate) pending_trash: Option<PendingTrash>,
    pub(crate) explorer: Option<AudioFileExplorer>,
}

impl Default for SessionsScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionsScreen {
    #[must_use]
    pub(crate) fn new() -> Self {
        Self {
            dir_display: String::new(),
            last_open_dir: None,
            supported_extensions: DEFAULT_SUPPORTED_EXTENSIONS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            items: Vec::new(),
            selected: 0,
            scroll_top: 0,
            viewport_height: 0,
            rename_input: None,
            pending_trash: None,
            explorer: None,
        }
    }

    /// Applies `SessionUpdate::List`, preserving selection bounds and clearing stale trash state.
    pub(crate) fn apply_list(&mut self, list: Vec<SessionSummary>) -> bool {
        let changed = self.items != list;
        self.items = list;
        if self.items.is_empty() {
            self.selected = 0;
            self.scroll_top = 0;
        } else if self.selected >= self.items.len() {
            self.selected = self.items.len() - 1;
        }
        if let Some(ref pending) = self.pending_trash {
            if !self.items.iter().any(|s| s.id == pending.id) {
                self.pending_trash = None;
            }
        }
        changed
    }
}
