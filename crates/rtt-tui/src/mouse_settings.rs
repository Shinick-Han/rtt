//! Settings-tab mouse handlers (`liveui-plan` section 5.2, implemented in M1).

use std::time::Instant;

use crate::hit::MouseInput;
use crate::state::{TuiAction, TuiState};

impl TuiState {
    pub(crate) fn mouse_settings(
        &mut self,
        _input: MouseInput,
        _now: Instant,
    ) -> (bool, TuiAction) {
        (false, TuiAction::None)
    }
}
