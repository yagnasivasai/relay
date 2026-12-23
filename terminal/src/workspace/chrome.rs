//! Workspace title bar, tab strip, and tab switching menus.

use crate::*;

#[derive(Clone)]
struct DraggedTab(EntityId, String);

fn settings_switch(
    id: &'static str,
    label: &'static str,
    checked: impl Fn(&App) -> bool + Copy + 'static,
    change: impl Fn(bool, &mut App) -> gpui_kit::Result<()> + Copy + 'static,
) -> PopupMenuItem {
    let apply = move |enabled, window: &mut Window, cx: &mut App| {
        if let Err(error) = change(enabled, cx) {
            crate::ui::toast(
                window,
                cx,
                gpui_component::notification::NotificationType::Error,
                &format!("Could not change {label}: {error}"),
            );
        }
        cx.refresh_windows();
    };
    PopupMenuItem::element(move |_, cx| {
        div()
            .flex()
            .flex_1()
            .items_center()
            .justify_between()
            .gap_3()
            .child(label)
            .child(
                gpui_component::switch::Switch::new(id)
                    .small()
                    .tab_stop(false)
                    .accessibility_label(label)
                    .checked(checked(cx))
                    .on_change(move |enabled, window, cx| {
                        cx.stop_propagation();
                        apply(*enabled, window, cx);
                    }),
            )
    })
    .accessibility_label(label)
    .on_click(move |_, window, cx| apply(!checked(cx), window, cx))
}

#[derive(Default)]
pub(crate) struct TabHover {
    target: Option<EntityId>,
    transition: Option<((Pixels, Pixels), Instant)>,
    pub(crate) painted: Rc<Cell<Option<(Pixels, Pixels)>>>,
}

pub(crate) struct TabReorder {
    offsets: HashMap<EntityId, Pixels>,
    started: Instant,
}

impl TabReorder {
    const DURATION: Duration = Duration::from_millis(180);

    fn remaining(&self) -> f32 {
        (1. - self.started.elapsed().as_secs_f32() / Self::DURATION.as_secs_f32())
            .max(0.)
            .powi(3)
    }
}

fn animation_phase(started: Instant, duration: Duration, window: &Window) -> Option<f32> {
    let progress = started.elapsed().as_secs_f32() / duration.as_secs_f32();
    (progress < 1.).then(|| {
        window.request_animation_frame();
        progress
    })
}

impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1()
            .bg(cx.theme().tab_active)
            .text_color(cx.theme().tab_active_foreground)
            .border_1()
            .border_color(cx.theme().border)
            .child(self.1.clone())
    }
}

impl Workspace {
    pub(super) fn animate_tab_reorder(&mut self, source: usize, destination: usize, cx: &App) {
        if !appearance::TabAnimation::motion_allowed(cx) {
            self.tab_reorder = None;
            return;
        }
        let (Some(from), Some(to)) = (
            self.tab_scroll.bounds_for_item(source),
            self.tab_scroll.bounds_for_item(destination),
        ) else {
            return;
        };
        let (moved, neighbor) = if source < destination {
            (from.right() - to.right(), from.size.width)
        } else {
            (from.left() - to.left(), -from.size.width)
        };
        let mut offsets = HashMap::new();
        if let Some(previous) = self.tab_reorder.take() {
            let remaining = previous.remaining();
            if remaining > 0. {
                offsets.extend(
                    previous
                        .offsets
                        .into_iter()
                        .map(|(id, offset)| (id, offset * remaining)),
                );
            }
        }
        let moved_tab = self.tabs[source].id();
        for tab in &self.tabs[source.min(destination)..=source.max(destination)] {
            let id = tab.id();
            let delta = if id == moved_tab { moved } else { neighbor };
            *offsets.entry(id).or_insert(px(0.)) += delta;
        }
        self.tab_reorder = Some(TabReorder {
            offsets,
            started: Instant::now(),
        });
    }

