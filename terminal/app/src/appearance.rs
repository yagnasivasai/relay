use crate::profiles::Transport;
use gpui_kit::component::{Icon, Theme, ThemeMode};
use gpui_kit::{App, AssetSource, Result, SharedString, px, rgb};
use relay_terminal_core::Palette;
use std::borrow::Cow;

pub fn terminal_font() -> gpui_kit::Font {
    gpui_kit::font("Consolas")
}

pub const TERMINAL_BACKGROUND: u32 = 0x16191f;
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
        Clipboard, Download, FileUp, FolderPlus, FolderUp, GitBranch, Lock, Pencil, Terminal,
        Trash,
    ]
);

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(gpui_kit::assets::Assets
            .load(path)?
            .or(SftpIcons.load(path)?))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut assets = gpui_kit::assets::Assets.list(path)?;
        assets.extend(SftpIcons.list(path)?);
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

pub fn profile_icon(transport: &Transport) -> Icon {
    match transport {
        Transport::Local { command, .. } => {
            let program = command
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(command)
                .to_ascii_lowercase();
            match program.trim_end_matches(".exe") {
                "cmd" => Icon::default().path("icons/square-terminal.svg"),
                "powershell" | "pwsh" => Icon::default().path("icons/terminal.svg"),
                "bash" => Icon::default().path("icons/git-branch.svg"),
                _ => Icon::default().path("icons/terminal.svg"),
            }
        }
        Transport::Serial { .. } => Icon::default().path("icons/terminal.svg"),
        Transport::Ssh(_) => Icon::default().path("icons/lock.svg"),
        Transport::Telnet { .. } => Icon::default().path("icons/network.svg"),
    }
}
