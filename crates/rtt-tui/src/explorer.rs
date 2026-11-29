//! Audio file explorer overlay wrapping `ratatui-explorer` 0.3.0 with extension filtering,
//! empty-directory panic guards, Korean path support, and Windows drive switching (U-9).

use std::path::{Path, PathBuf};

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use ratatui::layout::Rect;
use ratatui::widgets::WidgetRef;
use ratatui_explorer::{File, FileExplorer, FileExplorerBuilder, Input, Theme as ExplorerTheme};

use crate::hit::{HitMap, HitTarget};
use crate::keymap::{self, Action, KeyContext, ScrollStep};
use crate::theme::Theme;
use crate::wrap::{display_width, middle_truncate_path, truncate_to_width};

/// Audio file extensions supported by `rtt-audio` (wired in S4, U-9).
pub const DEFAULT_SUPPORTED_EXTENSIONS: &[&str] = rtt_runtime::app::SUPPORTED_EXTENSIONS;

/// Result of handling a key event inside [`AudioFileExplorer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExplorerAction {
    /// Stay in the explorer; no external command needed.
    None,
    /// User chose an audio file to open in the player.
    Selected(PathBuf),
    /// User cancelled and closed the explorer overlay.
    Closed,
}

/// Interactive audio file explorer modal backed by `ratatui-explorer`.
///
/// Guards against `ratatui-explorer` 0.3.0's empty-list indexing panics and adds a Windows
/// drive-letter picker (`F8`, or `←`/`Backspace` at a drive root).
#[derive(Debug)]
pub struct AudioFileExplorer {
    explorer: Option<FileExplorer>,
    cwd: PathBuf,
    extensions: Vec<String>,
    picking_drive: bool,
    drives: Vec<PathBuf>,
    drive_selected: usize,
    error_message: Option<String>,
}

impl AudioFileExplorer {
    /// Opens an explorer starting at `start_dir` (falling back to the process working directory
    /// or drive root if unavailable) filtered to directories plus `extensions`.
    #[must_use]
    pub fn open(start_dir: Option<&Path>, extensions: &[&str]) -> Self {
        let normalized_exts: Vec<String> = extensions
            .iter()
            .map(|ext| ext.trim().trim_start_matches('.').to_ascii_lowercase())
            .filter(|ext| !ext.is_empty())
            .collect();

        let initial_dir = resolve_start_dir(start_dir);
        let filter_exts = normalized_exts.clone();

        let built = build_explorer(&initial_dir, &filter_exts);
        match built {
            Ok(explorer) => {
                let cwd = explorer.cwd().clone();
                Self {
                    explorer: Some(explorer),
                    cwd,
                    extensions: normalized_exts,
                    picking_drive: false,
                    drives: Vec::new(),
                    drive_selected: 0,
                    error_message: None,
                }
            }
            Err(err) => Self {
                explorer: None,
                cwd: initial_dir,
                extensions: normalized_exts,
                picking_drive: false,
                drives: Vec::new(),
                drive_selected: 0,
                error_message: Some(format!("Could not open folder: {err}")),
            },
        }
    }

    /// Returns the currently browsed directory path.
    #[must_use]
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// Returns the normalized lowercase audio extensions currently allowed by the filter.
    #[must_use]
    pub fn supported_extensions(&self) -> &[String] {
        &self.extensions
    }

    /// Returns `true` when the drive-picker subview is active.
    #[must_use]
    pub fn is_picking_drive(&self) -> bool {
        self.picking_drive
    }

    /// Returns the list of drives shown while the drive picker is open.
    #[must_use]
    pub fn drives(&self) -> &[PathBuf] {
        &self.drives
    }

    /// Returns the highlighted drive index while the drive picker is open.
    #[must_use]
    pub fn drive_selected(&self) -> usize {
        self.drive_selected
    }

