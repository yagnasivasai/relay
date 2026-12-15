use gpui_kit::{App, Font, Global, Pixels, Result, Size, font, px, size};
use std::borrow::Cow;

pub const FONT_SIZE: Pixels = px(14.);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalFont {
    #[default]
    #[serde(alias = "consolas")]
    CascadiaMono,
    CascadiaMonoNf,
    JetBrainsMonoNl,
    Hack,
    IosevkaFixed,
}

impl TerminalFont {
    pub const ALL: [Self; 5] = [
        Self::CascadiaMono,
        Self::CascadiaMonoNf,
        Self::JetBrainsMonoNl,
        Self::Hack,
        Self::IosevkaFixed,
    ];

    pub fn family(self) -> &'static str {
        match self {
            Self::CascadiaMono => "Cascadia Mono",
            Self::CascadiaMonoNf => "Cascadia Mono NF",
            Self::JetBrainsMonoNl => "JetBrains Mono NL",
            Self::Hack => "Hack",
            Self::IosevkaFixed => "Iosevka Fixed",
        }
    }

    fn faces(self) -> &'static [&'static [u8]] {
        macro_rules! faces {
            ($directory:literal) => {
                &[
                    include_bytes!(concat!("../assets/fonts/", $directory, "/Regular.ttf")),
                    include_bytes!(concat!("../assets/fonts/", $directory, "/Bold.ttf")),
                    include_bytes!(concat!("../assets/fonts/", $directory, "/Italic.ttf")),
                    include_bytes!(concat!("../assets/fonts/", $directory, "/BoldItalic.ttf")),
                ]
            };
        }

        match self {
            Self::CascadiaMono => &[
                include_bytes!("../assets/fonts/cascadia-mono/Regular.ttf"),
                include_bytes!("../assets/fonts/cascadia-mono/Italic.ttf"),
            ],
            Self::CascadiaMonoNf => &[
                include_bytes!("../assets/fonts/cascadia-mono-nf/Regular.ttf"),
                include_bytes!("../assets/fonts/cascadia-mono-nf/Italic.ttf"),
            ],
            Self::JetBrainsMonoNl => faces!("jetbrains-mono-nl"),
            Self::Hack => faces!("hack"),
            Self::IosevkaFixed => &[],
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
            .iter()
            .flat_map(|choice| choice.faces().iter().copied())
            .map(Cow::Borrowed)
            .collect();
        cx.text_system().add_fonts(fonts)
    }

    pub fn current(cx: &App) -> Self {
        cx.try_global::<Self>().copied().unwrap_or_default()
    }

    pub fn measure(choice: TerminalFont, cx: &mut App) -> Result<Self> {
        if choice == TerminalFont::IosevkaFixed && cx.try_global::<IosevkaRegistered>().is_none() {
            let compressed: [&[u8]; 4] = [
                include_bytes!("../assets/fonts/iosevka-fixed/Regular.ttf.deflate"),
                include_bytes!("../assets/fonts/iosevka-fixed/Bold.ttf.deflate"),
                include_bytes!("../assets/fonts/iosevka-fixed/Italic.ttf.deflate"),
                include_bytes!("../assets/fonts/iosevka-fixed/BoldItalic.ttf.deflate"),
            ];
            let fonts = compressed
                .into_iter()
                .map(|data| {
                    miniz_oxide::inflate::decompress_to_vec_with_limit(data, 12 * 1024 * 1024)
                        .map(Cow::Owned)
                        .map_err(|error| {
                            std::io::Error::other(format!("Invalid Iosevka font: {error:?}"))
                        })
                })
                .collect::<std::io::Result<_>>()?;
            cx.text_system().add_fonts(fonts)?;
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
        let font = serde_json::from_str::<TerminalFont>(r#""consolas""#).unwrap();
        assert_eq!(font, TerminalFont::CascadiaMono);
        assert_eq!(serde_json::to_string(&font).unwrap(), r#""cascadia_mono""#);
    }
}
