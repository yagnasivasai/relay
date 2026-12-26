use crate::profiles::Transport;
use crate::terminal_core::Palette;
use gpui_kit::component::{Icon, Theme, ThemeMode};
use gpui_kit::{
    Animation, AnyElement, App, AssetSource, Bounds, Empty, Global, Hsla, IntoElement, Result,
    Rgba, SharedString, Styled, canvas, fill, point, px, rgb, size,
};
use std::borrow::Cow;

mod tab_effects;
use tab_effects::{tab_flames, tab_lightning};

pub const NEW_TAB: &str = "icons/plus.svg";

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TabAnimation {
    #[default]
    #[serde(alias = "fire")]
    FastLine,
    #[serde(rename = "burning_fire")]
    Fire,
    Wave,
    Lightning,
    Off,
}

impl Global for TabAnimation {}

impl TabAnimation {
    pub(crate) const ALL: [Self; 5] = [
        Self::FastLine,
        Self::Wave,
        Self::Fire,
        Self::Lightning,
        Self::Off,
    ];

    pub(crate) fn motion_allowed(cx: &App) -> bool {
        !cx.reduce_motion() && cx.try_global::<Self>() != Some(&Self::Off)
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::FastLine => "Fast line",
            Self::Fire => "Fire",
            Self::Wave => "Wave",
            Self::Lightning => "Lightning",
            Self::Off => "Off",
        }
    }

    pub(crate) fn animation(
        self,
        settings: crate::settings::tab_motion::TabMotionSettings,
    ) -> Animation {
        let (millis, fps) = match self {
            Self::FastLine => (1650, 24.),
            Self::Wave => (1100, 30.),
            Self::Fire => (950, 30.),
            Self::Lightning => (1500, 30.),
            Self::Off => (0, 30.),
        };
        Animation::new(settings.duration(millis))
            .repeat()
            .with_max_fps(fps)
    }

    pub(crate) fn effect(self, phase: f32, accent: Hsla, scale: f32) -> AnyElement {
        match self {
            Self::FastLine => tab_fast_line(phase, scale).into_any_element(),
            Self::Wave => tab_wave(phase, accent, scale).into_any_element(),
            Self::Fire => tab_flames(phase, scale).into_any_element(),
            Self::Lightning => tab_lightning(phase, scale).into_any_element(),
            Self::Off => Empty.into_any_element(),
        }
    }
}

pub(crate) fn tab_wave(phase: f32, accent: Hsla, scale: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| {
            if let Some(probe) = cx.try_global::<crate::workspace_smoke::TabWaveProbe>() {
                probe.record(phase);
            }
            if phase >= 1. {
                return;
            }
            let width = f32::from(bounds.size.width);
            let half_crest = width * 0.23 * scale;
            let center = (width + 2. * half_crest) * phase - half_crest;
            let mut left = (center - half_crest).max(0.);
            let end = (center + half_crest).min(width);
            while left < end {
                let right = (left + 2.).min(end);
                let distance = ((left + right) * 0.5 - center) / half_crest;
                let crest = (1. - distance * distance).max(0.).powi(2);
                let height = px(11. * scale * crest);
                window.paint_quad(fill(
                    Bounds::new(
                        point(bounds.left() + px(left), bounds.bottom() - height),
                        size(px(right - left), height),
                    ),
                    accent.opacity(0.2 + 0.55 * crest),
                ));
                left = right;
            }
        },
    )
    .size_full()
}

