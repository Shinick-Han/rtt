//! Window geometry and split-ratio persistence (`window.json`, T3.7 / A3.6).

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use windows::core::BOOL;
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
};

/// Default logical window width in pixels (section 7.3).
pub const DEFAULT_WIDTH: f32 = 520.0;
/// Default logical window height in pixels (section 7.3).
pub const DEFAULT_HEIGHT: f32 = 620.0;
/// Minimum logical window width in pixels.
pub const MIN_WIDTH: f32 = 360.0;
/// Minimum logical window height in pixels.
pub const MIN_HEIGHT: f32 = 300.0;
/// Default vertical split ratio (upper history pane fraction).
pub const DEFAULT_SPLIT_RATIO: f32 = 0.56;
/// Minimum allowed split ratio.
pub const MIN_SPLIT_RATIO: f32 = 0.15;
/// Maximum allowed split ratio.
pub const MAX_SPLIT_RATIO: f32 = 0.85;
/// Minimum visible overlap (in physical pixels) required to treat a saved position as on-screen.
const MIN_VISIBLE_OVERLAP_PX: i32 = 80;

/// Axis-aligned rectangle in physical screen coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenRect {
    /// Left edge in physical pixels.
    pub left: i32,
    /// Top edge in physical pixels.
    pub top: i32,
    /// Right edge in physical pixels (exclusive).
    pub right: i32,
    /// Bottom edge in physical pixels (exclusive).
    pub bottom: i32,
}

impl ScreenRect {
    /// Constructs a rectangle from origin and positive dimensions.
    #[must_use]
    pub const fn from_xywh(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            left: x,
            top: y,
            right: x.saturating_add(width),
            bottom: y.saturating_add(height),
        }
    }

    /// Returns the overlapping width and height with `other`, clamped at zero.
    #[must_use]
    pub fn overlap_size(self, other: Self) -> (i32, i32) {
        let overlap_w = self
            .right
            .min(other.right)
            .saturating_sub(self.left.max(other.left))
            .max(0);
        let overlap_h = self
            .bottom
            .min(other.bottom)
            .saturating_sub(self.top.max(other.top))
            .max(0);
        (overlap_w, overlap_h)
    }
}

/// Persisted window placement and pane split ratio (`window.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowState {
    /// Physical X coordinate of the window top-left corner, or `None` to use OS default.
    pub x: Option<i32>,
    /// Physical Y coordinate of the window top-left corner, or `None` to use OS default.
    pub y: Option<i32>,
    /// Logical window width in pixels.
    pub width: f32,
    /// Logical window height in pixels.
    pub height: f32,
    /// Fraction of usable vertical space given to the upper history panel.
    pub split_ratio: f32,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            x: None,
            y: None,
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            split_ratio: DEFAULT_SPLIT_RATIO,
        }
    }
}

impl WindowState {
    /// Clamps dimensions and split ratio to safe finite ranges.
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        if !self.width.is_finite() || self.width < MIN_WIDTH {
            self.width = DEFAULT_WIDTH;
        }
        if !self.height.is_finite() || self.height < MIN_HEIGHT {
            self.height = DEFAULT_HEIGHT;
        }
        if !self.split_ratio.is_finite() {
            self.split_ratio = DEFAULT_SPLIT_RATIO;
        } else {
            self.split_ratio = self.split_ratio.clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO);
        }
        self
    }

    /// Validates the saved `(x, y)` against active monitor work areas.
    ///
    /// If the saved rectangle would fall off-screen on all monitors, clears `x` and `y`
    /// so the window opens at the default OS position (A3.6).
    #[must_use]
    pub fn validated_for_monitors(mut self, scale_factor: f32, monitors: &[ScreenRect]) -> Self {
        self = self.sanitized();
        if let (Some(x), Some(y)) = (self.x, self.y) {
            let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
                scale_factor
            } else {
                1.0
            };
            let phys_w = (self.width * scale).round() as i32;
            let phys_h = (self.height * scale).round() as i32;
            let rect = ScreenRect::from_xywh(x, y, phys_w.max(100), phys_h.max(100));
            if !is_rect_visible_on_monitors(rect, monitors) {
                self.x = None;
                self.y = None;
            }
        } else {
            self.x = None;
            self.y = None;
        }
        self
    }
}

/// Returns `true` if `rect` overlaps at least one monitor work area by a usable margin
/// and its top edge is reachable (not stuck above every monitor's top edge).
#[must_use]
pub fn is_rect_visible_on_monitors(rect: ScreenRect, monitors: &[ScreenRect]) -> bool {
    if monitors.is_empty() {
        return false;
    }
    monitors.iter().any(|&monitor| {
        let (ow, oh) = rect.overlap_size(monitor);
        let title_reachable = rect.top >= monitor.top.saturating_sub(24)
            && rect.top < monitor.bottom.saturating_sub(40);
        ow >= MIN_VISIBLE_OVERLAP_PX && oh >= MIN_VISIBLE_OVERLAP_PX && title_reachable
    })
}

/// Resolves the default `%LOCALAPPDATA%\RTT\window.json` path when `LOCALAPPDATA` is available.
#[must_use]
pub fn default_window_state_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join("RTT").join("window.json"))
}