    /// Returns `true` when the current directory has zero visible entries (files or dirs).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.explorer
            .as_ref()
            .is_none_or(|exp| exp.files().is_empty())
    }

    /// Returns the visible entries in the current directory.
    #[must_use]
    pub fn files(&self) -> &[File] {
        self.explorer
            .as_ref()
            .map_or(&[], |exp| exp.files().as_slice())
    }

    /// Returns the currently highlighted file/directory, or `None` if the list is empty.
    #[must_use]
    pub fn current(&self) -> Option<&File> {
        let exp = self.explorer.as_ref()?;
        if exp.files().is_empty() {
            return None;
        }
        Some(exp.current())
    }

    /// Returns the highlighted file/directory index when not in drive-picker mode,
    /// or `None` if the list is empty.
    #[must_use]
    pub fn selected_idx(&self) -> Option<usize> {
        let exp = self.explorer.as_ref()?;
        if exp.files().is_empty() {
            return None;
        }
        Some(exp.selected_idx())
    }

    /// Returns `true` when `idx` refers to a valid row in the currently displayed list
    /// (drives when picking a drive, files/directories otherwise).
    #[must_use]
    pub(crate) fn is_valid_index(&self, idx: usize) -> bool {
        if self.picking_drive {
            idx < self.drives.len()
        } else {
            self.explorer
                .as_ref()
                .is_some_and(|e| idx < e.files().len())
        }
    }

    /// Selects row `idx` in the active list (drives when picking a drive, files otherwise).
    ///
    /// Returns `true` when the highlighted row changed. Out-of-bounds indices are ignored.
    pub fn select_index(&mut self, idx: usize) -> bool {
        if self.picking_drive {
            if idx >= self.drives.len() {
                return false;
            }
            let changed = self.drive_selected != idx;
            self.drive_selected = idx;
            return changed;
        }
        let Some(ref mut exp) = self.explorer else {
            return false;
        };
        if idx >= exp.files().len() {
            return false;
        }
        let changed = exp.selected_idx() != idx;
        exp.set_selected_idx(idx);
        changed
    }

    /// Returns the last directory-read error message, if any.
    #[must_use]
    pub fn error_message(&self) -> Option<&str> {
        self.error_message.as_deref()
    }

    /// Opens the drive picker populated with the supplied list of root paths.
    pub fn open_drive_picker_with(&mut self, drives: Vec<PathBuf>) {
        if drives.is_empty() {
            self.error_message = Some("No drives available.".to_string());
            return;
        }
        let current_prefix = self
            .cwd
            .to_string_lossy()
            .chars()
            .take(2)
            .collect::<String>()
            .to_ascii_uppercase();
        let selected = drives
            .iter()
            .position(|d| {
                d.to_string_lossy()
                    .to_ascii_uppercase()
                    .starts_with(&current_prefix)
            })
            .unwrap_or(0);
        self.drives = drives;
        self.drive_selected = selected;
        self.picking_drive = true;
        self.error_message = None;
    }

    /// Changes directory safely without mutating the current entry list on permission error.
    pub fn navigate_to(&mut self, target: PathBuf) -> bool {
        if let Some(ref mut exp) = self.explorer {
            match exp.set_cwd(target) {
                Ok(()) => {
                    self.cwd = exp.cwd().clone();
                    self.error_message = None;
                    true
                }
                Err(err) => {
                    self.error_message = Some(format!("Could not open folder: {err}"));
                    true
                }
            }
        } else {
            match build_explorer(&target, &self.extensions) {
                Ok(exp) => {
                    self.cwd = exp.cwd().clone();
                    self.explorer = Some(exp);
                    self.error_message = None;
                    true
                }
                Err(err) => {
                    self.error_message = Some(format!("Could not open folder: {err}"));
                    true
                }
            }
        }
    }

    /// Returns `true` when `key.kind` is accepted by the explorer (repeat allowed for navigation).
    #[must_use]
    pub(crate) fn accepts_key_kind(key: KeyEvent) -> bool {
        let is_nav = matches!(
            key.code,
            KeyCode::Up
                | KeyCode::Down
                | KeyCode::PageUp
                | KeyCode::PageDown
                | KeyCode::Left
                | KeyCode::Backspace
        );
        if is_nav {
            matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat)
        } else {
            key.kind == KeyEventKind::Press
        }
    }

    /// Handles a keyboard event while the explorer overlay is open.
    ///
    /// Returns `(changed, action)`.
    pub fn handle_key(&mut self, key: KeyEvent) -> (bool, ExplorerAction) {
        if !Self::accepts_key_kind(key) {
            return (false, ExplorerAction::None);
        }
        let Some(binding) = keymap::lookup(KeyContext::Explorer, &key) else {
            return (false, ExplorerAction::None);
        };
        self.perform(binding.action)
    }

    /// Executes a resolved explorer [`Action`] (`screens-plan` 4.2 A-1).
    pub(crate) fn perform(&mut self, action: Action) -> (bool, ExplorerAction) {
        if self.picking_drive {
            return self.perform_drive_picker_action(action);
        }

        match action {
            Action::ExplorerClose => (true, ExplorerAction::Closed),
            Action::ExplorerDrives => {
                let drives = enumerate_drives();
                self.open_drive_picker_with(drives);
                (true, ExplorerAction::None)
            }
            Action::ExplorerParent => {
                if let Some(parent) = self.cwd.parent().map(Path::to_path_buf) {
                    (self.navigate_to(parent), ExplorerAction::None)
                } else {
                    let drives = enumerate_drives();
                    self.open_drive_picker_with(drives);
                    (true, ExplorerAction::None)
                }
            }
            Action::ScrollUp(ScrollStep::Line) => {
                (self.apply_explorer_input(Input::Up), ExplorerAction::None)
            }
            Action::ScrollDown(ScrollStep::Line) => {
                (self.apply_explorer_input(Input::Down), ExplorerAction::None)
            }
            Action::ScrollUp(ScrollStep::Page) => (
                self.apply_explorer_input(Input::PageUp),
                ExplorerAction::None,
            ),
            Action::ScrollDown(ScrollStep::Page) => (
                self.apply_explorer_input(Input::PageDown),
                ExplorerAction::None,
            ),
            Action::Home => (self.apply_explorer_input(Input::Home), ExplorerAction::None),
            Action::End => (self.apply_explorer_input(Input::End), ExplorerAction::None),
            Action::ExplorerOpen => {
                let Some(entry) = self.current().cloned() else {
                    return (false, ExplorerAction::None);
                };
                if entry.is_dir {
                    (self.navigate_to(entry.path), ExplorerAction::None)
                } else {
                    (true, ExplorerAction::Selected(entry.path))
                }
            }
            _ => (false, ExplorerAction::None),
        }
    }

    fn perform_drive_picker_action(&mut self, action: Action) -> (bool, ExplorerAction) {
        match action {
            Action::ExplorerClose | Action::ExplorerDrives | Action::ExplorerParent => {
                self.picking_drive = false;
                (true, ExplorerAction::None)
            }
            Action::ScrollUp(ScrollStep::Line) => {
                if self.drives.is_empty() {
                    return (false, ExplorerAction::None);
                }
                let prev = self.drive_selected;
                self.drive_selected = self.drive_selected.saturating_sub(1);
                (self.drive_selected != prev, ExplorerAction::None)
            }
            Action::ScrollDown(ScrollStep::Line) => {
                if self.drives.is_empty() {
                    return (false, ExplorerAction::None);
                }
                let prev = self.drive_selected;
                self.drive_selected = (self.drive_selected + 1).min(self.drives.len() - 1);
                (self.drive_selected != prev, ExplorerAction::None)
            }
            Action::Home => {
                let prev = self.drive_selected;
                self.drive_selected = 0;
                (self.drive_selected != prev, ExplorerAction::None)
            }
            Action::End => {
                if self.drives.is_empty() {
                    return (false, ExplorerAction::None);
                }
                let prev = self.drive_selected;
                self.drive_selected = self.drives.len() - 1;
                (self.drive_selected != prev, ExplorerAction::None)
            }
            Action::ExplorerOpen => {
                if let Some(drive) = self.drives.get(self.drive_selected).cloned() {
                    self.picking_drive = false;
                    self.navigate_to(drive);
                    (true, ExplorerAction::None)
                } else {
                    self.picking_drive = false;
                    (true, ExplorerAction::None)
                }
            }
            _ => (false, ExplorerAction::None),
        }
    }

    fn apply_explorer_input(&mut self, input: Input) -> bool {
        let Some(ref mut exp) = self.explorer else {
            return false;
        };
        // Guard against ratatui-explorer 0.3.0 empty-list underflow/indexing panics.
        if exp.files().is_empty() {
            return false;
        }
        let prev_idx = exp.selected_idx();
        let prev_cwd = exp.cwd().clone();
        match exp.handle(input) {
            Ok(()) => {
                self.cwd = exp.cwd().clone();
                self.error_message = None;
                exp.selected_idx() != prev_idx || *exp.cwd() != prev_cwd
            }
            Err(err) => {
                self.error_message = Some(format!("Could not open folder: {err}"));
                true
            }
        }
    }

    /// Renders the explorer (path header + file list or drive picker) inside `area`.
    pub fn render(&mut self, area: Rect, theme: Theme, buf: &mut Buffer) {
        self.render_inner(area, theme, None, buf);
    }

    /// Renders the explorer inside `area` and registers visible list rows into `hit_map`
    /// (`liveui-plan` section 4.1).
    pub fn render_with_hits(
        &mut self,
        area: Rect,
        theme: Theme,
        hit_map: &mut HitMap,
        buf: &mut Buffer,
    ) {
        self.render_inner(area, theme, Some(hit_map), buf);
    }

    fn render_inner(
        &mut self,
        area: Rect,
        theme: Theme,
        mut hit_map: Option<&mut HitMap>,
        buf: &mut Buffer,
    ) {
        if area.width == 0 || area.height == 0 {
            return;
        }

        let width = usize::from(area.width);
        let muted = theme.muted();
        let body = theme.body();
        let selected = theme.selected();

        // Row 0: Current path (middle-truncated if long); show "Select drive" only in drive picker.
        // (`F8 Drives` already appears in the bottom frame border hints.)
        let header_y = area.y;
        let cwd_text = self.cwd.to_string_lossy();
        if self.picking_drive {
            let picker_label = "Select drive";
            let label_w = display_width(picker_label);
            if width > label_w.saturating_add(4) {
                let path_budget = width.saturating_sub(label_w.saturating_add(2));
                let clipped = middle_truncate_path(&cwd_text, path_budget);
                buf.set_stringn(area.x, header_y, &clipped, path_budget, muted);
                let hx = area.x.saturating_add(width.saturating_sub(label_w) as u16);
                buf.set_stringn(hx, header_y, picker_label, label_w, muted);
            } else {
                let clipped = middle_truncate_path(&cwd_text, width);
                buf.set_stringn(area.x, header_y, &clipped, width, muted);
            }
        } else {
            let clipped = middle_truncate_path(&cwd_text, width);
            buf.set_stringn(area.x, header_y, &clipped, width, muted);
        }

        let mut list_y = area.y.saturating_add(1);
        let mut list_h = area.height.saturating_sub(1);
        if list_h == 0 {
            return;
        }

        // Optional 1-row error banner at the bottom.
        if let Some(ref err) = self.error_message {
            let err_y = list_y.saturating_add(list_h.saturating_sub(1));
            let clipped = truncate_to_width(err, width);
            buf.set_stringn(area.x, err_y, &clipped, width, theme.danger());
            list_h = list_h.saturating_sub(1);
        }
        if list_h == 0 {
            return;
        }

        // Optional blank spacer line below header when there is enough height.
        if list_h >= 3 {
            list_y = list_y.saturating_add(1);
            list_h = list_h.saturating_sub(1);
        }

        let list_area = Rect::new(area.x, list_y, area.width, list_h);

        if self.picking_drive {
            render_drive_list(
                list_area,
                &self.drives,
                self.drive_selected,
                body,
                selected,
                hit_map,
                buf,
            );
            return;
        }

        if let Some(ref mut exp) = self.explorer {
            if exp.files().is_empty() {
                let msg = truncate_to_width("No audio files to show", width);
                buf.set_stringn(list_area.x, list_area.y, &msg, width, muted);
            } else {
                exp.set_theme(build_explorer_theme(theme));
                exp.widget().render_ref(list_area, buf);
                if let Some(ref mut map) = hit_map {
                    // `ratatui-explorer` 0.3.0 renders with a fresh `ListState` (offset=0,
                    // scroll_padding=0, 1-line items), so the first visible row matches:
                    let vis_h = usize::from(list_area.height);
                    let sel = exp.selected_idx();
                    let scroll = if sel >= vis_h { sel + 1 - vis_h } else { 0 };
                    let visible = exp.files().len().saturating_sub(scroll).min(vis_h);
                    for row_offset in 0..visible {
                        let idx = scroll + row_offset;
                        let y = list_area.y.saturating_add(row_offset as u16);
                        map.push(
                            Rect::new(list_area.x, y, list_area.width, 1),
                            HitTarget::ExplorerRow(idx),
                        );
                    }
                }
            }
        } else {
            let msg = truncate_to_width("Could not display folder", width);
            buf.set_stringn(list_area.x, list_area.y, &msg, width, muted);
        }
    }
}