fn tab_fast_line(phase: f32, scale: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| {
            // Keep the stroke inside the tab strip's scroll clip.
            let bounds = Bounds::new(
                bounds.origin + point(px(1.), px(1.)),
                bounds.size - size(px(2.), px(2.)),
            );
            let width = f32::from(bounds.size.width);
            let height = f32::from(bounds.size.height);
            if width < 10. || height < 10. {
                return;
            }
            let perimeter = 2. * (width + height);
            let edges = [
                (width, 0., true, false),
                (height, width, false, false),
                (width, width + height, true, true),
                (height, 2. * width + height, false, true),
            ];

            let mut visible_hotspot = false;
            let clip = window.content_mask().bounds;
            for (length, offset, horizontal, reverse) in edges {
                let segments = (length / 3.).ceil() as usize;
                let step = length / segments as f32;
                for index in 0..segments {
                    let start = index as f32 * step;
                    let position = (offset + start + step * 0.5) / perimeter;
                    let behind = (phase - position).rem_euclid(1.);
                    let heat =
                        (behind / (0.035 * scale)).min(1.) * (1. - behind / (0.55 * scale)).max(0.);
                    let flicker =
                        0.88 + 0.12 * (std::f32::consts::TAU * (position * 11. - phase * 3.)).sin();
                    let along = if reverse {
                        length - start - step
                    } else {
                        start
                    };

                    for (depth, color) in [
                        (
                            5.,
                            Rgba {
                                r: 1.,
                                g: 0.23,
                                b: 0.02,
                                a: 0.28 * heat * flicker,
                            },
                        ),
                        (
                            3.,
                            Rgba {
                                r: 1.,
                                g: 0.34,
                                b: 0.03,
                                a: 0.48 * heat * flicker,
                            },
                        ),
                        (
                            2.,
                            Rgba {
                                r: 1.,
                                g: 0.25 + 0.58 * heat,
                                b: 0.04 + 0.40 * heat,
                                a: 0.58 + 0.42 * heat * flicker,
                            },
                        ),
                    ] {
                        let depth = depth * scale;
                        let (x, y, w, h) = match (horizontal, reverse) {
                            (true, false) => (along, 0., step, depth),
                            (false, false) => (width - depth, along, depth, step),
                            (true, true) => (along, height - depth, step, depth),
                            (false, true) => (0., along, depth, step),
                        };
                        if color.a == 0. {
                            continue;
                        }
                        let quad =
                            Bounds::new(bounds.origin + point(px(x), px(y)), size(px(w), px(h)));
                        visible_hotspot |= heat > 0.5 && quad.intersects(&clip);
                        window.paint_quad(fill(quad, color));
                    }
                }
            }
            if visible_hotspot
                && let Some(probe) = cx.try_global::<crate::workspace_smoke::FastLineProbe>()
            {
                probe.record(phase, window.is_window_active() && !cx.reduce_motion());
            }
        },
    )
    .size_full()
}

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
        include_bytes!("../../assets/profile-git.svg"),
    ),
    (
        "profiles/powershell.svg",
        include_bytes!("../../assets/profile-powershell.svg"),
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

const CHROME_BAR_TINT: f32 = 0.07;
const CHROME_SURFACE_TINT: f32 = 0.10;
const CHROME_HOVER_TINT: f32 = 0.15;
const CHROME_BORDER_TINT: f32 = 0.24;
const CHROME_MUTED_TEXT_TINT: f32 = 0.20;
const CHROME_SELECTED_TAB_TINT: f32 = 0.20;

fn relative_luminance(color: gpui_kit::Hsla) -> f32 {
    fn linear(channel: f32) -> f32 {
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    }
    let color = gpui_kit::Rgba::from(color);
    0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
}

fn primary_foreground(accent: gpui_kit::Hsla) -> gpui_kit::Hsla {
    let luminance = relative_luminance(accent) + 0.05;
    if luminance / 0.05 >= 1.05 / luminance {
        rgb(0x000000).into()
    } else {
        rgb(0xffffff).into()
    }
}

pub(crate) fn contrast_ratio(first: gpui_kit::Hsla, second: gpui_kit::Hsla) -> f32 {
    let first = relative_luminance(first);
    let second = relative_luminance(second);
    (first.max(second) + 0.05) / (first.min(second) + 0.05)
}

fn readable_chrome_text(
    preferred: gpui_kit::Hsla,
    fallback: gpui_kit::Hsla,
    surfaces: &[gpui_kit::Hsla],
) -> gpui_kit::Hsla {
    let minimum = |color| {
        surfaces
            .iter()
            .map(|surface| contrast_ratio(color, *surface))
            .fold(f32::INFINITY, f32::min)
    };
    if minimum(preferred) >= 4.5 {
        return preferred;
    }
    if minimum(fallback) >= 4.5 {
        return fallback;
    }
    let black = rgb(0x000000).into();
    let white = rgb(0xffffff).into();
    if minimum(black) >= minimum(white) {
        black
    } else {
        white
    }
}

fn readable_status(
    color: gpui_kit::Hsla,
    foreground: gpui_kit::Hsla,
    surfaces: &[gpui_kit::Hsla],
) -> gpui_kit::Hsla {
    for step in 0..=16 {
        let candidate = color.blend(foreground.opacity(step as f32 / 16.));
        if surfaces
            .iter()
            .all(|surface| contrast_ratio(candidate, *surface) >= 4.5)
        {
            return candidate;
        }
    }
    readable_chrome_text(foreground, foreground, surfaces)
}

pub fn apply_theme(choice: TerminalTheme, cx: &mut App) {
    let palette = choice.palette();
    let background = gpui_kit::Hsla::from(rgb(palette.background.unwrap_or(0x282a36)));
    let foreground = gpui_kit::Hsla::from(rgb(palette.foreground.unwrap_or(0xf8f8f2)));
    let accent = gpui_kit::Hsla::from(rgb(palette.ansi[4].unwrap_or(0xbd93f9)));
    let bar = background.blend(foreground.opacity(CHROME_BAR_TINT));
    let surface = background.blend(foreground.opacity(CHROME_SURFACE_TINT));
    let hover = background.blend(foreground.opacity(CHROME_HOVER_TINT));
    let border = background.blend(foreground.opacity(CHROME_BORDER_TINT));
    let muted = foreground.blend(background.opacity(CHROME_MUTED_TEXT_TINT));
    let selected_tab = bar.blend(accent.opacity(CHROME_SELECTED_TAB_TINT));
    let mode = if background.l >= 0.5 {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    Theme::change(mode, None, cx);
    Theme::update(cx, |theme| {
        theme.radius = crate::ui::tokens::CONTROL_RADIUS;
        theme.radius_lg = crate::ui::tokens::PANEL_RADIUS;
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
        colors.muted_foreground =
            readable_chrome_text(muted, foreground, &[background, surface, bar]);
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
        colors.secondary_foreground =
            readable_chrome_text(foreground, foreground, &[surface, hover, border]);
        colors.primary = accent;
        colors.primary_foreground = primary_foreground(accent);
        colors.ring = accent;
        colors.tab = bar;
        colors.tab_bar = bar;
        colors.tab_bar_segmented = bar;
        colors.tab_active = selected_tab;
        colors.tab_active_foreground =
            readable_chrome_text(foreground, foreground, &[selected_tab, border]);
        colors.tab_foreground = readable_chrome_text(muted, foreground, &[bar, hover, border]);
        let status_surfaces = [background, surface, hover, border, selected_tab];
        colors.danger = readable_status(colors.danger, foreground, &status_surfaces);
        colors.warning = readable_status(colors.warning, foreground, &status_surfaces);
        colors.success = readable_status(colors.success, foreground, &status_surfaces);
        colors.danger_foreground = primary_foreground(colors.danger);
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

#[cfg(test)]
#[path = "../../../tests/unit/appearance.rs"]
mod tests;
