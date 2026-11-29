//! Playback screen mouse handlers (`liveui-plan` sections 4.1 & 5.2).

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
    pub(crate) fn mouse_player(&mut self, input: MouseInput, now: Instant) -> (bool, TuiAction) {
        match input.target() {
            Some(HitTarget::PlayerLine(idx)) => self.mouse_player_line(idx, input, now),
            Some(HitTarget::PlayerProgress { x0, width }) => {
                self.mouse_player_progress(x0, width, input)
            }
            _ => (false, TuiAction::None),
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
            MouseInput::Wheel { down, .. } => self.send_player_wheel_keys(down, now),
            _ => (false, TuiAction::None),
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
            _ => (false, TuiAction::None),
        }
    }

    fn send_player_wheel_keys(&mut self, down: bool, now: Instant) -> (bool, TuiAction) {
        let code = if down { KeyCode::Down } else { KeyCode::Up };
        let mut changed = false;
        for _ in 0..WHEEL_STEP {
            let (step_changed, _) = self.handle_key(KeyEvent::new(code, KeyModifiers::NONE), now);
            changed |= step_changed;
        }
        (changed, TuiAction::None)
    }
}
