//! Workspace title bar, tab strip, and tab switching menus.

use crate::ui::RelayStyle as _;
use crate::*;

#[derive(Clone)]
struct DraggedTab {
    id: EntityId,
    title: String,
    scroll: ScrollHandle,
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The drag preview is painted only while dragging. Keep scrolling even
        // when the pointer stays still, without a timer surviving the drop.
        let strip = self.scroll.bounds();
        let cursor = window.mouse_position();
        if strip.contains(&cursor) {
            let edge = px(32.).min(strip.size.width * 0.5);
            let left = (edge - (cursor.x - strip.left())).max(px(0.));
            let right = (edge - (strip.right() - cursor.x)).max(px(0.));
            let mut offset = self.scroll.offset();
            let next = (offset.x + (left - right) * 0.5).clamp(-self.scroll.max_offset().x, px(0.));
            if next != offset.x {
                offset.x = next;
                self.scroll.set_offset(offset);
                window.on_next_frame(|window, _| window.refresh());
            }
        }
        div()
            .px(ui::space::MD)
            .py(ui::density(cx).control_gap())
            .bg(cx.theme().tab_active)
            .text_color(cx.theme().tab_active_foreground)
            .border_1()
            .border_color(cx.theme().border)
            .child(self.title.clone())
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

        let tab_animation = *cx.global::<TabAnimation>();
        let tab_motion = *cx.global::<TabMotionSettings>();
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
                        .body_text(cx)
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
                        .on_drag(
                            DraggedTab {
                                id,
                                title: tab.title().to_owned(),
                                scroll: self.tab_scroll.clone(),
                            },
                            |drag, _, _, cx| cx.new(|_| drag.clone()),
                        )
                        .drag_over::<DraggedTab>(|style, _, _, cx| {
                            style.bg(cx.theme().tab_active.blend(cx.theme().ring.opacity(0.25)))
                        })
                        .on_drop(cx.listener(move |workspace, drag: &DraggedTab, _, cx| {
                            workspace.move_tab(drag.id, index, cx);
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
                                    ui::button(("close-workspace-tab", index))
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
            ui::button(id)
                .ghost()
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
                        .gap(ui::space::XS)
                        .px(ui::space::XS)
                        .child(
                            div()
                                .relative()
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
                                .when_some(ripple, |button, phase| {
                                    button.child(
                                        div()
                                            .absolute()
                                            .inset_0()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                div()
                                                    .size(px(9. + 24. * phase))
                                                    .flex_none()
                                                    .rounded_full()
                                                    .border_1()
                                                    .border_color(
                                                        cx.theme().ring.opacity(0.8 * (1. - phase)),
                                                    ),
                                            ),
                                    )
                                }),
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
                        .gap(ui::space::XS)
                        .px(ui::space::XS)
                        .child(
                            button("profiles", "Settings", Icon::new(IconName::Settings)).on_click(
                                cx.listener(|workspace, _, window, cx| {
                                    workspace.open_settings(window, cx)
                                }),
                            ),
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
                                    workspace.open_default_profile(
                                        Some(Placement::Right),
                                        window,
                                        cx,
                                    );
                                },
                            )),
                        )
                        .child(
                            button("split-down", "Split down", Icon::new(IconName::PanelBottom))
                                .tooltip_with_action("Split down", &SplitDown, Some("Workspace"))
                                .on_click(cx.listener(|workspace, _, window, cx| {
                                    workspace.open_default_profile(
                                        Some(Placement::Bottom),
                                        window,
                                        cx,
                                    );
                                })),
                        ),
                ),
        )
    }
}
