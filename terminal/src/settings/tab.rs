//! Settings navigation and preference controls in a workspace tab.

use super::{
    command_library::CommandLibrary,
    tab_motion::TabMotionSliders,
    toolbox::{Tool, Toolbox},
};
use crate::broadcast::plain_rows::{self, Part};
use crate::ui::RelayStyle as _;
use crate::*;

#[path = "../../../tests/smoke/settings.rs"]
pub(crate) mod smoke;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Category {
    #[default]
    Appearance,
    Terminal,
    Connections,
    CommandLibrary,
    Broadcast,
    SshTunnels,
    KubernetesDashboard,
    KubernetesForwards,
    Tool(Tool),
    SessionLogs,
    Windows,
}

impl Category {
    const ALL: [Self; 14] = [
        Self::Appearance,
        Self::Terminal,
        Self::Connections,
        Self::CommandLibrary,
        Self::Broadcast,
        Self::SshTunnels,
        Self::KubernetesDashboard,
        Self::KubernetesForwards,
        Self::Tool(Tool::Network),
        Self::Tool(Tool::Subnet),
        Self::Tool(Tool::Api),
        Self::Tool(Tool::Cron),
        Self::SessionLogs,
        Self::Windows,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Terminal => "Terminal",
            Self::Connections => "Connections",
            Self::CommandLibrary => "Command library",
            Self::Broadcast => "SSH broadcast",
            Self::SshTunnels => forwards::title(false),
            Self::KubernetesDashboard => "Kubernetes dashboard",
            Self::KubernetesForwards => forwards::title(true),
            Self::Tool(tool) => tool.label(),
            Self::SessionLogs => "Session logs",
            Self::Windows => "Windows integration",
        }
    }
}

pub(crate) struct SettingsTab {
    category: Category,
    pub(crate) focus: FocusHandle,
    pub(crate) motion: Entity<TabMotionSliders>,
    search: Entity<InputState>,
    toolbox: Entity<Toolbox>,
    command_library: Entity<CommandLibrary>,
    jump: Option<&'static str>,
    pending_jump: Rc<Cell<bool>>,
    scroll: ScrollHandle,
}

const OPTIONS: &[(Category, &str, &str)] = &[
    (Category::Appearance, "Theme", "color palette dark light"),
    (
        Category::Appearance,
        "Compact mode",
        "density spacing padding rows compact layout",
    ),
    (
        Category::Appearance,
        "Reduce motion",
        "accessibility disable animations",
    ),
    (
        Category::Appearance,
        "Active tab animation",
        "effect fast line wave fire lightning off size speed",
    ),
    (Category::Terminal, "Font", "typeface font family"),
    (Category::Terminal, "Font size", "text zoom"),
    (Category::Terminal, "Line spacing", "line height"),
    (Category::Terminal, "Padding", "terminal spacing margins"),
    (Category::Terminal, "Default profile", "startup shell"),
    (
        Category::Connections,
        "Saved connections",
        "ssh ec2 login add edit jump host folder import",
    ),
    (
        Category::CommandLibrary,
        "Command library",
        "saved snippets presets templates docker git shell",
    ),
    (Category::Broadcast, "SSH broadcast", "send command"),
    (
        Category::Tool(Tool::Network),
        Tool::Network.label(),
        "host diagnostics latency route",
    ),
    (
        Category::Tool(Tool::Subnet),
        Tool::Subnet.label(),
        "ipv4 cidr netmask network",
    ),
    (
        Category::Tool(Tool::Api),
        Tool::Api.label(),
        "http https curl request",
    ),
    (
        Category::Tool(Tool::Cron),
        Tool::Cron.label(),
        "crontab schedule next runs",
    ),
    (
        Category::SshTunnels,
        "SSH tunnels",
        "port forwards remote host local port",
    ),
    (
        Category::KubernetesDashboard,
        "Kubernetes dashboard",
        "open dashboard clusters kubectl",
    ),
    (
        Category::KubernetesForwards,
        "Kubernetes port forwarding",
        "port forwards service local port",
    ),
    (
        Category::SessionLogs,
        "Record new sessions",
        "transcript logging",
    ),
    (
        Category::SessionLogs,
        "Open session logs",
        "files transcripts folder",
    ),
    (
        Category::Windows,
        "Open with Relay in File Explorer",
        "context menu right click folders",
    ),
];

