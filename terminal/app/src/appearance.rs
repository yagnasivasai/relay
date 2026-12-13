use crate::profiles::Transport;
use gpui_kit::component::{Icon, Theme, ThemeMode};
use gpui_kit::{App, AssetSource, Result, SharedString, px, rgb};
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
        FileUp,
        FolderPlus,
        FolderUp,
        GitBranch,
        KeyRound,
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
