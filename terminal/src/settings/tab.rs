//! Settings navigation and preference controls in a workspace tab.

use super::{
    command_library::CommandLibrary,
    tab_motion::TabMotionSliders,
    toolbox::{Tool, Toolbox},
    updates::{self, Update},
};
use crate::appearance::TerminalTheme;
use crate::panel_layout::{self, Part};
use crate::ui::RelayStyle as _;
use crate::workspace::{WorkspaceTool, quick_switcher::SwitcherAction};
use crate::*;
use gpui_kit::base::Selectable as _;

#[path = "../../../tests/smoke/settings.rs"]
pub(crate) mod smoke;

pub(crate) const ABOUT_ICON_SIZE: Pixels = px(64.);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Category {
    General,
    Ssh,
    CommandLibrary,
    Launch(WorkspaceTool),
    Kubernetes,
    Tool(Tool),
    About,
}

impl Category {
    const UTILITIES: [Tool; 4] = [Tool::Subnet, Tool::Network, Tool::Cron, Tool::Api];
    const UTILITIES_PAGE: Self = Self::Tool(Self::UTILITIES[0]);
    const ALL: [Self; 6] = [
        Self::General,
        Self::CommandLibrary,
        Self::Kubernetes,
        Self::Ssh,
        Self::UTILITIES_PAGE,
        Self::About,
    ];

    fn sidebar_entry(self) -> Self {
        match self {
            Self::Tool(_) => Self::UTILITIES_PAGE,
            _ => self,
        }
    }

    fn section_label(self) -> &'static str {
        match self {
            Self::Tool(_) => "Utilities",
            Self::Launch(WorkspaceTool::Broadcast | WorkspaceTool::Tunnels) => "SSH",
            Self::Launch(WorkspaceTool::Kubernetes | WorkspaceTool::KubernetesForwards) => {
                "Kubernetes"
            }
            entry => entry.label(),
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Ssh => "SSH",
            Self::CommandLibrary => "Command library",
            Self::Launch(WorkspaceTool::Broadcast) => "Broadcast",
            Self::Launch(WorkspaceTool::Tunnels) => "Tunnels",
            Self::Kubernetes => "Kubernetes",
            Self::Launch(WorkspaceTool::Kubernetes) => "Dashboard",
            Self::Launch(WorkspaceTool::KubernetesForwards) => "Port forwarding",
            Self::Tool(tool) => tool.label(),
            Self::About => "About Relay",
        }
    }

    const fn search_entry(self, keywords: &'static str) -> (Self, &'static str, &'static str) {
        (self, self.label(), keywords)
    }
}

