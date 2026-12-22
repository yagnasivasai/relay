use gpui_kit::{App, Font, Global, Pixels, Result, Size, font, px, size};
use std::borrow::Cow;

pub const DEFAULT_FONT_SIZE: u16 = 14;
pub const MIN_FONT_SIZE: u16 = 8;
pub const MAX_FONT_SIZE: u16 = 36;

const LAYOUT_PREFERENCE: &str = "terminal-layout.json";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub(crate) struct TerminalLayout {
    pub(crate) line_spacing: u8,
    pub(crate) padding: u8,
}

impl TerminalLayout {
    pub(crate) fn load() -> Result<Self> {
        crate::preferences::preference_path(LAYOUT_PREFERENCE)
            .and_then(|path| crate::preferences::read_json(&path))
    }

    pub(crate) fn apply(self, cx: &mut App) {
        let result = crate::storage::directory()
            .map_err(Into::into)
            .and_then(|directory| {
                std::fs::create_dir_all(&directory)?;
                crate::write_json(&directory.join(LAYOUT_PREFERENCE), &self)
            });
        match result {
            Ok(()) => cx.set_global(TerminalTypography::current(cx).with_layout(self)),
            Err(error) => eprintln!("Could not save terminal layout: {error}"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalFont {
    #[default]
    #[serde(alias = "consolas", alias = "cascadia_mono_nf")]
    CascadiaMono,
    #[serde(alias = "jet_brains_mono_nl", alias = "jetbrains_mono_nl")]
    JetBrainsMono,
    Hack,
    IosevkaFixed,
}

impl TerminalFont {
    pub const ALL: [Self; 4] = [
        Self::CascadiaMono,
        Self::JetBrainsMono,
        Self::Hack,
        Self::IosevkaFixed,
    ];

    pub fn family(self) -> &'static str {
        match self {
            Self::CascadiaMono => "Cascadia Mono",
            Self::JetBrainsMono => "JetBrains Mono",
            Self::Hack => "Hack",
            Self::IosevkaFixed => "Iosevka Fixed",
        }
    }

    fn regular_face(self) -> Option<&'static [u8]> {
        match self {
            Self::CascadiaMono => Some(include_bytes!(
                "../../assets/fonts/cascadia-mono/Regular.ttf"
            )),
            Self::JetBrainsMono => Some(include_bytes!(
                "../../assets/fonts/jetbrains-mono/Regular.ttf"
            )),
            Self::Hack => Some(include_bytes!("../../assets/fonts/hack/Regular.ttf")),
            Self::IosevkaFixed => None,
        }
    }
}

#[derive(Clone, Copy)]
pub struct TerminalTypography {
    pub choice: TerminalFont,
    pub font_size: u16,
    pub cell: Size<Pixels>,
    pub(crate) layout: TerminalLayout,
}

impl Global for TerminalTypography {}

struct IosevkaRegistered;
impl Global for IosevkaRegistered {}

impl Default for TerminalTypography {
    fn default() -> Self {
        Self {
            choice: TerminalFont::default(),
            font_size: DEFAULT_FONT_SIZE,
            cell: size(px(8.4), px(17.5)),
            layout: TerminalLayout::default(),
        }
    }
}

impl TerminalTypography {
    pub fn register_fonts(cx: &App) -> Result<()> {
        let fonts = TerminalFont::ALL
            .into_iter()
            .filter_map(TerminalFont::regular_face)
            .map(Cow::Borrowed)
            .collect();
        cx.text_system().add_fonts(fonts)
    }

    pub fn current(cx: &App) -> Self {
        cx.try_global::<Self>().copied().unwrap_or_default()
    }

    pub fn measure(choice: TerminalFont, font_size: u16, cx: &mut App) -> Result<Self> {
        if choice == TerminalFont::IosevkaFixed && cx.try_global::<IosevkaRegistered>().is_none() {
            let compressed = include_bytes!("../../assets/fonts/iosevka-fixed/Regular.ttf.deflate");
            let font =
                miniz_oxide::inflate::decompress_to_vec_with_limit(compressed, 12 * 1024 * 1024)
                    .map_err(|error| {
                        std::io::Error::other(format!("Invalid Iosevka font: {error:?}"))
                    })?;
            cx.text_system().add_fonts(vec![Cow::Owned(font)])?;
            cx.set_global(IosevkaRegistered);
        }
        let text = cx.text_system();
        let id = text.resolve_font(&font(choice.family()));
        let font_size = font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        let pixels = px(f32::from(font_size));
        let width = text.ch_advance(id, pixels)?;
        anyhow::ensure!(width > px(0.), "Invalid terminal font advance");
        let height = (text.ascent(id, pixels) + text.descent(id, pixels)).max(pixels * 1.25);
        Ok(Self {
            choice,
            font_size,
            cell: size(width, height),
            layout: TerminalLayout::default(),
        }
        .with_layout(Self::current(cx).layout))
    }

    pub(crate) fn with_layout(mut self, layout: TerminalLayout) -> Self {
        let layout = TerminalLayout {
            line_spacing: layout.line_spacing.min(8),
            padding: layout.padding.min(16),
        };
        self.cell.height +=
            px(f32::from(layout.line_spacing) - f32::from(self.layout.line_spacing));
        self.layout = layout;
        self
    }

    pub fn font_size_px(self) -> Pixels {
        px(f32::from(self.font_size))
    }

    pub fn font(self) -> Font {
        font(self.choice.family())
    }
}

pub fn set_font_size(requested: u16, cx: &mut App) {
    let current = TerminalTypography::current(cx);
    let font_size = requested.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
    if font_size == current.font_size {
        return;
    }
    match TerminalTypography::measure(current.choice, font_size, cx) {
        Ok(typography) => {
            let saved = crate::storage::directory()
                .map_err(Into::into)
                .and_then(|directory| {
                    std::fs::create_dir_all(&directory)?;
                    crate::write_json(&directory.join("terminal-font-size.json"), &font_size)
                });
            if let Err(error) = saved {
                eprintln!("Could not save terminal font size: {error}");
            }
            cx.set_global(typography);
        }
        Err(error) => eprintln!("Could not change terminal font size: {error}"),
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/terminal_font.rs"]
mod tests;