fn render_drive_list(
    area: Rect,
    drives: &[PathBuf],
    selected_idx: usize,
    body: ratatui::style::Style,
    selected: ratatui::style::Style,
    mut hit_map: Option<&mut HitMap>,
    buf: &mut Buffer,
) {
    let width = usize::from(area.width);
    let height = usize::from(area.height);
    if width == 0 || height == 0 {
        return;
    }

    let scroll = if selected_idx >= height {
        selected_idx + 1 - height
    } else {
        0
    };

    for (row_offset, drive) in drives.iter().skip(scroll).take(height).enumerate() {
        let idx = scroll + row_offset;
        let y = area.y.saturating_add(row_offset as u16);
        let is_selected = idx == selected_idx;
        let style = if is_selected {
            body.patch(selected)
        } else {
            body
        };
        if is_selected {
            for dx in 0..area.width {
                buf[(area.x.saturating_add(dx), y)].set_style(selected);
            }
        }
        let label = truncate_to_width(&drive.to_string_lossy(), width);
        buf.set_stringn(area.x, y, &label, width, style);
        if let Some(ref mut map) = hit_map {
            map.push(
                Rect::new(area.x, y, area.width, 1),
                HitTarget::ExplorerRow(idx),
            );
        }
    }
}

fn build_explorer_theme(theme: Theme) -> ExplorerTheme {
    ExplorerTheme::new()
        .with_item_style(theme.body())
        .with_dir_style(theme.primary())
        .with_highlight_item_style(theme.body().patch(theme.selected()))
        .with_highlight_dir_style(theme.primary().patch(theme.selected()))
}