fn matching_options(query: &str) -> impl Iterator<Item = (Category, &'static str)> + '_ {
    OPTIONS
        .iter()
        .filter_map(move |&(category, label, keywords)| {
            let text = format!("{} {label} {keywords}", category.label()).to_lowercase();
            query
                .split_whitespace()
                .all(|word| text.contains(word))
                .then_some((category, label))
        })
}

impl SettingsTab {
    fn navigate(&mut self, category: Category, jump: Option<&'static str>) {
        self.category = category;
        self.jump = jump;
        self.pending_jump.set(jump.is_some());
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    fn option(&self, label: &'static str, element: impl IntoElement, cx: &App) -> Div {
        let row = div().child(element);
        if self.jump != Some(label) {
            return plain_rows::track(row, Part::SettingsOption(label), cx);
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
                    let delta = target.bottom() - scroll.bounds().bottom();
                    if delta > px(0.) {
                        let scroll = scroll.clone();
                        window.defer(cx, move |window, _| {
                            scroll.set_offset(scroll.offset() - point(px(0.), delta + px(12.)));
                            window.refresh();
                        });
                    }
                }
            })
    }
}

fn save_preference(file: &str, value: &impl serde::Serialize) -> gpui_kit::Result<()> {
    let directory = storage::directory()?;
    std::fs::create_dir_all(&directory)?;
    write_json(&directory.join(file), value)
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

fn toggle(
    cx: &App,
    label: &'static str,
    checked: bool,
    change: impl Fn(bool, &mut App) -> gpui_kit::Result<()> + 'static,
) -> Div {
    ui::setting_row(cx)
        .child(div().body_text(cx).child(label))
        .child(
            ui::switch(label)
                .checked(checked)
                .accessibility_label(label)
                .on_change(move |enabled, window, cx| {
                    let result = change(*enabled, cx);
                    report(result, window, cx);
                }),
        )
}

fn choices<T: Clone + PartialEq + 'static>(
    cx: &App,
    label: &'static str,
    selected: T,
    title: impl Into<SharedString>,
    options: Vec<(T, SharedString)>,
    apply: impl Fn(T, &mut Window, &mut App) + 'static,
) -> Div {
    let apply = Rc::new(apply);
    ui::setting_row(cx)
        .child(div().body_text(cx).child(label))
        .child(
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
                        menu =
                            menu.item(PopupMenuItem::new(name.clone()).checked(current).on_click(
                                move |_, window, cx| {
                                    apply(value.clone(), window, cx);
                                    cx.refresh_windows();
                                },
                            ));
                    }
                    menu.scrollable(true)
                }),
        )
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
            Category::Broadcast => self.toggle_broadcast(window, cx),
            Category::SshTunnels => self.toggle_forwards(false, window, cx),
            Category::KubernetesDashboard => self.open_kubernetes(window, cx),
            Category::KubernetesForwards => self.toggle_forwards(true, window, cx),
            _ => tab.update(cx, |state, cx| {
                if let Category::Tool(tool) = category {
                    state
                        .toolbox
                        .update(cx, |toolbox, cx| toolbox.select(tool, cx));
                }
                state.navigate(category, jump);
            }),
        }
        cx.notify();
    }

    pub(crate) fn settings_connections_visible(&self, cx: &App) -> bool {
        matches!(self.tabs.get(self.active), Some(WorkspaceTab::Settings(tab))
            if tab.read(cx).category == Category::Connections && tab.read(cx).search.read(cx).value().trim().is_empty())
    }

    pub(crate) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| matches!(tab, WorkspaceTab::Settings(_)))
        {
            self.select_tab(index, window, cx);
            return;
        }
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        let workspace = cx.entity().downgrade();
        let tab = cx.new(|cx| SettingsTab {
            search: search.clone(),
            toolbox: cx.new(|cx| Toolbox::new(window, cx)),
            command_library: cx.new(|cx| CommandLibrary::new(workspace, window, cx)),
            category: Category::default(),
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
        self.open_tool_tab(WorkspaceTab::Settings(tab), window, cx);
    }

    pub(crate) fn render_settings(
        &self,
        tab: &Entity<SettingsTab>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let state = tab.read(cx);
        let category = state.category;
        let focus = state.focus.clone();
        let motion = state.motion.clone();
        let search = state.search.clone();
        let query = search.read(cx).value().trim().to_lowercase();
        let scroll = state.scroll.clone();
        let option = |label: &'static str, element: AnyElement, cx: &App| {
            tab.read(cx).option(label, element, cx)
        };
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
        let search_box = || ui::search(&search, "Search settings");
        let border = cx.theme().border;
        let nav = if narrow {
            let workspace = cx.entity().downgrade();
            let tab = tab.clone();
            div()
                .id("settings-sidebar")
                .px(ui::density(cx).page())
                .py(ui::density(cx).control_gap())
                .border_b_1()
                .border_color(border)
                .child(search_box())
                .child(choices(
                    cx,
                    "Category",
                    category,
                    category.label(),
                    Category::ALL
                        .into_iter()
                        .map(|item| (item, item.label().into()))
                        .collect(),
                    move |item, window, cx| {
                        let _ = workspace.update(cx, |view, cx| {
                            view.select_settings_entry(&tab, item, None, window, cx);
                        });
                    },
                ))
        } else {
            div()
                .id("settings-sidebar")
                .w(navigation_width)
                .min_h_0()
                .overflow_y_scroll()
                .flex_none()
                .bg(cx.theme().secondary.opacity(0.30))
                .flex()
                .flex_col()
                .gap(ui::space::XS)
                .p(ui::density(cx).panel())
                .child(div().pb(ui::density(cx).panel()).child(search_box()))
                .children(Category::ALL.into_iter().enumerate().map(|(index, item)| {
                    let tab = tab.clone();
                    ui::button(("settings-category", index))
                        .ghost()
                        .w_full()
                        .accessibility_label(item.label())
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
                                        .when(item == category, |bar| bar.bg(cx.theme().ring)),
                                )
                                .child(item.label()),
                        )
                        .when(item == category, |button| button.bg(cx.theme().secondary))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.select_settings_entry(&tab, item, None, window, cx);
                        }))
                }))
        };
        let panel = match category {
            Category::Appearance => {
                use appearance::TerminalTheme;
                let theme = *cx.global::<TerminalTheme>();
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::density(cx).section_gap())
                    .child(option(
                        "Theme",
                        (choices(
                            cx,
                            "Theme",
                            theme,
                            theme.label(),
                            TerminalTheme::ALL
                                .into_iter()
                                .map(|item| (item, item.label().into()))
                                .collect(),
                            |theme, window, cx| {
                                let result = save_preference("terminal-theme.json", &theme)
                                    .map(|()| appearance::apply_theme(theme, cx));
                                report(result, window, cx);
                            },
                        ))
                        .into_any_element(),
                        cx,
                    ))
                    .child(option(
                        "Compact mode",
                        toggle(
                            cx,
                            "Compact mode",
                            ui::density(cx) == ui::Density::Compact,
                            |enabled, cx| {
                                save_preference(preferences::COMPACT_MODE_PREFERENCE, &enabled)?;
                                cx.set_global(ui::Density::from_compact(enabled));
                                Ok(())
                            },
                        )
                        .into_any_element(),
                        cx,
                    ))
                    .child(option(
                        "Reduce motion",
                        (toggle(cx, "Reduce motion", cx.reduce_motion(), |enabled, cx| {
                            save_preference(preferences::MOTION_PREFERENCE, &enabled)?;
                            cx.set_reduce_motion(enabled);
                            Ok(())
                        }))
                        .into_any_element(),
                        cx,
                    ))
                    .child(option(
                        "Active tab animation",
                        (div()
                            .border_t_1()
                            .border_color(border)
                            .pt(ui::density(cx).section_gap())
                            .flex()
                            .flex_col()
                            .gap(ui::density(cx).panel())
                            .child(div().section_heading(cx).child("Active tab animation"))
                            .child(motion))
                        .into_any_element(),
                        cx,
                    ))
            }
            Category::Terminal => self.terminal_settings(tab, cx),
            Category::Connections => {
                let highlighted = tab.read(cx).jump == Some("Saved connections");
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
                    .child(self.connection_panel(
                        if highlighted {
                            available - px(2.)
                        } else {
                            available
                        },
                        cx,
                    ))
            }
            Category::Broadcast
            | Category::SshTunnels
            | Category::KubernetesDashboard
            | Category::KubernetesForwards => {
                unreachable!("Tools open in workspace tabs")
            }
            Category::CommandLibrary => div().child(tab.read(cx).command_library.clone()),
            Category::Tool(_) => div().child(tab.read(cx).toolbox.clone()),
            Category::SessionLogs => div()
                .flex()
                .flex_col()
                .gap(ui::density(cx).section_gap())
                .child(option(
                    "Record new sessions",
                    (toggle(
                        cx,
                        "Record new sessions",
                        session_log::enabled().unwrap_or(false),
                        |enabled, _| session_log::set_enabled(enabled),
                    ))
                    .into_any_element(),
                    cx,
                ))
                .child(option(
                    "Open session logs",
                    (ui::button("settings-session-logs")
                        .outline()
                        .label("Open session logs")
                        .on_click(|_, window, cx| {
                            let result = session_log::directory().and_then(|path| {
                                std::fs::create_dir_all(&path)?;
                                std::process::Command::new("explorer.exe")
                                    .arg(path)
                                    .spawn()?;
                                Ok(())
                            });
                            report(result.map_err(Into::into), window, cx);
                        }))
                    .into_any_element(),
                    cx,
                )),
            Category::Windows => {
                let panel = div();
                #[cfg(windows)]
                let panel = panel.child(option(
                    "Open with Relay in File Explorer",
                    toggle(
                        cx,
                        "Open with Relay in File Explorer",
                        super::explorer::enabled().unwrap_or(false),
                        |enabled, _| Ok(super::explorer::set_enabled(enabled)?),
                    )
                    .into_any_element(),
                    cx,
                ));
                panel
            }
        };
        let panel = match category {
            Category::Appearance | Category::Terminal | Category::SessionLogs => {
                plain_rows::track(panel, Part::SettingsStack(category.label()), cx)
            }
            Category::Connections if tab.read(cx).jump.is_none() => {
                plain_rows::track(panel, Part::SettingsOption("Saved connections"), cx)
            }
            _ => panel,
        };
        settings_sidebar_smoke::track(div(), cx)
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
                    let results: Vec<_> = matching_options(&query).collect();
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
                                .label(if category.label() == label {
                                    label.to_owned()
                                } else {
                                    format!("{} / {label}", category.label())
                                })
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.select_settings_entry(
                                        &tab,
                                        category,
                                        Some(label),
                                        window,
                                        cx,
                                    );
                                }))
                        }))
                        .into_any_element()
                } else {
                    let connections = category == Category::Connections;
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
                                .gap(ui::density(cx).section_gap())
                                .when(connections, |content| content.flex_1().min_h_0())
                                .when(!connections, |content| {
                                    content.max_w(ui::tokens::SETTINGS_CONTENT).flex_none()
                                })
                                .child(div().page_heading(cx).child(category.label()))
                                .child(panel)
                                .map(|page| {
                                    plain_rows::track(
                                        page,
                                        Part::SettingsPage(category.label()),
                                        cx,
                                    )
                                }),
                        )
                        .into_any_element()
                },
            ))
    }

    fn terminal_settings(&self, tab: &Entity<SettingsTab>, cx: &mut Context<Self>) -> Div {
        let option = |label: &'static str, element: AnyElement, cx: &App| {
            tab.read(cx).option(label, element, cx)
        };
        use terminal_font::{TerminalFont, TerminalLayout, TerminalTypography};
        let typography = TerminalTypography::current(cx);
        let layout = typography.layout;
        let startup = self.startup_profile_id.clone();
        let title = self.default_launch_profile().name;
        let mut profiles = vec![(None, "Use configured default".into())];
        profiles.extend(
            self.launcher_profiles()
                .into_iter()
                .map(|(_, profile)| (Some(profile.id), profile.name.into())),
        );
        let workspace = cx.entity().downgrade();
        div()
            .flex()
            .flex_col()
            .gap(ui::density(cx).section_gap())
            .child(option(
                "Font",
                (choices(
                    cx,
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
                ))
                .into_any_element(),
                cx,
            ))
            .child(option(
                "Font size",
                (choices(
                    cx,
                    "Font size",
                    typography.font_size,
                    format!("{} px", typography.font_size),
                    (terminal_font::MIN_FONT_SIZE..=terminal_font::MAX_FONT_SIZE)
                        .map(|size| (size, format!("{size} px").into()))
                        .collect(),
                    |size, _, cx| terminal_font::set_font_size(size, cx),
                ))
                .into_any_element(),
                cx,
            ))
            .child(option(
                "Line spacing",
                (choices(
                    cx,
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
                ))
                .into_any_element(),
                cx,
            ))
            .child(option(
                "Padding",
                (choices(
                    cx,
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
                ))
                .into_any_element(),
                cx,
            ))
            .child(option(
                "Default profile",
                (choices(
                    cx,
                    "Default profile",
                    startup,
                    title,
                    profiles,
                    move |id, window, cx| {
                        let _ = workspace
                            .update(cx, |view, cx| view.set_startup_profile(id, window, cx));
                    },
                ))
                .into_any_element(),
                cx,
            ))
    }
}
