use crate::profiles::Transport;
use gpui_kit::component::{Icon, Theme, ThemeMode};
use gpui_kit::{App, AssetSource, Global, Result, SharedString, px, rgb};
use relay_terminal_core::Palette;
use std::borrow::Cow;

pub const NEW_TAB: &str = "icons/plus.svg";

gpui_kit::assets::icon_assets!(
    SftpIcons,
    [
        Clipboard,
        Download,
        EthernetPort,
        File,
        FileUp,
        Folder,
        FolderPlus,
        FolderUp,
        KeyRound,
        Link,
        MonitorCloud,
        Pencil,
        SquareTerminal,
        Terminal,
        Trash,
        Usb,
    ]
);

pub struct Assets;

const PROFILE_ICONS: [(&str, &[u8]); 2] = [
    (
        "profiles/git.svg",
        include_bytes!("../assets/profile-git.svg"),
    ),
    (
        "profiles/powershell.svg",
        include_bytes!("../assets/profile-powershell.svg"),
    ),
];

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, svg)) = PROFILE_ICONS.iter().find(|(name, _)| *name == path) {
            return Ok(Some(Cow::Borrowed(svg)));
        }
        if let Some(svg) = SftpIcons.load(path)? {
            return Ok(Some(svg));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut assets = gpui_kit::assets::Assets.list(path)?;
        assets.extend(SftpIcons.list(path)?);
        assets.extend(
            PROFILE_ICONS
                .iter()
                .filter(|(name, _)| name.starts_with(path))
                .map(|(name, _)| SharedString::from(*name)),
        );
        Ok(assets)
    }
}