/// Loads [`WindowState`] from `path`, returning defaults on missing or invalid JSON.
#[must_use]
pub fn load_window_state(path: &Path) -> WindowState {
    match fs::read_to_string(path) {
        Ok(contents) => match serde_json::from_str::<WindowState>(&contents) {
            Ok(state) => state.sanitized(),
            Err(err) => {
                log::warn!("ignoring invalid window state at {}: {err}", path.display());
                WindowState::default()
            }
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => WindowState::default(),
        Err(err) => {
            log::warn!("failed to read window state at {}: {err}", path.display());
            WindowState::default()
        }
    }
}

/// Saves [`WindowState`] atomically (temp file + rename) to `path`.
pub fn save_window_state(path: &Path, state: &WindowState) {
    let clean = state.clone().sanitized();
    let serialized = match serde_json::to_string_pretty(&clean) {
        Ok(s) => s,
        Err(err) => {
            log::warn!("failed to serialize window state: {err}");
            return;
        }
    };

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            if let Err(err) = fs::create_dir_all(parent) {
                log::warn!(
                    "failed to create directory for window state {}: {err}",
                    parent.display()
                );
                return;
            }
        }
    }

    let tmp_path = path.with_extension("json.tmp");
    if let Err(err) = fs::write(&tmp_path, serialized.as_bytes()) {
        log::warn!(
            "failed to write temporary window state {}: {err}",
            tmp_path.display()
        );
        return;
    }

    if let Err(rename_err) = fs::rename(&tmp_path, path) {
        // On Windows `fs::rename` fails if the destination already exists on some filesystems;
        // overwrite directly as fallback and clean up temp file.
        if let Err(write_err) = fs::write(path, serialized.as_bytes()) {
            log::warn!(
                "failed to save window state {} (rename: {rename_err}; write: {write_err})",
                path.display()
            );
        }
        let _ = fs::remove_file(&tmp_path);
    }
}

/// Enumerates active Windows display monitor work areas in physical screen coordinates.
#[must_use]
pub fn enumerate_monitor_work_areas() -> Vec<ScreenRect> {
    let mut monitors: Vec<ScreenRect> = Vec::new();
    let ptr = (&mut monitors as *mut Vec<ScreenRect>) as isize;
    // SAFETY: `EnumDisplayMonitors` synchronously invokes `enum_monitor_proc` on the current thread
    // before returning, passing `LPARAM(ptr)` which points to our stack-owned `monitors` Vec.
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(enum_monitor_proc), LPARAM(ptr));
    }
    monitors
}

// SAFETY: Invoked exclusively by Win32 `EnumDisplayMonitors` with a valid `HMONITOR`
// and the `LPARAM` pointer to `Vec<ScreenRect>` created in `enumerate_monitor_work_areas`.
unsafe extern "system" fn enum_monitor_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _clip: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info.cbSize` is properly initialized for `GetMonitorInfoW`, and `lparam.0`
    // is the valid pointer to `Vec<ScreenRect>` passed by `enumerate_monitor_work_areas`.
    unsafe {
        if GetMonitorInfoW(hmonitor, &mut info).as_bool() {
            let monitors = &mut *(lparam.0 as *mut Vec<ScreenRect>);
            let r = info.rcWork;
            monitors.push(ScreenRect {
                left: r.left,
                top: r.top,
                right: r.right,
                bottom: r.bottom,
            });
        }
    }
    BOOL(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn validates_on_screen_and_rejects_off_screen_positions() {
        let monitors = vec![ScreenRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        }];

        let visible = WindowState {
            x: Some(120),
            y: Some(80),
            width: 520.0,
            height: 620.0,
            split_ratio: 0.6,
        }
        .validated_for_monitors(1.0, &monitors);
        assert_eq!(visible.x, Some(120));
        assert_eq!(visible.y, Some(80));
        assert!((visible.split_ratio - 0.6).abs() < 1e-6);

        let off_screen_right = WindowState {
            x: Some(3000),
            y: Some(100),
            ..WindowState::default()
        }
        .validated_for_monitors(1.0, &monitors);
        assert_eq!(off_screen_right.x, None);
        assert_eq!(off_screen_right.y, None);

        let minimized_sentinel = WindowState {
            x: Some(-32000),
            y: Some(-32000),
            ..WindowState::default()
        }
        .validated_for_monitors(1.0, &monitors);
        assert_eq!(minimized_sentinel.x, None);
        assert_eq!(minimized_sentinel.y, None);
    }

    #[test]
    fn sanitizes_invalid_dimensions_and_split_ratio() {
        let bad = WindowState {
            x: Some(10),
            y: Some(10),
            width: 50.0,
            height: f32::NAN,
            split_ratio: 5.0,
        }
        .sanitized();
        assert_eq!(bad.width, DEFAULT_WIDTH);
        assert_eq!(bad.height, DEFAULT_HEIGHT);
        assert_eq!(bad.split_ratio, MAX_SPLIT_RATIO);
    }

    #[test]
    fn round_trips_window_state_and_survives_corrupt_json() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("rtt-ui-winstate-test-{unique}"));
        let file = dir.join("window.json");

        let original = WindowState {
            x: Some(140),
            y: Some(90),
            width: 580.0,
            height: 680.0,
            split_ratio: 0.42,
        };
        save_window_state(&file, &original);
        let loaded = load_window_state(&file);
        assert_eq!(loaded, original);

        // Corrupt JSON must fall back cleanly without panicking.
        fs::write(&file, "{ not valid json").expect("write corrupt json");
        let fallback = load_window_state(&file);
        assert_eq!(fallback, WindowState::default());

        let _ = fs::remove_dir_all(&dir);
    }
}
