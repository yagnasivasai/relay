//! Workspace title bar, tab strip, and tab switching menus.

use crate::*;

#[derive(Clone)]
struct DraggedTab(EntityId, String);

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
        let spacing = cx.theme().spacing_tokens();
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
            let disconnected = tab
                .terminal()
                .and_then(|tab| {
                    let dock = tab.dock.read(cx);
                    terminal_target(dock, window, cx, tab.last_focus.as_ref())
                        .and_then(|(_, id, _)| dock.panel(id))
                })
                .and_then(|panel| panel.view().downcast::<TerminalView>().ok())
                .is_some_and(|terminal| terminal.read(cx).is_disconnected());
            let accent = if disconnected {
                cx.theme().danger
            } else {
                cx.theme().ring
            };
            tabs = tabs.child(
                div()
                    .id(("workspace-tab", id))
                    .role(Role::Tab)
                    .aria_label(tab.title().to_owned())
                    .aria_selected(active)
                    .when(disconnected, |tab| tab.aria_description("Disconnected"))
                    .group("workspace-tab")
                    .relative()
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
                    .hover(|style| {
                        if active {
                            style.bg(cx.theme().tab_active)
                        } else {
                            style.bg(cx.theme().secondary_hover)
                        }
                    })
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
                    .when(active, |tab| {
                        let border = div().absolute().inset_0();
                        tab.child(if window.is_window_active() && !cx.reduce_motion() {
                            border
                                .with_animation(
                                    ("active-tab-fire", id),
                                    Animation::new(std::time::Duration::from_millis(1650))
                                        .repeat()
                                        .with_max_fps(24.),
                                    |border, phase| border.child(appearance::tab_fire(phase)),
                                )
                                .into_any_element()
                        } else {
                            border.child(appearance::tab_fire(0.25)).into_any_element()
                        })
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
                                    .tooltip_with_action("Close tab", &CloseTab, Some("Workspace"))
                                    .accessibility_label("Close tab")
                                    .on_click(cx.listener(move |workspace, _, window, cx| {
                                        cx.stop_propagation();
                                        workspace.close_tab(index, window, cx);
                                    })),
                            ),
                    ),
            );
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
                        .child(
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
                        )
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
                                        let recording = session_log::enabled().unwrap_or(false);
                                        let reduce_motion = cx.reduce_motion();
                                        let motion_workspace = workspace.clone();
                                        let startup = workspace.clone();
                                        menu.item(PopupMenuItem::new("Connections").on_click(
                                            move |_, window, cx| {
                                                let _ = connections.update(cx, |workspace, cx| {
                                                    workspace.toggle_profiles(window, cx)
                                                });
                                            },
                                        ))
                                        .item(PopupMenuItem::new("SSH broadcast")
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
                                        .item(PopupMenuItem::new("Record new sessions")
                                            .checked(recording)
                                            .on_click({
                                                let workspace = workspace.clone();
                                                move |_, _, cx| {
                                                    if let Err(error) = session_log::set_enabled(!recording) {
                                                        let _ = workspace.update(cx, |workspace, cx| {
                                                            workspace.config_status = Some(format!("Could not change session logging: {error}").into());
                                                            cx.notify();
                                                        });
                                                    }
                                                }
                                            }),
                                        )
                                        .item(PopupMenuItem::new("Reduce motion")
                                            .checked(reduce_motion)
                                            .on_click(move |_, _, cx| {
                                                let result = storage::directory().map_err(Into::into)
                                                    .and_then(|directory| {
                                                        std::fs::create_dir_all(&directory)?;
                                                        write_json(&directory.join(crate::preferences::MOTION_PREFERENCE), &!reduce_motion)
                                                    });
                                                match result {
                                                    Ok(()) => cx.set_reduce_motion(!reduce_motion),
                                                    Err(error) => {
                                                        let _ = motion_workspace.update(cx, |workspace, cx| {
                                                            workspace.config_status = Some(format!("Could not save motion preference: {error}").into());
                                                            cx.notify();
                                                        });
                                                    }
                                                }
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