pub fn apply_theme(choice: TerminalTheme, cx: &mut App) {
    let palette = choice.palette();
    let background = gpui_kit::Hsla::from(rgb(palette.background.unwrap_or(0x282a36)));
    let foreground = gpui_kit::Hsla::from(rgb(palette.foreground.unwrap_or(0xf8f8f2)));
    let accent = gpui_kit::Hsla::from(rgb(palette.ansi[4].unwrap_or(0xbd93f9)));
    let bar = background.blend(foreground.opacity(0.07));
    let surface = background.blend(foreground.opacity(0.10));
    let hover = background.blend(foreground.opacity(0.15));
    let border = background.blend(foreground.opacity(0.24));
    let muted = foreground.blend(background.opacity(0.20));
    let mode = if background.l >= 0.5 {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    Theme::change(mode, None, cx);
    Theme::update(cx, |theme| {
        let colors = &mut theme.colors;
        colors.background = background;
        colors.foreground = foreground;
        colors.title_bar = bar;
        colors.title_bar_border = border;
        colors.status_bar = bar;
        colors.status_bar_border = border;
        colors.border = border;
        colors.input = border;
        colors.muted = surface;
        colors.muted_foreground = muted;
        colors.accent = hover;
        colors.accent_foreground = foreground;
        colors.popover = surface;
        colors.popover_foreground = foreground;
        colors.sidebar = surface;
        colors.sidebar_border = border;
        colors.sidebar_foreground = foreground;
        colors.secondary = surface;
        colors.secondary_hover = hover;
        colors.secondary_active = border;
        colors.secondary_foreground = foreground;
        colors.primary = accent;
        colors.primary_foreground = if accent.l >= 0.5 {
            rgb(0x101010).into()
        } else {
            rgb(0xffffff).into()
        };
        colors.ring = accent;
        colors.tab = bar;
        colors.tab_bar = bar;
        colors.tab_bar_segmented = bar;
        colors.tab_active = bar.blend(accent.opacity(0.20));
        colors.tab_active_foreground = foreground;
        colors.tab_foreground = muted;
        theme.radius = px(4.);
    });
    cx.set_global(choice);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalTheme {
    #[default]
    DraculaDefault,
    GitHubDark,
    GruvboxLight,
    MiasmaDefault,
    TomorrowDefault,
}

impl Global for TerminalTheme {}

impl TerminalTheme {
    pub const ALL: [Self; 5] = [
        Self::DraculaDefault,
        Self::GitHubDark,
        Self::GruvboxLight,
        Self::MiasmaDefault,
        Self::TomorrowDefault,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::DraculaDefault => "Dracula Default",
            Self::GitHubDark => "GitHub Dark",
            Self::GruvboxLight => "Gruvbox Light",
            Self::MiasmaDefault => "Miasma Default",
            Self::TomorrowDefault => "Tomorrow Default",
        }
    }

    pub fn palette(self) -> Palette {
        let (background, foreground, cursor, selection, ansi) = match self {
            Self::DraculaDefault => (
                0x282a36,
                0xf8f8f2,
                0xff79c6,
                Some(0x44475a),
                [
                    0x21222c, 0xff5555, 0x50fa7b, 0xf1fa8c, 0xbd93f9, 0xff79c6, 0x8be9fd, 0xf8f8f2,
                    0x6272a4, 0xff6e6e, 0x69ff94, 0xffffa5, 0xd6acff, 0xff92df, 0xa4ffff, 0xffffff,
                ],
            ),
            Self::GitHubDark => (
                0x010409,
                0xe6edf3,
                0xf78166,
                Some(0x264f78),
                [
                    0x484f58, 0xff7b72, 0x3fb950, 0xd29922, 0x58a6ff, 0xbc8cff, 0x39c5cf, 0xb1bac4,
                    0x6e7681, 0xffa198, 0x56d364, 0xe3b341, 0x79c0ff, 0xd2a8ff, 0x56d4dd, 0xffffff,
                ],
            ),
            Self::GruvboxLight => (
                0xfbf1c7,
                0x3c3836,
                0xd65d0e,
                Some(0x3c3836),
                [
                    0xfbf1c7, 0xcc241d, 0x98971a, 0xd79921, 0x458588, 0xb16286, 0x689d6a, 0x7c6f64,
                    0x928374, 0x9d0006, 0x79740e, 0xb57614, 0x076678, 0x8f3f71, 0x427b58, 0x3c3836,
                ],
            ),
            Self::MiasmaDefault => (
                0x222222,
                0xc2c2b0,
                0xb36d43,
                Some(0xe5c47b),
                [
                    0x000000, 0x685742, 0x5f875f, 0xb36d43, 0x78824b, 0xbb7744, 0xc9a554, 0xd7c483,
                    0x666666, 0x685742, 0x5f875f, 0xb36d43, 0x78824b, 0xbb7744, 0xc9a554, 0xd7c483,
                ],
            ),
            Self::TomorrowDefault => (
                0xffffff,
                0x4d4d4c,
                0xeab700,
                Some(0xd6d6d6),
                [
                    0x000000, 0xc82829, 0x718c00, 0xeab700, 0x4271ae, 0x8959a8, 0x3e999f, 0xffffff,
                    0x000000, 0xc82829, 0x718c00, 0xeab700, 0x4271ae, 0x8959a8, 0x3e999f, 0xffffff,
                ],
            ),
        };
        Palette {
            foreground: Some(foreground),
            background: Some(background),
            cursor: Some(cursor),
            selection,
            ansi: ansi.map(Some),
        }
    }
}

fn ssh_icon_path(ec2: bool) -> &'static str {
    if ec2 {
        "icons/monitor-cloud.svg"
    } else {
        "icons/key-round.svg"
    }
}

pub fn ssh_icon(ec2: bool) -> Icon {
    Icon::default().path(ssh_icon_path(ec2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_and_ec2_icons_are_distinct_and_embedded() {
        let ssh = ssh_icon_path(false);
        let ec2 = ssh_icon_path(true);
        assert_ne!(ssh, ec2);
        for path in [ssh, ec2] {
            let svg = Assets.load(path).unwrap().expect(path);
            assert!(std::str::from_utf8(&svg).unwrap().contains("<svg"));
        }
    }
}

pub fn profile_icon(transport: &Transport) -> Icon {
    let path = match transport {
        Transport::Local { command, .. } => {
            let program = command
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(command)
                .to_ascii_lowercase();
            match program.trim_end_matches(".exe") {
                "cmd" => "icons/square-terminal.svg",
                "powershell" | "pwsh" => "profiles/powershell.svg",
                "bash" => "profiles/git.svg",
                _ => "icons/terminal.svg",
            }
        }
        Transport::Serial { .. } => "icons/usb.svg",
        Transport::Ssh(ssh) => {
            ssh_icon_path(ssh.ec2_key_pair || ssh.ec2_instance_connect.is_some())
        }
        Transport::Telnet { .. } => "icons/ethernet-port.svg",
    };
    Icon::default().path(path)
}