fn build_explorer(dir: &Path, extensions: &[String]) -> std::io::Result<FileExplorer> {
    let allowed = extensions.to_vec();
    FileExplorerBuilder::default()
        .working_dir(dir)
        .theme(build_explorer_theme(Theme::Plain))
        .filter_map(move |file: File| {
            if file.is_dir {
                return Some(file);
            }
            let ext = file
                .path
                .extension()
                .and_then(|s| s.to_str())
                .map(str::to_ascii_lowercase)?;
            if allowed.iter().any(|a| a == &ext) {
                Some(file)
            } else {
                None
            }
        })
        .build()
}

fn resolve_start_dir(start_dir: Option<&Path>) -> PathBuf {
    if let Some(dir) = start_dir {
        if dir.is_dir() {
            return dir.to_path_buf();
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        if cwd.is_dir() {
            return cwd;
        }
    }
    #[cfg(windows)]
    {
        PathBuf::from("C:\\")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("/")
    }
}

/// Enumerates existing filesystem root drives (on Windows `A:\`..`Z:\`, otherwise `/`).
#[must_use]
pub fn enumerate_drives() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        let mut drives = Vec::new();
        for letter in b'A'..=b'Z' {
            let root = PathBuf::from(format!("{}:\\", letter as char));
            if root.exists() {
                drives.push(root);
            }
        }
        drives
    }
    #[cfg(not(windows))]
    {
        vec![PathBuf::from("/")]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::KeyModifiers;
    use ratatui::style::Color;
    use ratatui::Terminal;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "rtt_tui_explorer_{tag}_{}_{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn press(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn render_explorer_buf(exp: &mut AudioFileExplorer, theme: Theme, w: u16, h: u16) -> Buffer {
        let backend = TestBackend::new(w, h);
        let mut terminal = Terminal::new(backend).expect("test terminal");
        terminal
            .draw(|f| {
                let area = f.area();
                exp.render(area, theme, f.buffer_mut());
            })
            .expect("draw");
        terminal.backend().buffer().clone()
    }

    fn buffer_text(buf: &Buffer) -> String {
        let mut lines = Vec::new();
        for y in 0..buf.area.height {
            let mut row = String::new();
            let mut x = 0u16;
            while x < buf.area.width {
                let sym = buf[(x, y)].symbol();
                let w = display_width(sym).max(1) as u16;
                row.push_str(sym);
                x = x.saturating_add(w);
            }
            lines.push(row.trim_end().to_string());
        }
        lines.join("\n")
    }

    #[test]
    fn explorer_filters_extensions_and_handles_korean_paths() {
        let root = temp_dir("korean_filter");
        let sub = root.join("회의녹음");
        fs::create_dir_all(&sub).expect("create korean dir");
        let wav = sub.join("오전회의.wav");
        let flac = sub.join("점심미팅.FLAC");
        let txt = sub.join("메모.txt");
        let pdf = sub.join("문서.pdf");
        fs::write(&wav, b"wav").expect("write wav");
        fs::write(&flac, b"flac").expect("write flac");
        fs::write(&txt, b"txt").expect("write txt");
        fs::write(&pdf, b"pdf").expect("write pdf");

        let mut exp = AudioFileExplorer::open(Some(&root), DEFAULT_SUPPORTED_EXTENSIONS);
        // Should contain parent `../` and Korean subdirectory `회의녹음/`.
        let names: Vec<String> = exp.files().iter().map(|f| f.name.clone()).collect();
        assert!(
            names.iter().any(|n| n.contains("회의녹음")),
            "expected Korean dir in {names:?}"
        );

        // Navigate into Korean subdir.
        let dir_idx = exp
            .files()
            .iter()
            .position(|f| f.path == sub)
            .expect("find korean subdir");
        for _ in 0..dir_idx {
            exp.handle_key(press(KeyCode::Down));
        }
        let (_, action) = exp.handle_key(press(KeyCode::Enter));
        assert_eq!(action, ExplorerAction::None);
        assert_eq!(exp.cwd(), sub.as_path());

        // Inside `회의녹음`, only `../`, `.wav`, and `.FLAC` should be visible (not `.txt`/`.pdf`).
        let child_names: Vec<String> = exp.files().iter().map(|f| f.name.clone()).collect();
        assert!(child_names.iter().any(|n| n == "오전회의.wav"));
        assert!(child_names.iter().any(|n| n == "점심미팅.FLAC"));
        assert!(!child_names.iter().any(|n| n == "메모.txt"));
        assert!(!child_names.iter().any(|n| n == "문서.pdf"));

        // Select `오전회의.wav` and press Enter -> Selected(wav).
        let wav_idx = exp
            .files()
            .iter()
            .position(|f| f.path == wav)
            .expect("find wav");
        for _ in 0..wav_idx {
            exp.handle_key(press(KeyCode::Down));
        }
        let (_, sel_action) = exp.handle_key(press(KeyCode::Enter));
        assert_eq!(sel_action, ExplorerAction::Selected(wav));

        // Render with Dark theme and verify selected row has only selected bg and no duplicate F8 hint.
        let buf = render_explorer_buf(&mut exp, Theme::Dark, 60, 12);
        let text = buffer_text(&buf);
        assert!(text.contains("오전회의.wav"), "screen:\n{text}");
        assert!(
            !text.contains("F8 Drives"),
            "top row must not duplicate bottom-border F8 hint:\n{text}"
        );
        let mut selected_bg_cells = 0usize;
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                let bg = buf[(x, y)].style().bg;
                assert!(
                    bg.is_none()
                        || bg == Some(Color::Reset)
                        || bg == Some(Color::Rgb(0x37, 0x37, 0x3d)),
                    "unexpected bg {bg:?} at ({x},{y})"
                );
                if bg == Some(Color::Rgb(0x37, 0x37, 0x3d)) {
                    selected_bg_cells += 1;
                }
            }
        }
        assert!(selected_bg_cells > 0);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn explorer_drive_picker_switches_working_directory() {
        let dir_a = temp_dir("drive_a");
        let dir_b = temp_dir("drive_b");
        fs::write(dir_b.join("clip.mp3"), b"mp3").expect("write mp3");

        let mut exp = AudioFileExplorer::open(Some(&dir_a), DEFAULT_SUPPORTED_EXTENSIONS);
        exp.open_drive_picker_with(vec![dir_a.clone(), dir_b.clone()]);
        assert!(exp.is_picking_drive());

        let (changed, action) = exp.handle_key(press(KeyCode::Down));
        assert!(changed);
        assert_eq!(action, ExplorerAction::None);
        assert_eq!(exp.drive_selected(), 1);

        let (_, enter_action) = exp.handle_key(press(KeyCode::Enter));
        assert_eq!(enter_action, ExplorerAction::None);
        assert!(!exp.is_picking_drive());
        assert_eq!(exp.cwd(), dir_b.as_path());
        assert!(exp.files().iter().any(|f| f.name == "clip.mp3"));

        // Pressing Esc closes explorer when not picking drive.
        let (_, esc_action) = exp.handle_key(press(KeyCode::Esc));
        assert_eq!(esc_action, ExplorerAction::Closed);

        let _ = fs::remove_dir_all(&dir_a);
        let _ = fs::remove_dir_all(&dir_b);
    }

    #[test]
    fn explorer_handles_empty_or_unreadable_directory_without_panicking() {
        // Opening a non-existent directory falls back cleanly; an explorer with `explorer: None`
        // or empty `files` never panics on keys or render.
        let mut exp = AudioFileExplorer {
            explorer: None,
            cwd: PathBuf::from("Z:\\nonexistent"),
            extensions: vec!["wav".to_string()],
            picking_drive: false,
            drives: Vec::new(),
            drive_selected: 0,
            error_message: Some("Could not open folder".to_string()),
        };
        assert!(exp.is_empty());
        assert!(exp.current().is_none());
        for code in [
            KeyCode::Up,
            KeyCode::Down,
            KeyCode::PageUp,
            KeyCode::PageDown,
            KeyCode::Home,
            KeyCode::End,
            KeyCode::Enter,
            KeyCode::Right,
        ] {
            let _ = exp.handle_key(press(code));
        }
        let buf = render_explorer_buf(&mut exp, Theme::Dark, 50, 10);
        let text = buffer_text(&buf);
        assert!(text.contains("Could not display folder"), "screen:\n{text}");
    }
}
