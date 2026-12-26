//! Relay chrome uses logical pixels. Terminal cells, paths and drag hit areas
//! have their own metrics and must not inherit the interface text scale.
use gpui_kit::{Pixels, px};

pub(crate) mod space {
    use super::*;

    pub const XS: Pixels = px(4.);
    pub const SM: Pixels = px(8.);
    pub const MD: Pixels = px(12.);
    pub const LG: Pixels = px(16.);
    pub const XL: Pixels = px(24.);
    pub const PAGE: Pixels = LG;
    pub const SECTION: Pixels = LG;
    pub const PANEL: Pixels = MD;
    pub const CONTROL_GAP: Pixels = SM;
}

pub(crate) const CONTROL_RADIUS: Pixels = px(4.);
pub(crate) const PANEL_RADIUS: Pixels = px(8.);
pub(crate) const ROW_HEIGHT: Pixels = px(32.);
pub(crate) const SEARCH_ICON: Pixels = px(16.);
pub(crate) const SETTINGS_CONTENT: Pixels = px(680.);
pub(crate) const CODE_FONT: &str = "Cascadia Mono";
pub(crate) const COMPACT_HEIGHT: Pixels = space::XL;
