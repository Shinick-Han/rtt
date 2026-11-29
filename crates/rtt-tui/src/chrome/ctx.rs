//! Shared mutable rendering context passed across chrome and screen renderers (`screens-plan` 4.3).

use throbber_widgets_tui::ThrobberState;

use crate::hit::HitMap;
use crate::theme::Theme;

/// Per-frame mutable rendering context bundling theme, hit map, and spinner state.
pub(crate) struct RenderCtx<'a> {
    pub(crate) theme: Theme,
    pub(crate) hit_map: &'a mut HitMap,
    pub(crate) throbber: &'a mut ThrobberState,
}
