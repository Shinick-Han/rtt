//! Shared mutable rendering context passed across chrome and screen renderers (`screens-plan` 4.3).

use std::time::Instant;

use throbber_widgets_tui::ThrobberState;

use crate::hit::HitMap;
use crate::theme::Theme;

/// Per-frame mutable rendering context bundling theme, hit map, spinner state, and frame time.
pub(crate) struct RenderCtx<'a> {
    pub(crate) theme: Theme,
    pub(crate) hit_map: &'a mut HitMap,
    pub(crate) throbber: &'a mut ThrobberState,
    // Part of the RenderCtx contract (`screens-plan` 4.3) for screens/chrome needing frame time.
    #[allow(dead_code)]
    pub(crate) now: Instant,
}