    pub(crate) fn tab_switcher_items(
        mut menu: PopupMenu,
        tabs: &[(EntityId, String)],
        active: usize,
        workspace: &WeakEntity<Self>,
    ) -> PopupMenu {
        for (index, (id, title)) in tabs.iter().enumerate() {
            let id = *id;
            let workspace = workspace.clone();
            menu = menu.item(
                PopupMenuItem::new(format!("{}  {}", index + 1, title))
                    .checked(index == active)
                    .on_click(move |_, window, cx| {
                        let _ = workspace.update(cx, |workspace, cx| {
                            if let Some(index) =
                                workspace.tabs.iter().position(|tab| tab.id() == id)
                            {
                                if workspace.profiles_open {
                                    workspace.toggle_profiles(window, cx);
                                }
                                workspace.select_tab(index, window, cx);
                            }
                        });
                    }),
            );
        }
        menu.scrollable(true)
    }

    pub(crate) fn title_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        use appearance::TabAnimation;

        let spacing = cx.theme().spacing_tokens();
        use settings::tab_motion::TabMotionSettings;

        let tab_animation =
            TabMotionSettings::preview_effect(cx).unwrap_or_else(|| *cx.global::<TabAnimation>());
        let tab_motion = TabMotionSettings::current(cx);
        let animate_tab = window.is_window_active() && TabAnimation::motion_allowed(cx);
        let animate_effect =
            window.is_window_active() && !cx.reduce_motion() && tab_animation != TabAnimation::Off;
        let reordering = self
            .tab_reorder
            .as_ref()
            .filter(|_| animate_tab)
            .and_then(|reorder| {
                let remaining = reorder.remaining();
                (remaining > 0.).then(|| {
                    window.request_animation_frame();
                    (reorder, remaining)
                })
            });
        let ripple = self
            .new_tab_ripple
            .filter(|_| animate_tab)
            .and_then(|started| animation_phase(started, Duration::from_millis(330), window));
        let mut tabs = div()
            .id("shared-tabs")
            .role(Role::TabList)
            .aria_label("Workspace tabs")
            .flex()
            .h_full()
            .min_w_0()
            .flex_shrink(1.)
            .max_w((window.viewport_size().width - px(330.)).max(px(0.)))
            .overflow_x_scroll()
            .track_scroll(&self.tab_scroll);
        for (index, tab) in self.tabs.iter().enumerate() {
            let id = tab.id();
            let active = index == self.active;
            let terminal = tab
                .terminal()
                .and_then(|tab| {
                    let dock = tab.dock.read(cx);
                    terminal_target(dock, window, cx, tab.last_focus.as_ref())
                        .and_then(|(_, id, _)| dock.panel(id))
                })
                .and_then(|panel| panel.view().downcast::<TerminalView>().ok());
            let terminal = terminal.as_ref().map(|terminal| terminal.read(cx));
            let disconnected = terminal.is_some_and(TerminalView::is_disconnected);
            let reconnect = terminal
                .filter(|terminal| animate_tab && !terminal.is_disconnected())
                .and_then(TerminalView::ssh_reconnected_at)
                .and_then(|started| animation_phase(started, Duration::from_millis(500), window));
            let offset = reordering
                .and_then(|(reorder, remaining)| {
                    reorder.offsets.get(&id).map(|offset| *offset * remaining)
                })
                .unwrap_or(px(0.));
            let accent = if disconnected {
                cx.theme().danger
            } else {
                cx.theme().ring
            };
            tabs = tabs.child(
                // Keep the layout slot still while the tab slides into it.
                div().flex().h_full().flex_none().child(
                    div()
                        .id(("workspace-tab", id))
                        .role(Role::Tab)
                        .aria_label(tab.title().to_owned())
                        .aria_selected(active)
                        .when(disconnected, |tab| tab.aria_description("Disconnected"))
                        .group("workspace-tab")
                        .relative()
                        .left(offset)
                        .flex()
                        .items_center()
                        .occlude()
                        .h_full()
                        .flex_none()
                        .max_w(px(180.))
                        .px(spacing.xs)
                        .gap(spacing.xs)
                        .border_r_1()
                        .border_color(cx.theme().title_bar_border)
                        .text_sm()
                        .cursor_pointer()
                        .tab_index(0)
                        .on_hover(cx.listener(move |workspace, hovered: &bool, _, cx| {
                            let hover = &mut workspace.tab_hover;
                            if *hovered {
                                hover.target = Some(id);
                                hover.transition =
                                    hover.painted.get().map(|from| (from, Instant::now()));
                                cx.notify();
                            } else if hover.target == Some(id) {
                                hover.target = None;
                                cx.notify();
                            }
                        }))
                        .active(|style| style.bg(cx.theme().secondary_active))
                        .focus_visible(|style| style.border_b_2().border_color(cx.theme().ring))
                        .text_color(if disconnected {
                            accent
                        } else if active {
                            cx.theme().tab_active_foreground
                        } else {
                            cx.theme().tab_foreground
                        })
                        .when(active, |tab| {
                            tab.bg(cx.theme().tab_active).child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .right_0()
                                    .bottom_0()
                                    .h(spacing.xxs)
                                    .bg(accent),
                            )
                        })
                        .map(|tab| {
                            if !active {
                                return tab;
                            }
                            let border = div().absolute().inset_0();
                            if animate_effect {
                                tab.child(border.with_animation(
                                    (tab_animation.label(), id),
                                    tab_animation.animation(tab_motion),
                                    move |border, phase| {
                                        border.child(tab_animation.effect(
                                            phase,
                                            accent,
                                            tab_motion.scale(),
                                        ))
                                    },
                                ))
                            } else if tab_animation == TabAnimation::FastLine {
                                tab.child(border.child(tab_animation.effect(
                                    0.25,
                                    accent,
                                    tab_motion.scale(),
                                )))
                            } else {
                                tab
                            }
                        })
                        .when_some(reconnect, |tab, phase| {
                            let glow = (std::f32::consts::PI * phase).sin();
                            tab.child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .border_2()
                                    .border_color(cx.theme().success.opacity(glow)),
                            )
                        })
                        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                        .on_drag(DraggedTab(id, tab.title().to_owned()), |drag, _, _, cx| {
                            cx.new(|_| drag.clone())
                        })
                        .drag_over::<DraggedTab>(|style, _, _, cx| {
                            style.bg(cx.theme().tab_active.blend(cx.theme().ring.opacity(0.25)))
                        })
                        .on_drop(cx.listener(move |workspace, drag: &DraggedTab, _, cx| {
                            workspace.move_tab(drag.0, index, cx);
                        }))
                        .on_click(cx.listener(move |workspace, _, window, cx| {
                            workspace.select_tab(index, window, cx)
                        }))
                        .on_mouse_down(
                            MouseButton::Middle,
                            cx.listener(move |workspace, _, window, cx| {
                                workspace.close_tab(index, window, cx)
                            }),
                        )
                        .when(disconnected, |tab| {
                            tab.child(div().size(spacing.xs).flex_none().rounded_full().bg(accent))
                        })
                        .children(tab.terminal().map(|tab| {
                            appearance::profile_icon(&tab.profile.transport)
                                .size(spacing.md)
                                .flex_none()
                        }))
                        .child(div().min_w_0().truncate().child(tab.title().to_owned()))
                        .child(
                            div()
                                .flex_none()
                                .opacity(if active { 1. } else { 0. })
                                .group_hover("workspace-tab", |style| style.opacity(1.))
                                .child(
                                    Button::new(("close-workspace-tab", index))
                                        .ghost()
                                        .xsmall()
                                        .icon(Icon::default().path("icons/close.svg"))
                                        .tab_stop(active)
                                        .tooltip_with_action(
                                            "Close tab",
                                            &CloseTab,
                                            Some("Workspace"),
                                        )
                                        .accessibility_label("Close tab")
                                        .on_click(cx.listener(move |workspace, _, window, cx| {
                                            cx.stop_propagation();
                                            workspace.close_tab(index, window, cx);
                                        })),
                                ),
                        ),
                ),
            );
        }
        if let Some(index) = self
            .tab_hover
            .target
            .filter(|_| reordering.is_none())
            .and_then(|id| self.tabs.iter().position(|tab| tab.id() == id))
        {
            let scroll = self.tab_scroll.clone();
            let transition = self.tab_hover.transition.filter(|_| animate_tab);
            let painted = self.tab_hover.painted.clone();
            let color = cx.theme().ring.opacity(0.65);
            tabs = tabs.child(
                canvas(
                    |_, _, _| (),
                    move |_, (), window, _| {
                        let Some(tab) = scroll.bounds_for_item(index) else {
                            return;
                        };
                        let strip = scroll.bounds();
                        let target = (tab.left() - strip.left(), tab.size.width);
                        let (left, width) = if let Some(((left, width), started)) = transition {
                            let progress = (started.elapsed().as_secs_f32() / 0.15).min(1.);
                            if progress < 1. {
                                window.request_animation_frame();
                            }
                            let eased = 1. - (1. - progress).powi(3);
                            (
                                left + (target.0 - left) * eased,
                                width + (target.1 - width) * eased,
                            )
                        } else {
                            target
                        };
                        painted.set(Some((left, width)));
                        let left = strip.left() + scroll.offset().x + left;
                        let right = (left + width).min(strip.right());
                        let left = left.max(strip.left());
                        if right > left {
                            window.paint_quad(fill(
                                Bounds::new(point(left, strip.top()), size(right - left, px(2.))),
                                color,
                            ));
                        }
                    },
                )
                .absolute()
                .inset_0(),
            );
        } else {
            self.tab_hover.painted.set(None);
        }
        let button = |id, label: &'static str, icon: Icon| {
            Button::new(id)
                .ghost()
                .small()
                .icon(icon)
                .tooltip(label)
                .accessibility_label(label)
        };
        TitleBar::new().h(spacing.xxl).pl_0().child(
            div()
                .flex()
                .items_center()
                .size_full()
                .min_w_0()
                .child(tabs)
                .child(
                    connections_smoke::track(div(), "launcher", 1, cx)
                        .id("workspace-controls")
                        .occlude()
                        .capture_any_mouse_down(cx.listener(|workspace, _, window, cx| {
                            workspace.remember_focus(window, cx);
                        }))
                        .h_full()
                        .flex()
                        .items_center()
                        .flex_none()
                        .gap_1()
                        .px_1()
                        .child(div().relative().child(
                            button(
                                "new-tab",
                                "New tab",
                                Icon::default().path(appearance::NEW_TAB),
                            )
                            .tooltip_with_action("New tab", &NewTab, Some("Workspace"))
                            .on_click(cx.listener(
                                |workspace, _, window, cx| {
                                    workspace.open_default_profile(None, window, cx);
                                },
                            )),
                        ).when_some(ripple, |button, phase| {
                            button.child(div().absolute().inset_0().flex().items_center().justify_center()
                                .child(div().size(px(9. + 24. * phase)).flex_none().rounded_full().border_1()
                                    .border_color(cx.theme().ring.opacity(0.8 * (1. - phase)))))
                        }))
                        .child(self.quick_launch_menu(cx)),
                )
                .child(
                    div()
                        .id("titlebar-drag-region")
                        .flex_1()
                        .min_w(px(12.))
                        .h_full()
                        .window_control_area(WindowControlArea::Drag),
                )
                .child(
                    div()
                        .id("split-controls")
                        .occlude()
                        .capture_any_mouse_down(cx.listener(|workspace, _, window, cx| {
                            workspace.remember_focus(window, cx);
                        }))
                        .h_full()
                        .flex()
                        .items_center()
                        .flex_none()
                        .gap_1()
                        .px_1()
                        .child(
                            button("profiles", "Settings", Icon::new(IconName::Settings))
                                .dropdown_menu({
                                    let workspace = cx.entity().downgrade();
                                    move |menu, window, cx| {
                                        let Some(view) = workspace.upgrade() else { return menu };
                                        let state = view.read(cx);
                                        let choices = state.launcher_profiles();
                                        let selected = state.startup_profile_id.clone();
                                        let connections = workspace.clone();
                                        let startup = workspace.clone();
                                        let menu = menu.item(PopupMenuItem::new("Connections").on_click(
                                            move |_, window, cx| {
                                                let _ = connections.update(cx, |workspace, cx| {
                                                    workspace.toggle_profiles(window, cx)
                                                });
                                            },
                                        ));
                                        #[cfg(windows)]
                                        let menu = menu.item(settings_switch(
                                            "explorer-integration",
                                            "Open with Relay in File Explorer",
                                            |_| crate::settings::explorer::enabled().unwrap_or(false),
                                            |enabled, _| Ok(crate::settings::explorer::set_enabled(enabled)?),
                                        ));
                                        menu.item(PopupMenuItem::new("SSH broadcast")
                                            .on_click({
                                                let workspace = workspace.clone();
                                                move |_, window, cx| {
                                                    let _ = workspace.update(cx, |workspace, cx| workspace.toggle_broadcast(window, cx));
                                                }
                                            }))
                                        .item(PopupMenuItem::new("Port forwards")
                                            .on_click({
                                                let workspace = workspace.clone();
                                                move |_, window, cx| {
                                                    let _ = workspace.update(cx, |workspace, cx| workspace.toggle_forwards(window, cx));
                                                }
                                            }))
                                        .item(PopupMenuItem::new("Open session logs").on_click({
                                            let workspace = workspace.clone();
                                            move |_, _, cx| {
                                                let result = session_log::directory().and_then(|path| {
                                                    std::fs::create_dir_all(&path)?;
                                                    std::process::Command::new("explorer.exe").arg(path).spawn()?;
                                                    Ok(())
                                                });
                                                if let Err(error) = result {
                                                    let _ = workspace.update(cx, |workspace, cx| {
                                                        workspace.config_status = Some(format!("Could not open session logs: {error}").into());
                                                        cx.notify();
                                                    });
                                                }
                                            }
                                        }))
                                        .item(settings_switch(
                                            "record-new-sessions",
                                            "Record new sessions",
                                            |_| session_log::enabled().unwrap_or(false),
                                            |enabled, _| session_log::set_enabled(enabled),
                                        ))
                                        .item(settings_switch(
                                            "reduce-motion",
                                            "Reduce motion",
                                            |cx| cx.reduce_motion(),
                                            |enabled, cx| {
                                                let directory = storage::directory()?;
                                                std::fs::create_dir_all(&directory)?;
                                                write_json(&directory.join(crate::preferences::MOTION_PREFERENCE), &enabled)?;
                                                cx.set_reduce_motion(enabled);
                                                Ok(())
                                            },
                                        ))
                                        .item(PopupMenuItem::new("Animation settings…").on_click(|_, window, cx| {
                                            settings::tab_motion::open(window, cx);
                                        }))
                                        .submenu("Terminal theme", window, cx, |mut menu, _, cx| {
                                            use appearance::TerminalTheme;
                                            let selected = *cx.global::<TerminalTheme>();
                                            for theme in TerminalTheme::ALL {
                                                menu = menu.item(
                                                    PopupMenuItem::new(theme.label())
                                                        .checked(theme == selected)
                                                        .on_click(move |_, _, cx| {
                                                            let saved = storage::directory()
                                                                .map_err(Into::into)
                                                                .and_then(|directory| {
                                                                    std::fs::create_dir_all(&directory)?;
                                                                    write_json(&directory.join("terminal-theme.json"), &theme)
                                                                });
                                                            if let Err(error) = saved {
                                                                eprintln!("Could not save terminal theme: {error}");
                                                            }
                                                            appearance::apply_theme(theme, cx);
                                                        }),
                                                );
                                            }
                                            menu
                                        })
                                        .submenu("Terminal font", window, cx, |mut menu, _, cx| {
                                            use terminal_font::{TerminalFont, TerminalTypography};
                                            let current = TerminalTypography::current(cx);
                                            for choice in TerminalFont::ALL {
                                                menu = menu.item(
                                                    PopupMenuItem::new(choice.family())
                                                        .checked(choice == current.choice)
                                                        .on_click(move |_, _, cx| {
                                                            let result = TerminalTypography::measure(
                                                                choice, TerminalTypography::current(cx).font_size, cx,
                                                            )
                                                                .and_then(|typography| {
                                                                    let directory = storage::directory()?;
                                                                    std::fs::create_dir_all(&directory)?;
                                                                    write_json(&directory.join("terminal-font.json"), &choice)?;
                                                                    cx.set_global(typography);
                                                                    Ok(())
                                                                });
                                                            if let Err(error) = result {
                                                                eprintln!("Could not change terminal font: {error}");
                                                            }
                                                        }),
                                                );
                                            }
                                            menu
                                        })
                                        .submenu("Terminal font size", window, cx, |menu, _, cx| {
                                            use terminal_font::{
                                                DEFAULT_FONT_SIZE, MAX_FONT_SIZE, MIN_FONT_SIZE,
                                                TerminalTypography, set_font_size,
                                            };
                                            let current = TerminalTypography::current(cx).font_size;
                                            let larger = (current + 1).min(MAX_FONT_SIZE);
                                            let smaller = (current - 1).max(MIN_FONT_SIZE);
                                            menu.item(
                                                PopupMenuItem::new(format!("Increase to {larger} px"))
                                                    .disabled(larger == current)
                                                    .on_click(move |_, _, cx| set_font_size(larger, cx)),
                                            )
                                            .item(
                                                PopupMenuItem::new(format!("Decrease to {smaller} px"))
                                                    .disabled(smaller == current)
                                                    .on_click(move |_, _, cx| set_font_size(smaller, cx)),
                                            )
                                            .item(
                                                PopupMenuItem::new("Reset to 14 px")
                                                    .disabled(current == DEFAULT_FONT_SIZE)
                                                    .on_click(|_, _, cx| set_font_size(DEFAULT_FONT_SIZE, cx)),
                                            )
                                        })
                                        .submenu("Terminal spacing", window, cx, |mut menu, _, cx| {
                                            let current = terminal_font::TerminalTypography::current(cx).layout;
                                            for (label, line_spacing) in [("Default line height", 0), ("Airy line height", 4), ("Extra line height", 8)] {
                                                menu = menu.item(PopupMenuItem::new(label)
                                                    .checked(line_spacing == current.line_spacing)
                                                    .on_click(move |_, _, cx| terminal_font::TerminalLayout { line_spacing, ..current }.apply(cx)));
                                            }
                                            for (label, padding) in [("Default padding", 0), ("Medium padding", 4), ("Wide padding", 8)] {
                                                menu = menu.item(PopupMenuItem::new(label)
                                                    .checked(padding == current.padding)
                                                    .on_click(move |_, _, cx| terminal_font::TerminalLayout { padding, ..current }.apply(cx)));
                                            }
                                            menu
                                        })
                                        .submenu(
                                            "Default profile",
                                            window,
                                            cx,
                                            move |mut menu, _, _| {
                                                let reset = startup.clone();
                                                menu = menu
                                                    .item(
                                                        PopupMenuItem::new(
                                                            "Use configured default",
                                                        )
                                                        .checked(selected.is_none())
                                                        .on_click(move |_, window, cx| {
                                                            let _ = reset.update(
                                                                cx,
                                                                |workspace, cx| {
                                                                    workspace.set_startup_profile(
                                                                        None, window, cx,
                                                                    )
                                                                },
                                                            );
                                                        }),
                                                    )
                                                    .separator();
                                                for (_, profile) in &choices {
                                                    let id = profile.id.clone();
                                                    let selected = selected.as_deref() == Some(&id);
                                                    let target = startup.clone();
                                                    menu = menu.item(
                                                        PopupMenuItem::new(profile.name.clone())
                                                            .icon(appearance::profile_icon(&profile.transport))
                                                            .checked(selected)
                                                            .on_click(move |_, window, cx| {
                                                                let _ = target.update(
                                                                    cx,
                                                                    |workspace, cx| {
                                                                        workspace
                                                                            .set_startup_profile(
                                                                                Some(id.clone()),
                                                                                window,
                                                                                cx,
                                                                            )
                                                                    },
                                                                );
                                                            }),
                                                    );
                                                }
                                                menu.scrollable(true)
                                            },
                                        )
                                    }
                                }),
                        )
                        .child(
                            button(
                                "split-right",
                                "Split right",
                                Icon::new(IconName::PanelRight),
                            )
                            .tooltip_with_action("Split right", &SplitRight, Some("Workspace"))
                            .on_click(cx.listener(
                                |workspace, _, window, cx| {
                                    workspace.open_default_profile(Some(Placement::Right), window, cx);
                                },
                            )),
                        )
                        .child(
                            button("split-down", "Split down", Icon::new(IconName::PanelBottom))
                                .tooltip_with_action("Split down", &SplitDown, Some("Workspace"))
                                .on_click(cx.listener(|workspace, _, window, cx| {
                                    workspace.open_default_profile(Some(Placement::Bottom), window, cx);
                                })),
                        ),
                ),
        )
    }
}
