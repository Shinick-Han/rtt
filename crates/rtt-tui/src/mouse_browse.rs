//! Sessions, audio file explorer, and Playback mouse handlers
//! (`liveui-plan` sections 4.1 & 5.2, implemented in M1).

use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rtt_session_core::{PlayerStatus, SessionCommand};

use crate::hit::{HitTarget, MouseInput, WHEEL_STEP};
use crate::state::{ActiveTab, TuiAction, TuiState};

/// Maps a click column `x` on a progress bar spanning `[x0, x0 + width)` to a seek position
/// in `0..=duration_ms`.
///
/// - First cell (`x == x0`) maps to `0`.
/// - Last cell (`x == x0 + width - 1`) maps to `duration_ms`.
/// - Intermediate cells scale linearly by `offset / (width - 1)` without exceeding `duration_ms`.
pub(crate) fn progress_bar_seek_ms(x: u16, x0: u16, width: u16, duration_ms: u64) -> Option<u64> {
    if width == 0 {
        return None;
    }
    if width == 1 || duration_ms == 0 {
        return Some(0);
    }
    let denom = u128::from(width - 1);
    let offset = u128::from(x.saturating_sub(x0).min(width - 1));
    let ms = ((offset * u128::from(duration_ms)) / denom) as u64;
    Some(ms.min(duration_ms))
}

impl TuiState {
    pub(crate) fn mouse_browse(&mut self, input: MouseInput, now: Instant) -> (bool, TuiAction) {
        match input.target() {
            HitTarget::SessionRow(idx) => self.mouse_session_row(idx, input, now),
            HitTarget::ExplorerRow(idx) => self.mouse_explorer_row(idx, input, now),
            HitTarget::PlayerLine(idx) => self.mouse_player_line(idx, input, now),
            HitTarget::PlayerProgress { x0, width } => self.mouse_player_progress(x0, width, input),
            _ => (false, TuiAction::None),
        }
    }

    fn mouse_session_row(
        &mut self,
        idx: usize,
        input: MouseInput,
        now: Instant,
    ) -> (bool, TuiAction) {
        if self.active_tab() != ActiveTab::Sessions
            || self.rename_buffer().is_some()
            || self.is_explorer_open()
        {
            return (false, TuiAction::None);
        }

        match input {
            MouseInput::Click { .. } => (self.select_session_row(idx), TuiAction::None),
            MouseInput::DoubleClick { .. } => {
                if idx >= self.sessions().len() {
                    return (false, TuiAction::None);
                }
                let sel_changed = self.select_session_row(idx);
                let (act_changed, action) =
                    self.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), now);
                (sel_changed || act_changed, action)
            }
            MouseInput::Wheel { down, .. } => self.send_browse_wheel_keys(down, now),
        }
    }

    fn mouse_explorer_row(
        &mut self,
        idx: usize,
        input: MouseInput,
        now: Instant,
    ) -> (bool, TuiAction) {
        if !self.is_explorer_open() {
            return (false, TuiAction::None);
        }

        match input {
            MouseInput::Click { .. } => {
                let changed = self.explorer_mut().is_some_and(|exp| exp.select_index(idx));
                (changed, TuiAction::None)
            }
            MouseInput::DoubleClick { .. } => {
                if !self.explorer().is_some_and(|exp| exp.is_valid_index(idx)) {
                    return (false, TuiAction::None);
                }
                let sel_changed = self.explorer_mut().is_some_and(|exp| exp.select_index(idx));
                let (act_changed, action) =
                    self.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), now);
                (sel_changed || act_changed, action)
            }
            MouseInput::Wheel { down, .. } => self.send_browse_wheel_keys(down, now),
        }
    }

    fn mouse_player_line(
        &mut self,
        idx: usize,
        input: MouseInput,
        now: Instant,
    ) -> (bool, TuiAction) {
        if self.active_tab() != ActiveTab::Player {
            return (false, TuiAction::None);
        }

        match input {
            MouseInput::Click { .. } => (self.select_player_line(idx), TuiAction::None),
            MouseInput::DoubleClick { .. } => {
                if idx >= self.player_transcript().len() {
                    return (false, TuiAction::None);
                }
                let sel_changed = self.select_player_line(idx);
                let (act_changed, action) =
                    self.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), now);
                (sel_changed || act_changed, action)
            }
            MouseInput::Wheel { down, .. } => self.send_browse_wheel_keys(down, now),
        }
    }

    fn mouse_player_progress(
        &mut self,
        x0: u16,
        width: u16,
        input: MouseInput,
    ) -> (bool, TuiAction) {
        if self.active_tab() != ActiveTab::Player {
            return (false, TuiAction::None);
        }

        match input {
            MouseInput::Click { x, .. } | MouseInput::DoubleClick { x, .. } => {
                let PlayerStatus::Open {
                    duration_ms: Some(duration_ms),
                    ..
                } = *self.player_status()
                else {
                    return (false, TuiAction::None);
                };
                let Some(ms) = progress_bar_seek_ms(x, x0, width, duration_ms) else {
                    return (false, TuiAction::None);
                };
                (false, TuiAction::Session(SessionCommand::SeekTo(ms)))
            }
            MouseInput::Wheel { .. } => (false, TuiAction::None),
        }
    }

    fn send_browse_wheel_keys(&mut self, down: bool, now: Instant) -> (bool, TuiAction) {
        let code = if down { KeyCode::Down } else { KeyCode::Up };
        let mut changed = false;
        for _ in 0..WHEEL_STEP {
            let (step_changed, _) = self.handle_key(KeyEvent::new(code, KeyModifiers::NONE), now);
            changed |= step_changed;
        }
        (changed, TuiAction::None)
    }
}

#[cfg(test)]
mod tests {
    use super::progress_bar_seek_ms;

    #[test]
    fn progress_bar_seek_ms_endpoints_midpoints_and_clamping() {
        assert_eq!(progress_bar_seek_ms(5, 5, 0, 10_000), None);
        assert_eq!(progress_bar_seek_ms(5, 5, 1, 10_000), Some(0));
        assert_eq!(progress_bar_seek_ms(5, 5, 21, 0), Some(0));

        // 21 cells: x0=2..=22, denom=20.
        assert_eq!(progress_bar_seek_ms(2, 2, 21, 100_000), Some(0));
        assert_eq!(progress_bar_seek_ms(7, 2, 21, 100_000), Some(25_000));
        assert_eq!(progress_bar_seek_ms(12, 2, 21, 100_000), Some(50_000));
        assert_eq!(progress_bar_seek_ms(17, 2, 21, 100_000), Some(75_000));
        assert_eq!(progress_bar_seek_ms(22, 2, 21, 100_000), Some(100_000));

        // Out-of-bounds x clamps cleanly to [0, duration_ms].
        assert_eq!(progress_bar_seek_ms(0, 2, 21, 100_000), Some(0));
        assert_eq!(progress_bar_seek_ms(50, 2, 21, 100_000), Some(100_000));

        // Large duration_ms never overflows and never exceeds duration_ms.
        assert_eq!(progress_bar_seek_ms(22, 2, 21, u64::MAX), Some(u64::MAX));
    }
}
