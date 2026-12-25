//! Inline saved connection browser and editor.

use crate::*;

const DIVIDER: Pixels = px(6.);
const MIN_LIST: Pixels = px(220.);
const MIN_EDITOR: Pixels = px(336.);

#[derive(Clone)]
pub(crate) struct ConnectionDividerDrag {
    drawer: bool,
    width: Pixels,
    min: Pixels,
    max: Pixels,
    pub(crate) start_x: Cell<Pixels>,
}

impl ConnectionDividerDrag {
    pub(crate) fn resize(&self, workspace: &mut Workspace, delta: Pixels) {
        let delta = if self.drawer { -delta } else { delta };
        let width = (self.width + delta).clamp(self.min, self.max);
        if self.drawer {
            workspace.connection_drawer_width = Some(width);
        } else {
            workspace.connection_list_width = width;
        }
    }
}

impl Render for ConnectionDividerDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

fn divider(drag: ConnectionDividerDrag, cx: &mut Context<Workspace>) -> impl IntoElement {
    let ring = cx.theme().ring;
    div()
        .id(if drag.drawer {
            "connections-drawer-divider"
        } else {
            "connections-list-divider"
        })
        .role(Role::Splitter)
        .aria_label(if drag.drawer {
            "Connections panel width"
        } else {
            "Saved connections width"
        })
        .aria_numeric_value(f64::from(f32::from(drag.width)))
        .aria_min_numeric_value(f64::from(f32::from(drag.min)))
        .aria_max_numeric_value(f64::from(f32::from(drag.max)))
        .tab_index(0)
        .w(DIVIDER)
        .flex_none()
        .border_l_1()
        .border_color(cx.theme().border)
        .occlude()
        .cursor_col_resize()
        .hover(move |style| style.bg(ring.opacity(0.50)))
        .focus_visible(move |style| style.bg(ring))
        .on_key_down(cx.listener({
            let drag = drag.clone();
            move |workspace, event: &KeyDownEvent, _, cx| {
                let delta = match event.keystroke.key.as_str() {
                    "left" => -px(16.),
                    "right" => px(16.),
                    _ => return,
                };
                drag.resize(workspace, delta);
                cx.stop_propagation();
                cx.notify();
            }
        }))
        .on_drag(drag, |drag, _, window, cx| {
            drag.start_x.set(window.mouse_position().x);
            cx.new(|_| drag.clone())
        })
}

impl Workspace {
    pub(crate) fn connection_panel(
        &self,
        available: Pixels,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let spacing = cx.theme().spacing_tokens();
        let border = cx.theme().border;
        let editor = self.login_editor.as_ref();
        let max_list = available - MIN_EDITOR - DIVIDER;
        let side_by_side = max_list >= MIN_LIST;
        let mut panel = div()
            .id("connection-panel")
            .key_context("ProfilesDialog")
            .track_focus(&self.profiles_focus)
            .tab_group()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .on_action(cx.listener(|view, _: &DismissProfiles, window, cx| {
                if view.profiles_open {
                    view.toggle_profiles(window, cx);
                } else if view.login_editor.take().is_some() {
                    view.login_status = None;
                    view.profiles_focus.focus(window, cx);
                    cx.notify();
                }
            }));
        if let Some(notice) = &self.import_notice {
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .border_b_1()
                    .border_color(border)
                    .child(div().flex_1().text_sm().child(notice.clone()))
                    .child(
                        Button::new("dismiss-import-notice")
                            .ghost()
                            .small()
                            .label("Dismiss")
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.clear_import_notice();
                                cx.notify();
                            })),
                    ),
            );
        }
        let mut columns = div().flex().flex_1().min_w_0().min_h_0();
        if side_by_side || editor.is_none() {
            let mut list = div()
                .id("saved-connections-list")
                .min_h_0()
                .min_w_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .p(spacing.md)
                .gap(spacing.sm)
                .when(side_by_side, |list| {
                    list.w(self.connection_list_width.clamp(MIN_LIST, max_list))
                        .flex_none()
                })
                .when(!side_by_side, |list| list.flex_1())
                .bg(cx.theme().secondary.opacity(0.28))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Saved connections"),
                );
            list = self.connection_management(list, cx);
            if editor.is_none()
                && let Some(status) = &self.login_status
            {
                list = list.child(div().text_sm().child(status.clone()));
            }
            columns = columns.child(self.connection_directory(list, cx));
            if side_by_side {
                columns = columns.child(divider(
                    ConnectionDividerDrag {
                        drawer: false,
                        width: self.connection_list_width.clamp(MIN_LIST, max_list),
                        min: MIN_LIST,
                        max: max_list,
                        start_x: Cell::default(),
                    },
                    cx,
                ));
            }
        }
        if let Some(editor) = editor {
            let form = div()
                .id("connection-editor-form")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(spacing.md);
            let (fields, actions) = self.login_form(
                editor,
                div()
                    .id("connection-editor-fields")
                    .flex()
                    .flex_col()
                    .gap(spacing.sm)
                    .w_full()
                    .max_w(px(560.)),
                cx,
            );
            columns = columns.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(
                        div()
                            .px(spacing.md)
                            .py(spacing.sm)
                            .border_b_1()
                            .border_color(border)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if editor.ec2 || editor.iam {
                                "EC2 login"
                            } else {
                                "SSH login"
                            }),
                    )
                    .child(actions)
                    .child(form.child(fields)),
            );
        } else if side_by_side {
            columns = columns.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .p_5()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("Add a connection or choose Edit from a saved connection’s menu."),
            );
        }
        panel.child(columns)
    }

    pub(crate) fn connection_drawer(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let width = window.viewport_size().width;
        let max = (width - px(190.) - DIVIDER).max(px(0.));
        let min = px(290.).min(max);
        let drawer = self
            .connection_drawer_width
            .unwrap_or(width * 0.48)
            .clamp(min, max);
        div()
            .flex()
            .flex_none()
            .min_h_0()
            .child(
                connections_smoke::track(div(), "connections divider", 0, cx)
                    .flex()
                    .flex_none()
                    .child(divider(
                        ConnectionDividerDrag {
                            drawer: true,
                            width: drawer,
                            min,
                            max,
                            start_x: Cell::default(),
                        },
                        cx,
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .flex_none()
                    .w(drawer)
                    .bg(cx.theme().background)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_3()
                            .py_2()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(div().font_weight(FontWeight::SEMIBOLD).child("Connections"))
                            .child(
                                Button::new("close-profile-drawer")
                                    .small()
                                    .ghost()
                                    .label("Close")
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.toggle_profiles(window, cx)
                                    })),
                            ),
                    )
                    .child(self.connection_panel(drawer, cx)),
            )
    }
}
