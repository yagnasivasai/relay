use gpui_kit::{App, Font, Global, Pixels, Result, Size, font, px, size};
use std::borrow::Cow;

pub const FONT_SIZE: Pixels = px(14.);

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
            Self::CascadiaMono => Some(include_bytes!("../assets/fonts/cascadia-mono/Regular.ttf")),
            Self::JetBrainsMono => {
                Some(include_bytes!("../assets/fonts/jetbrains-mono/Regular.ttf"))
            }
            Self::Hack => Some(include_bytes!("../assets/fonts/hack/Regular.ttf")),
            Self::IosevkaFixed => None,
        }
    }
}

#[derive(Clone, Copy)]
pub struct TerminalTypography {
    pub choice: TerminalFont,
    pub cell: Size<Pixels>,
}

impl Global for TerminalTypography {}

struct IosevkaRegistered;
impl Global for IosevkaRegistered {}

impl Default for TerminalTypography {
    fn default() -> Self {
        Self {
            choice: TerminalFont::default(),
            cell: size(px(8.4), px(17.5)),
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

    pub fn measure(choice: TerminalFont, cx: &mut App) -> Result<Self> {
        if choice == TerminalFont::IosevkaFixed && cx.try_global::<IosevkaRegistered>().is_none() {
            let compressed = include_bytes!("../assets/fonts/iosevka-fixed/Regular.ttf.deflate");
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
        let width = text.ch_advance(id, FONT_SIZE)?;
        anyhow::ensure!(width > px(0.), "Invalid terminal font advance");
        let height =
            (text.ascent(id, FONT_SIZE) + text.descent(id, FONT_SIZE)).max(FONT_SIZE * 1.25);
        Ok(Self {
            choice,
            cell: size(width, height),
        })
    }

    pub fn font(self) -> Font {
        font(self.choice.family())
    }
}

#[cfg(test)]
mod tests {
    use super::TerminalFont;

    #[test]
    fn migrated_font_preference_uses_cascadia_mono() {
        for saved in [r#""consolas""#, r#""cascadia_mono_nf""#] {
            let font = serde_json::from_str::<TerminalFont>(saved).unwrap();
            assert_eq!(font, TerminalFont::CascadiaMono);
            assert_eq!(serde_json::to_string(&font).unwrap(), r#""cascadia_mono""#);
        }
    }

    #[test]
    fn migrated_jetbrains_preference_uses_regular_family() {
        let font = serde_json::from_str::<TerminalFont>(r#""jet_brains_mono_nl""#).unwrap();
        assert_eq!(font, TerminalFont::JetBrainsMono);
        assert_eq!(font.family(), "JetBrains Mono");
    }
}