struct ProfileStatus {
    notes: Vec<String>,
    damaged: Vec<(&'static str, bool)>,
    recording: Result<bool, String>,
}

impl ProfileStatus {
    fn load() -> Self {
        let mut damaged = Vec::new();
        if let Ok(dir) = storage::directory() {
            for name in ["settings.json", "state.json"] {
                if preferences::load_document(&dir.join(name)).is_err() {
                    let valid = std::fs::read(dir.join(format!("{name}.bak")))
                        .ok()
                        .is_some_and(|bytes| {
                            serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(
                                &bytes,
                            )
                            .is_ok()
                        });
                    damaged.push((name, valid));
                }
            }
        }
        Self {
            notes: preferences::take_migration_notes(),
            damaged,
            recording: session_log::enabled().map_err(|e| e.to_string()),
        }
    }
}

pub(crate) struct SettingsTab {
    profile: ProfileStatus,
    category: Category,
    updates: UpdateStatus,
    pub(crate) focus: FocusHandle,
    pub(crate) motion: Entity<TabMotionSliders>,
    search: Entity<InputState>,
    toolbox: Entity<Toolbox>,
    command_library: Entity<CommandLibrary>,
    jump: Option<&'static str>,
    pending_jump: Rc<Cell<bool>>,
    scroll: ScrollHandle,
}

#[derive(Default)]
enum UpdateStatus {
    #[default]
    Idle,
    Checking,
    Current,
    Available(Update),
    Failed,
}

const OPTIONS: &[(Category, &str, &str)] = &[
    (
        Category::About,
        "Version",
        "software build platform architecture",
    ),
    (
        Category::General,
        "Quick tab switcher",
        "features tab switching search tabs ctrl shift k",
    ),
    (Category::About, "License", "mit source code github"),
    (Category::About, "Updates", "check download latest release"),
    (
        Category::General,
        "Theme",
        "appearance color palette dark light",
    ),
    (
        Category::General,
        "Compact mode",
        "appearance density spacing padding rows compact layout",
    ),
    (
        Category::General,
        "Reduce motion",
        "appearance accessibility disable animations",
    ),
    (
        Category::General,
        "Active tab animation",
        "appearance effect fast line wave fire lightning off size speed",
    ),
    (
        Category::General,
        "Command timestamps",
        "terminal show run time ssh shell clock",
    ),
    (
        Category::General,
        "Restore scrollback",
        "workspace restart previous terminal output history",
    ),
    (
        Category::General,
        "Clear saved scrollback",
        "workspace remove old terminal output history",
    ),
    (Category::General, "Font", "terminal typeface font family"),
    (Category::General, "Font size", "terminal text zoom"),
    (Category::General, "Line spacing", "terminal line height"),
    (Category::General, "Padding", "terminal spacing margins"),
    (
        Category::General,
        "Default profile",
        "terminal startup shell",
    ),
    (
        Category::Ssh,
        "Saved connections",
        "ssh & cloud ec2 login add edit jump host folder import",
    ),
    (
        Category::Ssh,
        "SSH auto-reconnect",
        "ssh keepalive keep-alive interval keep alive idle timeout attempts retries missed probes",
    ),
    Category::CommandLibrary
        .search_entry("saved recent snippets templates docker git linux windows shell"),
    Category::Launch(WorkspaceTool::Broadcast).search_entry("send command"),
    Category::Tool(Tool::Network).search_entry("host diagnostics latency route"),
    Category::Tool(Tool::Subnet).search_entry("ipv4 cidr netmask network"),
    Category::Tool(Tool::Api).search_entry("http https curl request"),
    Category::Tool(Tool::Cron).search_entry("crontab schedule next runs"),
    Category::Launch(WorkspaceTool::Tunnels).search_entry("port forwards remote host local port"),
    Category::Launch(WorkspaceTool::Kubernetes).search_entry("k8s open dashboard clusters kubectl"),
    Category::Launch(WorkspaceTool::KubernetesForwards)
        .search_entry("k8s port forwards service local port"),
    (
        Category::General,
        "Record new sessions",
        "session logs transcript logging",
    ),
    (
        Category::General,
        "Open session logs",
        "files transcripts folder",
    ),
    (
        Category::General,
        "Open with Relay in File Explorer",
        "windows integration context menu right click folders",
    ),
];

fn matching_options(query: &str) -> impl Iterator<Item = (Category, &'static str)> + '_ {
    static INDEX: std::sync::LazyLock<Vec<(Category, &'static str, String)>> =
        std::sync::LazyLock::new(|| {
            OPTIONS
                .iter()
                .copied()
                .chain(SwitcherAction::ALL.map(|action| {
                    (
                        Category::General,
                        action.title(),
                        "features quick tab switcher",
                    )
                }))
                .map(|(category, label, keywords)| {
                    let mut text = format!("{} {label} {keywords}", category.section_label());
                    if category == Category::General && label == "Theme" {
                        for theme in TerminalTheme::ALL {
                            text.push(' ');
                            text.push_str(theme.label());
                        }
                    }
                    (category, label, text.to_lowercase())
                })
                .collect()
        });
    INDEX.iter().filter_map(move |(category, label, text)| {
        query
            .split_whitespace()
            .all(|word| text.contains(word))
            .then_some((*category, *label))
    })
}

impl SettingsTab {
    fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        if matches!(self.updates, UpdateStatus::Checking) {
            return;
        }
        self.updates = UpdateStatus::Checking;
        let check = cx.background_executor().spawn(async { updates::check() });
        cx.spawn(async move |tab, cx| {
            let status = match check.await {
                Ok(Some(update)) => UpdateStatus::Available(update),
                Ok(None) => UpdateStatus::Current,
                Err(error) => {
                    eprintln!("Relay update check failed: {error:#}");
                    UpdateStatus::Failed
                }
            };
            let _ = tab.update(cx, |tab, cx| {
                tab.updates = status;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn navigate(&mut self, category: Category, jump: Option<&'static str>) {
        self.category = category;
        self.jump = jump;
        self.pending_jump.set(jump.is_some());
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    fn option(&self, label: &'static str, element: impl IntoElement, cx: &App) -> Div {
        let row = div().child(element);
        if self.jump != Some(label) {
            return panel_layout::track(row, Part::SettingsOption(label), cx);
        }
        let scroll = self.scroll.clone();
        let pending = self.pending_jump.clone();
        row.rounded(ui::tokens::CONTROL_RADIUS)
            .border_1()
            .border_color(cx.theme().ring)
            .p(ui::space::SM)
            .on_children_prepainted(move |children, window, cx| {
                if !pending.replace(false) {
                    return;
                }
                if let Some(target) = children.first() {
                    let viewport = scroll.bounds();
                    let delta = (target.bottom() - viewport.bottom() + ui::space::MD)
                        .min(target.top() - viewport.top());
                    if delta > px(0.) {
                        let scroll = scroll.clone();
                        window.defer(cx, move |window, _| {
                            scroll.set_offset(scroll.offset() - point(px(0.), delta));
                            window.refresh();
                        });
                    }
                }
            })
    }
}

#[derive(Clone, Default)]
struct SwitcherFeatures(std::collections::BTreeSet<String>);
impl Global for SwitcherFeatures {}

const FEATURES_FILE: &str = "quick-switcher.json";

pub(crate) fn smoke_features(cx: &mut App) {
    let mut keys: std::collections::BTreeSet<String> = SwitcherAction::ALL
        .into_iter()
        .map(|action| action.key().to_owned())
        .collect();
    keys.insert(QUICK_SWITCHER.into());
    cx.set_global(SwitcherFeatures(keys));
}

pub(crate) const QUICK_SWITCHER: &str = "quick-switcher";

pub(crate) fn load_features(cx: &mut App) {
    match preference_path(FEATURES_FILE).and_then(|path| read_json(&path)) {
        Ok(values) => cx.set_global(SwitcherFeatures(values)),
        Err(error) => eprintln!("Could not load optional features: {error}"),
    }
}

pub(crate) fn feature_enabled(key: &str, cx: &App) -> bool {
    cx.try_global::<SwitcherFeatures>()
        .is_some_and(|features| features.0.contains(key))
}

fn set_feature(key: &str, enabled: bool, cx: &mut App) -> gpui_kit::Result<()> {
    let mut features: std::collections::BTreeSet<String> =
        read_json(&preference_path(FEATURES_FILE)?)?;
    if enabled {
        features.insert(key.to_owned());
    } else {
        features.remove(key);
    }
    save_preference(FEATURES_FILE, &features)?;
    cx.set_global(SwitcherFeatures(features));
    Ok(())
}

fn save_preference(file: &str, value: &impl serde::Serialize) -> gpui_kit::Result<()> {
    write_json(&preference_path(file)?, value)
}

fn profile_notice(tab: &Entity<SettingsTab>, cx: &App) -> Div {
    let profile = &tab.read(cx).profile;
    let mut panel = div()
        .flex()
        .flex_col()
        .gap(ui::space::SM)
        .children(profile.notes.iter().cloned().map(|note| div().child(note)));
    for &(name, available) in &profile.damaged {
        if !available {
            panel=panel.child(div().child(format!("Cannot read {name}. No readable backup found. Repair the file in the profile folder.")));
            continue;
        }
        let target = tab.clone();
        panel = panel
            .child(div().child(format!(
                "Cannot read {name}. Restore the previous copy and keep the damaged original."
            )))
            .child(
                ui::button(name)
                    .outline()
                    .label(format!("Restore {name}"))
                    .on_click(move |_, window, cx| {
                        let result = storage::directory()
                            .map_err(Into::into)
                            .and_then(|dir| preferences::restore(&dir, name));
                        if result.is_ok() {
                            target.update(cx, |state, _| {
                                state.profile.damaged.retain(|(item, _)| *item != name);
                                state.profile.recording =
                                    session_log::enabled().map_err(|e| e.to_string());
                                state.profile.notes.push(format!(
                                    "Restored {name}. Restart Relay to reload all preferences."
                                ));
                            });
                        }
                        report(result, window, cx);
                    }),
            );
    }
    let target = tab.clone();
    panel
        .child(
            ui::button("preferences-folder")
                .outline()
                .label("Open folder")
                .on_click(|_, window, cx| {
                    report(
                        storage::directory()
                            .and_then(|dir| {
                                std::process::Command::new("explorer.exe")
                                    .arg(dir)
                                    .spawn()
                                    .map(|_| ())
                            })
                            .map_err(Into::into),
                        window,
                        cx,
                    );
                }),
        )
        .when(!profile.notes.is_empty(), |panel| {
            panel.child(ui::button("dismiss-migration").label("Dismiss").on_click(
                move |_, _, cx| {
                    target.update(cx, |state, _| state.profile.notes.clear());
                    cx.refresh_windows();
                },
            ))
        })
}

fn report(result: gpui_kit::Result<()>, window: &mut Window, cx: &mut App) {
    if let Err(error) = result {
        crate::ui::toast(
            window,
            cx,
            gpui_component::notification::NotificationType::Error,
            &error.to_string(),
        );
    }
    cx.refresh_windows();
}

fn preference(
    tab: &Entity<SettingsTab>,
    label: &'static str,
    description: &'static str,
    control: impl IntoElement,
    cx: &App,
) -> Div {
    let row = ui::setting_row(cx, label, description, control);
    tab.read(cx).option(label, row, cx)
}

fn theme_picker(tab: &Entity<SettingsTab>, width: Pixels, cx: &App) -> Div {
    let selected = *cx.global::<TerminalTheme>();
    let columns = if width >= px(610.) { 3 } else { 2 };
    let cards = div()
        .grid()
        .grid_cols(columns)
        .gap(ui::density(cx).control_gap())
        .children(TerminalTheme::ALL.into_iter().map(|choice| {
            let current = choice == selected;
            let preset = choice.preset();
            let preview = div()
                .h(px(26.))
                .px(ui::space::XS)
                .flex()
                .items_center()
                .justify_between()
                .gap(ui::space::XS)
                .rounded(ui::tokens::CONTROL_RADIUS)
                .border_1()
                .border_color(Hsla::from(rgb(preset.foreground)).opacity(0.25))
                .bg(rgb(preset.background))
                .text_color(rgb(preset.foreground))
                .font_family(ui::tokens::CODE_FONT)
                .caption_text()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .child("$ relay")
                        .child(div().w(px(2.)).h(px(11.)).bg(rgb(preset.cursor))),
                )
                .child(
                    div().flex().gap(px(2.)).children(
                        preset.ansi[1..=6]
                            .iter()
                            .map(|&color| div().size(px(6.)).rounded(px(1.)).bg(rgb(color))),
                    ),
                );
            ui::button(("theme-preset", choice as usize))
                .outline()
                .h(px(56.))
                .px(ui::space::XS)
                .selected(current)
                .toggled(current)
                .when(current, |button| button.border_color(cx.theme().ring))
                .accessibility_label(preset.label)
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(ui::space::XS)
                        .child(preview)
                        .child(
                            div()
                                .px(px(2.))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(ui::space::XS)
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_ellipsis()
                                        .field_label()
                                        .child(preset.label),
                                )
                                .when(current, |label| {
                                    label
                                        .child(Icon::new(IconName::Check).size(px(12.)).flex_none())
                                }),
                        ),
                )
                .on_click(move |_, window, cx| {
                    if choice == *cx.global::<TerminalTheme>() {
                        return;
                    }
                    match save_preference(preferences::TERMINAL_THEME_PREFERENCE, &choice) {
                        Ok(()) => appearance::apply_theme(choice, cx),
                        Err(error) => report(Err(error), window, cx),
                    }
                })
        }));
    let card = panel_layout::track_option(ui::settings_card(cx), cx)
        .flex()
        .flex_col()
        .gap(ui::space::SM)
        .child(div().section_heading(cx).child("Theme"))
        .child(cards);
    tab.read(cx).option("Theme", card, cx)
}

fn about_panel(tab: &Entity<SettingsTab>, cx: &App) -> Div {
    let version = updates::installed_version();
    let channel = updates::release_channel();
    let architecture = updates::architecture();
    let commit = option_env!("RELAY_GIT_COMMIT").unwrap_or("commit unavailable");
    let build = format!("Version {version} · {channel} · {commit} · Windows {architecture}");

    let state = tab.read(cx);
    let muted = cx.theme().muted_foreground;
    ui::preference_stack().child(
        div()
            .flex()
            .items_start()
            .gap(ui::space::LG)
            .py(ui::space::SM)
            .child(img("relay.png").size(ABOUT_ICON_SIZE).flex_none())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(ui::space::XS)
                    .child(div().page_heading(cx).child("Relay"))
                    .child(
                        div()
                            .body_text(cx)
                            .child("A native Windows terminal for local shells, SSH, and SFTP."),
                    )
                    .child(state.option(
                        "Version",
                        div().body_text(cx).text_color(muted).child(build),
                        cx,
                    ))
                    .child(
                        state.option(
                            "License",
                            div()
                                .pt(ui::space::XS)
                                .flex()
                                .flex_col()
                                .gap(ui::space::XS)
                                .child(
                                    div()
                                        .body_text(cx)
                                        .text_color(muted)
                                        .child("Copyright © 2026 YegnaSivasai"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_x(ui::space::SM)
                                        .child(
                                            div().body_text(cx).text_color(muted).child(
                                                "Free and open source under the MIT License.",
                                            ),
                                        )
                                        .child(
                                            ui::button("about-source")
                                                .link()
                                                .label("Source code")
                                                .on_click(|_, _, cx| {
                                                    cx.open_url(updates::REPOSITORY)
                                                }),
                                        )
                                        .child(
                                            ui::button("about-license")
                                                .link()
                                                .label("License")
                                                .on_click(|_, _, cx| {
                                                    cx.open_url(concat!(
                                                        "https://github.com/YegnaSivasai/relay",
                                                        "/blob/main/LICENSE"
                                                    ))
                                                }),
                                        ),
                                ),
                            cx,
                        ),
                    )
                    .child(about_actions(tab, cx)),
            ),
    )
}

fn about_actions(tab: &Entity<SettingsTab>, cx: &App) -> Div {
    let state = tab.read(cx);
    let (status, download) = match &state.updates {
        UpdateStatus::Idle => (None, None),
        UpdateStatus::Checking => (Some("Checking GitHub…".into()), None),
        UpdateStatus::Current => (Some("Relay is up to date.".into()), None),
        UpdateStatus::Failed => (Some("Could not check GitHub. Try again.".into()), None),
        UpdateStatus::Available(update) => {
            let url = update.url.clone();
            let label = if update.direct_download {
                "Download update"
            } else {
                "View release"
            };
            (
                Some(format!("Version {} is available.", update.version)),
                Some(
                    ui::button("about-download-update")
                        .outline()
                        .label(label)
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                ),
            )
        }
    };
    let weak_tab = tab.downgrade();
    let check_button = ui::button("about-check-updates")
        .outline()
        .label("Check for updates")
        .disabled(matches!(state.updates, UpdateStatus::Checking))
        .on_click(move |_, _, cx| {
            let _ = weak_tab.update(cx, |tab, cx| tab.check_for_updates(cx));
        });
    state.option(
        "Updates",
        div()
            .flex()
            .flex_col()
            .gap(ui::space::XS)
            .pt(ui::space::XS)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(ui::space::XS)
                    .child(
                        ui::button("about-star")
                            .outline()
                            .label("Star Relay on GitHub")
                            .on_click(|_, _, cx| cx.open_url(updates::REPOSITORY)),
                    )
                    .child(check_button)
                    .children(download),
            )
            .when_some(status, |actions, status| {
                actions.child(
                    div()
                        .caption_text()
                        .text_color(cx.theme().muted_foreground)
                        .child(status),
                )
            }),
        cx,
    )
}

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct SshPreferences {
    pub(crate) auto_reconnect: bool,
    pub(crate) attempts: usize,
    pub(crate) keepalive: crate::terminal_core::ssh::Keepalive,
}

impl Global for SshPreferences {}

impl Default for SshPreferences {
    fn default() -> Self {
        Self {
            auto_reconnect: true,
            attempts: 5,
            keepalive: Default::default(),
        }
    }
}

impl SshPreferences {
    const FILE: &'static str = "ssh-session.json";

    pub(crate) fn current(cx: &App) -> Self {
        cx.try_global::<Self>().copied().unwrap_or_default()
    }

    pub(crate) fn load() -> gpui_kit::Result<Self> {
        Self::read(&preference_path(Self::FILE)?)
    }

    fn read(path: &std::path::Path) -> gpui_kit::Result<Self> {
        let mut value: Self = read_json(path)?;
        value.attempts = value.attempts.clamp(1, 10);
        value.keepalive.interval_seconds = value.keepalive.interval_seconds.min(3600);
        value.keepalive.max_missed = value.keepalive.max_missed.clamp(1, 10);
        Ok(value)
    }

    fn change(cx: &mut App, edit: impl FnOnce(&mut Self)) -> gpui_kit::Result<()> {
        let mut value = *cx.global::<Self>();
        edit(&mut value);
        save_preference(Self::FILE, &value)?;
        cx.set_global(value);
        Ok(())
    }

    pub(crate) fn retry_seconds(self, index: usize) -> Option<u64> {
        if !self.auto_reconnect || index >= self.attempts {
            return None;
        }
        Some((2u64 << index.min(4)).min(30))
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/ssh_preferences.rs"]
mod ssh_preferences_tests;

fn ssh_controls(cx: &App) -> Div {
    let prefs = SshPreferences::current(cx);
    let interval_label = |seconds| {
        if seconds == 0 {
            "Off".to_owned()
        } else {
            format!("{seconds} s")
        }
    };
    let count = |label: &'static str, value: usize, edit: fn(&mut SshPreferences, usize)| {
        choices(
            label,
            value,
            format!("{label}: {value}"),
            (1usize..=10).map(|n| (n, n.to_string().into())).collect(),
            move |n, window, cx| {
                let result = SshPreferences::change(cx, |prefs| edit(prefs, n));
                report(result, window, cx);
            },
        )
    };
    let group = || ui::card_toolbar(cx).flex_grow(1.).justify_between();
    let reconnect = group()
        .child(
            ui::toolbar(cx)
                .child(
                    div()
                        .caption_text()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("SSH auto-reconnect"),
                )
                .child(toggle(
                    "SSH auto-reconnect",
                    prefs.auto_reconnect,
                    |enabled, cx| {
                        SshPreferences::change(cx, |prefs| prefs.auto_reconnect = enabled)
                    },
                )),
        )
        .when(prefs.auto_reconnect, |row| {
            row.child(count("Attempts", prefs.attempts, |prefs, n| {
                prefs.attempts = n
            }))
        });
    let keepalive = group()
        .child(
            div()
                .caption_text()
                .font_weight(FontWeight::SEMIBOLD)
                .child("SSH keep-alive"),
        )
        .child(
            ui::toolbar(cx)
                .child(choices(
                    "SSH keep-alive interval",
                    prefs.keepalive.interval_seconds,
                    format!(
                        "Interval: {}",
                        interval_label(prefs.keepalive.interval_seconds)
                    ),
                    [
                        0, 5, 10, 15, 20, 30, 45, 60, 90, 120, 180, 300, 600, 900, 1800, 3600,
                    ]
                    .into_iter()
                    .map(|seconds| (seconds, interval_label(seconds).into()))
                    .collect(),
                    |seconds, window, cx| {
                        let result = SshPreferences::change(cx, |prefs| {
                            prefs.keepalive.interval_seconds = seconds
                        });
                        report(result, window, cx);
                    },
                ))
                .when(prefs.keepalive.interval_seconds > 0, |row| {
                    row.child(count(
                        "Missed probes",
                        prefs.keepalive.max_missed,
                        |prefs, n| prefs.keepalive.max_missed = n,
                    ))
                }),
        );
    ui::toolbar(cx).w_full().child(reconnect).child(keepalive)
}

fn preference_toggle(
    label: &'static str,
    checked: Result<bool, impl std::fmt::Display>,
    change: impl Fn(bool, &mut App) -> gpui_kit::Result<()> + 'static,
) -> impl IntoElement {
    match checked {
        Ok(value) => toggle(label, value, change).into_any_element(),
        Err(error) => div()
            .child(format!("Unavailable ({error})"))
            .into_any_element(),
    }
}

fn toggle(
    label: &'static str,
    checked: bool,
    change: impl Fn(bool, &mut App) -> gpui_kit::Result<()> + 'static,
) -> impl IntoElement {
    ui::switch(label)
        .checked(checked)
        .accessibility_label(label)
        .on_change(move |enabled, window, cx| {
            let result = change(*enabled, cx);
            report(result, window, cx);
        })
}

fn choices<T: Clone + PartialEq + 'static>(
    label: &'static str,
    selected: T,
    title: impl Into<SharedString>,
    options: Vec<(T, SharedString)>,
    apply: impl Fn(T, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let apply = Rc::new(apply);
    ui::button(label)
        .outline()
        .label(title)
        .accessibility_label(label)
        .icon(Icon::new(IconName::ChevronDown))
        .dropdown_menu(move |mut menu, _, _| {
            for (value, name) in &options {
                let current = *value == selected;
                let value = value.clone();
                let apply = apply.clone();
                menu = menu.item(PopupMenuItem::new(name.clone()).checked(current).on_click(
                    move |_, window, cx| {
                        if !current {
                            apply(value.clone(), window, cx);
                        }
                    },
                ));
            }
            menu.scrollable(true)
        })
}

impl Workspace {
    fn select_settings_entry(
        &mut self,
        tab: &Entity<SettingsTab>,
        category: Category,
        jump: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let search = tab.read(cx).search.clone();
        search.update(cx, |input, cx| input.set_value("", window, cx));
        match category {
            Category::Launch(tool) => tool.open(self, window, cx),
            _ => tab.update(cx, |state, cx| {
                if let Category::Tool(tool) = category {
                    state
                        .toolbox
                        .update(cx, |toolbox, cx| toolbox.select(tool, cx));
                }
                if category == Category::General {
                    state.profile.recording = session_log::enabled().map_err(|e| e.to_string());
                }
                state.navigate(category, jump);
            }),
        }
        cx.notify();
    }

    pub(crate) fn settings_connections_visible(&self, cx: &App) -> bool {
        matches!(self.tabs.get(self.active), Some(WorkspaceTab::Settings(tab))
            if tab.read(cx).category == Category::Ssh && tab.read(cx).search.read(cx).value().trim().is_empty())
    }

    pub(crate) fn open_command_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active).and_then(WorkspaceTab::terminal) else {
            self.open_settings_page(Category::CommandLibrary, window, cx);
            return;
        };
        let Some((terminal, _)) = tab.target_view(window, cx) else {
            return;
        };
        let workspace = cx.entity().downgrade();
        terminal.update(cx, |view, cx| {
            view.show_command_library(workspace, window, cx)
        });
    }

    pub(crate) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings_page(Category::General, window, cx);
    }

    fn open_settings_page(
        &mut self,
        category: Category,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((index, tab)) =
            self.tabs
                .iter()
                .enumerate()
                .find_map(|(index, tab)| match tab {
                    WorkspaceTab::Settings(tab) => Some((index, tab.clone())),
                    _ => None,
                })
        {
            if let Some(current) = self.tabs.get(self.active)
                && current.terminal().is_some()
            {
                self.tool_returns
                    .insert(self.tabs[index].id(), current.id());
            }
            self.select_tab(index, window, cx);
            self.select_settings_entry(&tab, category, None, window, cx);
            return;
        }
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        let workspace = cx.entity().downgrade();
        let tab = cx.new(|cx| SettingsTab {
            profile: ProfileStatus::load(),
            search: search.clone(),
            toolbox: cx.new(|cx| Toolbox::new(window, cx)),
            command_library: cx.new(|cx| CommandLibrary::new(workspace, window, cx)),
            category,
            updates: UpdateStatus::default(),
            focus: cx.focus_handle(),
            motion: cx.new(TabMotionSliders::new),
            jump: None,
            pending_jump: Rc::new(Cell::new(false)),
            scroll: ScrollHandle::new(),
        });
        let target = tab.downgrade();
        cx.subscribe_in(&search, window, move |view, search, event, window, cx| {
            if let InputEvent::PressEnter {
                secondary: false,
                shift: false,
            } = event
            {
                let query = search.read(cx).value().trim().to_lowercase();
                if !query.is_empty()
                    && let Some((category, label)) = matching_options(&query).next()
                    && let Some(tab) = target.upgrade()
                {
                    view.select_settings_entry(&tab, category, Some(label), window, cx);
                }
            }
            cx.notify();
        })
        .detach();
        let target = tab.downgrade();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |workspace, cx| {
            let mut previous = None;
            loop {
                executor.timer(std::time::Duration::from_secs(1)).await;
                let Some(tab) = target.upgrade() else {break};
                let Ok(watch) = workspace.read_with(cx, |view,cx| {
                    let state=tab.read(cx);
                    matches!(view.tabs.get(view.active),Some(WorkspaceTab::Settings(active)) if active==&tab)
                        && (state.category==Category::General || !state.profile.damaged.is_empty())
                        && state.search.read(cx).value().trim().is_empty()
                }) else {break};
                if !watch {previous=None;continue;}
                let (stamp,update)=executor.spawn(async move {
                    let stamp=["settings.json","state.json","settings.json.bak","state.json.bak"].map(|name| {
                        storage::directory().ok().and_then(|dir|std::fs::metadata(dir.join(name)).ok()).map(|m|(m.modified().ok(),m.len()))
                    });
                    let update=(previous!=Some(stamp)).then(ProfileStatus::load);
                    (stamp,update)
                }).await;
                previous=Some(stamp);
                if let Some(update)=update {
                    let _=workspace.update(cx,|_,cx| {
                        tab.update(cx,|state,_| {
                            state.profile.recording=update.recording;
                            state.profile.damaged=update.damaged;
                        });
                        cx.notify();
                    });
                }
            }
        }).detach();
        self.open_tool_tab(WorkspaceTab::Settings(tab), window, cx);
    }

    pub(crate) fn render_settings(
        &self,
        tab: &Entity<SettingsTab>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let state = tab.read(cx);
        let focus = state.focus.clone();
        let search = state.search.clone();
        let query = search.read(cx).value().trim().to_lowercase();
        let viewport_width = window.viewport_size().width;
        let narrow = viewport_width < px(720.);
        let min_sidebar = px(preferences::SETTINGS_SIDEBAR_MIN);
        let max_sidebar = (viewport_width - px(440.) - connections::DIVIDER)
            .clamp(min_sidebar, px(preferences::SETTINGS_SIDEBAR_MAX));
        let navigation_width = self.settings_sidebar_width.clamp(min_sidebar, max_sidebar);
        let content_width = if narrow {
            viewport_width
        } else {
            viewport_width - navigation_width - connections::DIVIDER
        };
        let nav = self.settings_navigation(tab, narrow, navigation_width, cx);
        let root = div().bg(cx.theme().background);
        let root =
            panel_layout::track_panel(root, "Settings background", cx.theme().background, cx);
        settings_sidebar_smoke::track(root, cx)
            .id("settings-tab")
            .track_focus(&focus)
            .tab_group()
            .flex()
            .size_full()
            .min_h_0()
            .min_w_0()
            .when(narrow, |root| root.flex_col())
            .child(nav)
            .when(!narrow, |root| {
                root.child(connections::settings_sidebar_divider(
                    navigation_width,
                    min_sidebar,
                    max_sidebar,
                    cx,
                ))
            })
            .child(div().flex().flex_col().flex_1().min_w_0().min_h_0().child(
                if !query.is_empty() {
                    self.settings_search_results(tab, &query, cx)
                } else {
                    self.settings_page(tab, content_width, cx)
                },
            ))
    }

    fn settings_navigation(
        &self,
        tab: &Entity<SettingsTab>,
        narrow: bool,
        navigation_width: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = tab.read(cx);
        let category = state.category;
        let search = state.search.clone();
        let search_box = || ui::search(&search, "Search settings");
        let border = cx.theme().border;
        if narrow {
            let workspace = cx.entity().downgrade();
            let tab = tab.clone();
            div()
                .id("settings-sidebar")
                .px(ui::density(cx).page())
                .py(ui::density(cx).control_gap())
                .border_b_1()
                .border_color(border)
                .child(search_box())
                .child(div().body_text(cx).child("Category"))
                .child(choices(
                    "Category",
                    category.sidebar_entry(),
                    category.section_label(),
                    Category::ALL
                        .into_iter()
                        .map(|item| (item, item.section_label().into()))
                        .collect(),
                    move |item, window, cx| {
                        let _ = workspace.update(cx, |view, cx| {
                            view.select_settings_entry(&tab, item, None, window, cx);
                        });
                    },
                ))
        } else {
            let card = ui::sidebar_card(cx);
            let card = panel_layout::track_sidebar(card, "Settings sidebar", cx);
            let category_button = |index: usize, item: Category, cx: &Context<Self>| {
                let tab = tab.clone();
                ui::button(("settings-category", index))
                    .ghost()
                    .w_full()
                    .accessibility_label(item.section_label())
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(ui::space::SM)
                            .text_left()
                            .child(
                                div()
                                    .w(px(2.))
                                    .h(ui::space::LG)
                                    .rounded_full()
                                    .when(item == category.sidebar_entry(), |bar| {
                                        bar.bg(cx.theme().ring)
                                    }),
                            )
                            .child(item.section_label()),
                    )
                    .when(item == category.sidebar_entry(), |button| {
                        button.bg(cx.theme().ring.opacity(0.18))
                    })
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.select_settings_entry(&tab, item, None, window, cx);
                    }))
            };
            let list = card
                .id("settings-sidebar")
                .min_h_0()
                .overflow_y_scroll()
                .flex_1()
                .flex()
                .flex_col()
                .p(ui::space::SM)
                .child(div().pb(ui::density(cx).page()).child(search_box()))
                .children(
                    Category::ALL
                        .into_iter()
                        .enumerate()
                        .map(|(index, item)| category_button(index, item, cx)),
                );
            div()
                .id("settings-sidebar-container")
                .w(navigation_width)
                .min_h_0()
                .flex_none()
                .flex()
                .flex_col()
                .p(ui::space::SM)
                .child(list)
        }
        .into_any_element()
    }
    fn settings_search_results(
        &self,
        tab: &Entity<SettingsTab>,
        query: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let results: Vec<_> = matching_options(query).collect();
        div()
            .id("settings-search-results")
            .flex()
            .flex_col()
            .gap(ui::space::XS)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(ui::density(cx).page())
            .when(results.is_empty(), |list| {
                list.child(ui::empty_state(cx).child("No matching settings"))
            })
            .children(results.into_iter().map(|(category, label)| {
                let tab = tab.clone();
                ui::button(label)
                    .ghost()
                    .w_full()
                    .label(if category.section_label() == label {
                        label.to_owned()
                    } else {
                        format!("{} / {label}", category.section_label())
                    })
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.select_settings_entry(&tab, category, Some(label), window, cx);
                    }))
            }))
            .into_any_element()
    }
    fn settings_page(
        &self,
        tab: &Entity<SettingsTab>,
        content_width: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = tab.read(cx);
        let show_notice = !state.profile.notes.is_empty() || !state.profile.damaged.is_empty();
        let category = state.category;
        let jump = state.jump;
        let scroll = state.scroll.clone();
        let panel = match category {
            Category::General => self.general_settings(tab, content_width, cx),
            Category::Ssh => {
                let highlighted = jump == Some("Saved connections");
                let available = content_width - ui::density(cx).page() * 2.;
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .when(highlighted, |panel| {
                        panel
                            .rounded(ui::tokens::CONTROL_RADIUS)
                            .border_1()
                            .border_color(cx.theme().ring)
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .gap(ui::space::SM)
                            .child(
                                tab.read(cx)
                                    .option("SSH auto-reconnect", ssh_controls(cx), cx),
                            )
                            .child(self.connection_panel(
                                if highlighted {
                                    available - px(2.)
                                } else {
                                    available
                                },
                                cx,
                            )),
                    )
            }
            Category::Kubernetes => ui::preference_stack().children(
                [
                    (
                        Category::Launch(WorkspaceTool::Kubernetes),
                        "Browse clusters and inspect workloads.",
                    ),
                    (
                        Category::Launch(WorkspaceTool::KubernetesForwards),
                        "Forward a local port to a pod, service, or deployment.",
                    ),
                ]
                .into_iter()
                .map(|(entry, description)| {
                    let tab = tab.clone();
                    ui::setting_row(
                        cx,
                        entry.label(),
                        description,
                        ui::button(entry.label())
                            .outline()
                            .label("Open")
                            .accessibility_label(entry.label())
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.select_settings_entry(&tab, entry, None, window, cx);
                            })),
                    )
                }),
            ),
            Category::Launch(_) => {
                unreachable!("Tools open in workspace tabs")
            }
            Category::CommandLibrary => div()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .child(tab.read(cx).command_library.clone()),
            Category::Tool(tool) => ui::stack(cx)
                .child(div().flex().flex_wrap().gap(ui::space::SM).children(
                    Category::UTILITIES.into_iter().map(|choice| {
                        let tab = tab.clone();
                        ui::button(choice.label())
                            .outline()
                            .selected(tool == choice)
                            .label(choice.label())
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.select_settings_entry(
                                    &tab,
                                    Category::Tool(choice),
                                    None,
                                    window,
                                    cx,
                                );
                            }))
                    }),
                ))
                .child(tab.read(cx).toolbox.clone()),
            Category::About => about_panel(tab, cx),
        };
        let panel = match category {
            Category::General | Category::Kubernetes => {
                panel_layout::track(panel, Part::SettingsStack(category.section_label()), cx)
            }
            Category::Ssh if jump.is_none() => {
                panel_layout::track(panel, Part::SettingsOption("Saved connections"), cx)
            }
            _ => panel,
        };
        let connections = category == Category::Ssh;
        let fill_height = connections || category == Category::CommandLibrary;
        div()
            .id("settings-content")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .when(!connections, |content| {
                content.overflow_y_scroll().track_scroll(&scroll)
            })
            .child(
                div()
                    .w_full()
                    .p(ui::density(cx).page())
                    .flex()
                    .flex_col()
                    .gap(ui::space::SM)
                    .when(fill_height, |content| content.flex_1().min_h_0())
                    .when(!fill_height, |content| content.flex_none())
                    .when(show_notice, |page| page.child(profile_notice(tab, cx)))
                    .child(self.settings_header(tab, category, cx))
                    .child(panel)
                    .map(|page| {
                        panel_layout::track(page, Part::SettingsPage(category.label()), cx)
                    }),
            )
            .into_any_element()
    }

    fn settings_header(
        &self,
        tab: &Entity<SettingsTab>,
        category: Category,
        cx: &Context<Self>,
    ) -> Div {
        let title = if category == Category::About {
            "About and updates"
        } else {
            category.section_label()
        };
        let heading = div().page_heading(cx).child(title);
        if category != Category::Ssh {
            return heading;
        }
        let actions = [
            Category::Launch(WorkspaceTool::Broadcast),
            Category::Launch(WorkspaceTool::Tunnels),
        ]
        .into_iter()
        .map(|entry| {
            let tab = tab.clone();
            ui::button(entry.label())
                .outline()
                .label(entry.label())
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.select_settings_entry(&tab, entry, None, window, cx);
                }))
        });
        ui::page_header(cx)
            .child(heading)
            .child(ui::toolbar(cx).children(actions))
    }

    fn general_settings(
        &self,
        tab: &Entity<SettingsTab>,
        content_width: Pixels,
        cx: &mut Context<Self>,
    ) -> Div {
        use terminal_font::{TerminalFont, TerminalLayout, TerminalTypography};
        let typography = TerminalTypography::current(cx);
        let layout = typography.layout;
        let startup = self.startup_profile_id.clone();
        let title = self.default_launch_profile().name;
        let mut profiles = vec![(None, "Use configured default".into())];
        profiles.extend(
            self.launcher_profiles()
                .into_iter()
                .map(|(_, profile)| (Some(profile.id.clone()), profile.name.clone().into())),
        );
        let workspace = cx.entity().downgrade();
        let motion = tab.read(cx).motion.clone();
        use crate::settings::scrollback::ScrollbackSettings;
        let scrollback = cx.global::<ScrollbackSettings>();
        let scrollback_available = scrollback.available();
        let restore_scrollback = scrollback.enabled();
        let recording = tab.read(cx).profile.recording.clone();
        let panel = ui::preference_stack()
            .child(div().section_heading(cx).child("Appearance"))
            .child(theme_picker(tab, content_width, cx))
            .child(preference(
                tab,
                "Compact mode",
                "Tighter rows with the same text size.",
                toggle(
                    "Compact mode",
                    ui::density(cx) == ui::Density::Compact,
                    |enabled, cx| {
                        save_preference(preferences::COMPACT_MODE_PREFERENCE, &enabled)?;
                        cx.set_global(ui::Density::from_compact(enabled));
                        Ok(())
                    },
                ),
                cx,
            ))
            .child(preference(
                tab,
                "Reduce motion",
                "Make transitions instant and limit animations.",
                toggle("Reduce motion", cx.reduce_motion(), |enabled, cx| {
                    save_preference(preferences::MOTION_PREFERENCE, &enabled)?;
                    cx.set_reduce_motion(enabled);
                    Ok(())
                }),
                cx,
            ))
            .child(tab.read(cx).option("Active tab animation", motion, cx))
            .child(
                div()
                    .pt(ui::space::SM)
                    .section_heading(cx)
                    .child("Terminal"),
            )
            .child(preference(
                tab,
                "Command timestamps",
                "Show local time beside commands in local and SSH sessions.",
                toggle(
                    "Command timestamps",
                    !layout.hide_command_times,
                    |enabled, cx| {
                        TerminalLayout {
                            hide_command_times: !enabled,
                            ..TerminalTypography::current(cx).layout
                        }
                        .apply(cx);
                        Ok(())
                    },
                ),
                cx,
            ))
            .child(preference(
                tab,
                "Font",
                "",
                choices(
                    "Font",
                    typography.choice,
                    typography.choice.family(),
                    TerminalFont::ALL
                        .into_iter()
                        .map(|item| (item, item.family().into()))
                        .collect(),
                    |choice, window, cx| {
                        let result = TerminalTypography::measure(
                            choice,
                            TerminalTypography::current(cx).font_size,
                            cx,
                        )
                        .and_then(|typography| {
                            save_preference("terminal-font.json", &choice)?;
                            cx.set_global(typography);
                            Ok(())
                        });
                        report(result, window, cx);
                    },
                ),
                cx,
            ))
            .child(preference(
                tab,
                "Font size",
                "",
                choices(
                    "Font size",
                    typography.font_size,
                    format!("{} px", typography.font_size),
                    (terminal_font::MIN_FONT_SIZE..=terminal_font::MAX_FONT_SIZE)
                        .map(|size| (size, format!("{size} px").into()))
                        .collect(),
                    |size, _, cx| terminal_font::set_font_size(size, cx),
                ),
                cx,
            ))
            .child(preference(
                tab,
                "Line spacing",
                "",
                choices(
                    "Line spacing",
                    layout.line_spacing,
                    format!("{} px", layout.line_spacing),
                    [0, 4, 8]
                        .map(|size| (size, format!("{size} px").into()))
                        .to_vec(),
                    |line_spacing, _, cx| {
                        TerminalLayout {
                            line_spacing,
                            ..TerminalTypography::current(cx).layout
                        }
                        .apply(cx)
                    },
                ),
                cx,
            ))
            .child(preference(
                tab,
                "Padding",
                "Space inside each pane.",
                choices(
                    "Padding",
                    layout.padding,
                    format!("{} px", layout.padding),
                    [0, 4, 8]
                        .map(|size| (size, format!("{size} px").into()))
                        .to_vec(),
                    |padding, _, cx| {
                        TerminalLayout {
                            padding,
                            ..TerminalTypography::current(cx).layout
                        }
                        .apply(cx)
                    },
                ),
                cx,
            ))
            .child(preference(
                tab,
                "Default profile",
                "",
                choices(
                    "Default profile",
                    startup,
                    title,
                    profiles,
                    move |id, window, cx| {
                        let _ = workspace
                            .update(cx, |view, cx| view.set_startup_profile(id, window, cx));
                    },
                ),
                cx,
            ))
            .child(
                div()
                    .pt(ui::space::SM)
                    .section_heading(cx)
                    .child("Tab switching"),
            )
            .child(preference(
                tab,
                "Quick tab switcher",
                "Search open tabs with the title bar button or Ctrl+Shift+K.",
                toggle(
                    "Quick tab switcher",
                    feature_enabled(QUICK_SWITCHER, cx),
                    |enabled, cx| set_feature(QUICK_SWITCHER, enabled, cx),
                ),
                cx,
            ))
            .children(
                SwitcherAction::ALL
                    .into_iter()
                    .filter(|action| {
                        feature_enabled(QUICK_SWITCHER, cx)
                            || tab.read(cx).jump == Some(action.title())
                    })
                    .map(|action| {
                        let key = action.key();
                        let label = action.title();
                        preference(
                            tab,
                            label,
                            if feature_enabled(QUICK_SWITCHER, cx) {
                                "Include in the quick tab switcher."
                            } else {
                                "Enable the quick tab switcher above to use this action."
                            },
                            toggle(label, feature_enabled(key, cx), move |enabled, cx| {
                                set_feature(key, enabled, cx)
                            }),
                            cx,
                        )
                    }),
            )
            .child(
                div()
                    .pt(ui::space::SM)
                    .section_heading(cx)
                    .child("Scrollback"),
            )
            .child(preference(
                tab,
                "Restore scrollback",
                "Save recent terminal output to disk and show it when Relay reopens.",
                ui::switch("restore-scrollback")
                    .checked(restore_scrollback)
                    .disabled(!scrollback_available)
                    .accessibility_label("Restore scrollback")
                    .on_change(|enabled, window, cx| {
                        let result = ScrollbackSettings::set_enabled(*enabled, cx);
                        report(result, window, cx);
                    }),
                cx,
            ))
            .child(preference(
                tab,
                "Clear saved scrollback",
                "Remove saved output. Scrollback saving can resume after you reopen Relay.",
                ui::button("clear-saved-scrollback")
                    .outline()
                    .label("Clear")
                    .accessibility_label("Clear saved scrollback")
                    .disabled(!scrollback_available)
                    .on_click(|_, window, cx| {
                        let result = ScrollbackSettings::clear(cx);
                        if result.is_ok() {
                            ui::toast(
                                window,
                                cx,
                                gpui_component::notification::NotificationType::Success,
                                "Saved scrollback cleared",
                            );
                        }
                        report(result, window, cx);
                    }),
                cx,
            ))
            .child(
                div()
                    .pt(ui::space::SM)
                    .section_heading(cx)
                    .child("Session logs"),
            )
            .child(preference(
                tab,
                "Record new sessions",
                "Recording starts with each new session.",
                preference_toggle("Record new sessions", recording, {
                    let tab = tab.clone();
                    move |enabled, cx| {
                        session_log::set_enabled(enabled)?;
                        tab.update(cx, |state, _| state.profile.recording = Ok(enabled));
                        Ok(())
                    }
                }),
                cx,
            ))
            .child(preference(
                tab,
                "Open session logs",
                "Browse logs in File Explorer.",
                ui::button("settings-session-logs")
                    .outline()
                    .label("Open folder")
                    .on_click(|_, window, cx| {
                        let result = session_log::directory().and_then(|path| {
                            std::fs::create_dir_all(&path)?;
                            std::process::Command::new("explorer.exe")
                                .arg(path)
                                .spawn()?;
                            Ok(())
                        });
                        report(result.map_err(Into::into), window, cx);
                    }),
                cx,
            ));
        #[cfg(windows)]
        let panel = panel
            .child(
                div()
                    .pt(ui::space::SM)
                    .section_heading(cx)
                    .child("Windows integration"),
            )
            .child(preference(
                tab,
                "Open with Relay in File Explorer",
                "Show Open with Relay when you right-click a folder.",
                preference_toggle(
                    "Open with Relay in File Explorer",
                    super::explorer::enabled(),
                    |enabled, _| Ok(super::explorer::set_enabled(enabled)?),
                ),
                cx,
            ));
        panel
    }
}
