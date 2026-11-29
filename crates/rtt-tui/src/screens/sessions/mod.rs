//! Sessions list, inline rename, trash confirmation, and audio file explorer screen.

pub(crate) mod keys;
pub(crate) mod mouse;
pub(crate) mod render;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::time::Instant;

use ratatui::layout::Rect;
use rtt_session_core::{SessionId, SessionSummary};

use crate::explorer::{AudioFileExplorer, DEFAULT_SUPPORTED_EXTENSIONS};
use crate::hit::HitMap;
use crate::state::TuiState;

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
    pub(crate) scrollbar_rect: Rect,
    pub(crate) scrollbar_dragging: bool,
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
            scrollbar_rect: Rect::default(),
            scrollbar_dragging: false,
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

impl TuiState {
    /// Returns the display path shown on line 0 of the Sessions screen (U-7).
    #[must_use]
    pub fn sessions_dir_display(&self) -> &str {
        &self.sessions.dir_display
    }

    /// Sets the display path shown on line 0 of the Sessions screen (U-7).
    pub fn set_sessions_dir_display(&mut self, path: impl Into<String>) {
        self.sessions.dir_display = path.into();
    }

    /// Returns the starting directory used when opening the audio file explorer (U-9).
    #[must_use]
    pub fn last_open_dir(&self) -> Option<&Path> {
        self.sessions.last_open_dir.as_deref()
    }

    /// Sets the starting directory used when opening the audio file explorer (U-9).
    pub fn set_last_open_dir(&mut self, dir: Option<PathBuf>) {
        self.sessions.last_open_dir = dir;
    }

    /// Returns the current session summaries (newest first, driven by `SessionUpdate::List`).
    #[must_use]
    pub fn sessions(&self) -> &[SessionSummary] {
        &self.sessions.items
    }

    /// Returns the highlighted row index in the Sessions list.
    #[must_use]
    pub fn session_selected(&self) -> usize {
        self.sessions.selected
    }

    /// Returns the topmost visible row index in the Sessions list.
    #[must_use]
    pub fn session_scroll_top(&self) -> usize {
        self.sessions.scroll_top
    }

    pub(crate) fn set_sessions_scrollbar_rect(&mut self, rect: Rect) {
        self.sessions.scrollbar_rect = rect;
    }

    /// Returns the current inline rename input buffer if rename mode (`F6`) is active.
    #[must_use]
    pub fn rename_buffer(&self) -> Option<&str> {
        self.sessions
            .rename_input
            .as_ref()
            .map(|r| r.buffer.as_str())
    }

    /// Returns the session ID awaiting a second `Delete` confirmation, if any.
    #[must_use]
    pub fn pending_trash_id(&self) -> Option<&SessionId> {
        self.sessions.pending_trash.as_ref().map(|p| &p.id)
    }

    /// Returns `true` when the file explorer overlay (`F7`) is open.
    #[must_use]
    pub fn is_explorer_open(&self) -> bool {
        self.sessions.explorer.is_some()
    }

    /// Returns an immutable reference to the active file explorer overlay, if open.
    #[must_use]
    pub fn explorer(&self) -> Option<&AudioFileExplorer> {
        self.sessions.explorer.as_ref()
    }

    /// Returns a mutable reference to the active file explorer overlay, if open.
    pub fn explorer_mut(&mut self) -> Option<&mut AudioFileExplorer> {
        self.sessions.explorer.as_mut()
    }

    /// Updates Sessions list scroll geometry so `session_selected` stays inside the viewport.
    pub(crate) fn sync_session_list_scroll(&mut self, viewport_height: usize) -> usize {
        self.sessions.viewport_height = viewport_height;
        let total = self.sessions.items.len();
        if viewport_height == 0 || total == 0 {
            self.sessions.scroll_top = 0;
            return 0;
        }
        let max_scroll = total.saturating_sub(viewport_height);
        if self.sessions.selected < self.sessions.scroll_top {
            self.sessions.scroll_top = self.sessions.selected;
        } else if self.sessions.selected >= self.sessions.scroll_top.saturating_add(viewport_height)
        {
            self.sessions.scroll_top = self
                .sessions
                .selected
                .saturating_add(1)
                .saturating_sub(viewport_height);
        }
        self.sessions.scroll_top = self.sessions.scroll_top.min(max_scroll);
        self.sessions.scroll_top
    }

    /// Splits mutable borrows for the active file explorer and the frame hit map.
    pub(crate) fn explorer_and_hit_map_mut(
        &mut self,
    ) -> (Option<&mut AudioFileExplorer>, &mut HitMap) {
        (self.sessions.explorer.as_mut(), &mut self.hit_map)
    }
}
