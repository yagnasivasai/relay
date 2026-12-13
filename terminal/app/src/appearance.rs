use crate::profiles::Transport;
use gpui_kit::component::{Icon, Theme, ThemeMode};
use gpui_kit::{App, AssetSource, Global, Result, SharedString, px, rgb};
use relay_terminal_core::Palette;
use std::borrow::Cow;

pub fn terminal_font() -> gpui_kit::Font {
    gpui_kit::font("Consolas")
}

pub const TERMINAL_BACKGROUND: u32 = 0x16191f;
pub const DISCONNECTED: u32 = 0xf29b9b;
const FOREGROUND: u32 = 0xdce3ee;
const CURSOR: u32 = 0xc2d8ee;
const BAR: u32 = 0x11151c;
const SURFACE: u32 = 0x202631;
const HOVER: u32 = 0x2a3443;
const BORDER: u32 = 0x384455;
const MUTED: u32 = 0xa6b3c4;
const BLUE: u32 = 0x6fb3ff;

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
        GitBranch,
        KeyRound,
        Link,
        Lock,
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

pub fn install(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::update(cx, |theme| {
        let colors = &mut theme.colors;
        colors.background = rgb(TERMINAL_BACKGROUND).into();
        colors.foreground = rgb(FOREGROUND).into();
        colors.title_bar = rgb(BAR).into();
        colors.title_bar_border = rgb(BORDER).into();
        colors.border = rgb(BORDER).into();
        colors.input = rgb(BORDER).into();
        colors.muted = rgb(SURFACE).into();
        colors.muted_foreground = rgb(MUTED).into();
        colors.accent = rgb(HOVER).into();
        colors.accent_foreground = rgb(FOREGROUND).into();
        colors.popover = rgb(SURFACE).into();
        colors.popover_foreground = rgb(FOREGROUND).into();
        colors.sidebar = rgb(SURFACE).into();
        colors.sidebar_border = rgb(BORDER).into();
        colors.sidebar_foreground = rgb(FOREGROUND).into();
        colors.secondary = rgb(SURFACE).into();
        colors.secondary_hover = rgb(HOVER).into();
        colors.secondary_active = rgb(BORDER).into();
        colors.secondary_foreground = rgb(FOREGROUND).into();
        colors.primary = rgb(BLUE).into();
        colors.primary_foreground = rgb(BAR).into();
        colors.ring = rgb(BLUE).into();
        colors.tab = rgb(BAR).into();
        colors.tab_bar = rgb(BAR).into();
        colors.tab_bar_segmented = rgb(BAR).into();
        colors.tab_active = rgb(TERMINAL_BACKGROUND).into();
        colors.tab_active_foreground = rgb(0xf1f1f1).into();
        colors.tab_foreground = rgb(MUTED).into();
        theme.radius = px(4.);
    });
}

pub fn palette() -> Palette {
    Palette {
        foreground: Some(FOREGROUND),
        background: Some(TERMINAL_BACKGROUND),
        cursor: Some(CURSOR),
        ansi: [
            0x1a202b, 0xe77783, 0x85be9c, 0xe2bd76, 0x74aff2, 0xc39ae4, 0x70c6ce, 0xd0d8e5,
            0x64738b, 0xff9ca6, 0xa9e0b5, 0xffd99a, 0x9dcbff, 0xe1b6ff, 0xa0e7ed, 0xf3f6fc,
        ]
        .map(Some),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalTheme {
    #[default]
    Relay,
    Midnight,
    Ember,
}

impl Global for TerminalTheme {}

impl TerminalTheme {
    pub const ALL: [Self; 3] = [Self::Relay, Self::Midnight, Self::Ember];

    pub fn label(self) -> &'static str {
        match self {
            Self::Relay => "Relay Dark",
            Self::Midnight => "Midnight Blue",
            Self::Ember => "Ember",
        }
    }

    pub fn palette(self) -> Palette {
        let (background, foreground, cursor, ansi) = match self {
            Self::Relay => return palette(),
            Self::Midnight => (
                0x101725,
                0xe1eafb,
                0x8dd6ff,
                [
                    0x18243a, 0xf17892, 0x83d9ae, 0xf4cd7b, 0x74afff, 0xc1a3fa, 0x6ad6ed, 0xd3dff4,
                    0x7289ae, 0xffa1b5, 0xabefc9, 0xffe3ad, 0xa4caff, 0xddc4ff, 0x9cecff, 0xf3f7ff,
                ],
            ),
            Self::Ember => (
                0x201917,
                0xf5e8d8,
                0xffce8a,
                [
                    0x2e2320, 0xf38378, 0xa8cc80, 0xeec276, 0x8ab9ef, 0xdba2cf, 0x7ecfc1, 0xe6d4c1,
                    0x927e70, 0xffa79d, 0xc5e5a3, 0xffdda2, 0xb3d4ff, 0xf3c3e9, 0xa7eadb, 0xfff4e7,
                ],
            ),
        };
        Palette {
            foreground: Some(foreground),
            background: Some(background),
            cursor: Some(cursor),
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

pub fn profile_icon(transport: &Transport) -> Option<Icon> {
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
            return Some(ssh_icon(
                ssh.ec2_key_pair || ssh.ec2_instance_connect.is_some(),
            ));
        }
        Transport::Telnet { .. } => "icons/ethernet-port.svg",
    };
    Some(Icon::default().path(path))
}
