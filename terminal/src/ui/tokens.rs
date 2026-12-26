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
}

pub(crate) const CONTROL_RADIUS: Pixels = px(4.);
pub(crate) const PANEL_RADIUS: Pixels = px(8.);
pub(crate) const SEARCH_ICON: Pixels = px(16.);
pub(crate) const SETTINGS_CONTENT: Pixels = px(680.);
pub(crate) const CODE_FONT: &str = "Cascadia Mono";
pub(crate) const COMPACT_HEIGHT: Pixels = space::XL;

/// Application-wide chrome metrics. Keep these independent of terminal cell sizing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Density {
    Standard,
    #[default]
    Compact,
}

impl gpui_kit::Global for Density {}

impl Density {
    pub(crate) fn from_compact(enabled: bool) -> Self {
        if enabled {
            Self::Compact
        } else {
            Self::Standard
        }
    }

    pub(crate) fn page(self) -> Pixels {
        match self {
            Self::Compact => space::MD,
            Self::Standard => space::LG,
        }
    }

    pub(crate) fn section_gap(self) -> Pixels {
        self.page()
    }

    pub(crate) fn panel(self) -> Pixels {
        match self {
            Self::Compact => space::SM,
            Self::Standard => space::MD,
        }
    }

    pub(crate) fn control_gap(self) -> Pixels {
        match self {
            Self::Compact => space::XS,
            Self::Standard => space::SM,
        }
    }

    pub(crate) fn row_height(self) -> Pixels {
        match self {
            Self::Compact => px(28.),
            Self::Standard => px(32.),
        }
    }
}

pub(crate) fn density(cx: &gpui_kit::App) -> Density {
    cx.try_global::<Density>().copied().unwrap_or_default()
}
