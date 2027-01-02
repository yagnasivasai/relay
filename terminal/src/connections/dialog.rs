//! Inline saved connection browser and editor.

use crate::ui::RelayStyle as _;
use crate::*;

pub(crate) const DIVIDER: Pixels = px(6.);
const MIN_LIST: Pixels = px(220.);
const MIN_EDITOR: Pixels = px(336.);

#[derive(Clone)]
pub(crate) struct ConnectionDividerDrag {
    target: Sidebar,
    width: Pixels,
    min: Pixels,
    max: Pixels,
    pub(crate) start_x: Cell<Pixels>,
}

#[derive(Clone, Copy)]
enum Sidebar {
    ConnectionDrawer,
    ConnectionList,
    Settings,
}

impl ConnectionDividerDrag {
    pub(crate) fn save_width(&self, workspace: &Workspace) {
        if !matches!(self.target, Sidebar::Settings)
            || workspace.settings_sidebar_width == self.width
        {
            return;
        }
        if let Some(path) = &workspace.settings_sidebar_width_path
            && let Err(error) =
                preferences::save_settings_sidebar_width(path, workspace.settings_sidebar_width)
        {
            eprintln!("Could not save Settings sidebar width: {error:#}");
        }
    }

    pub(crate) fn resize(&self, workspace: &mut Workspace, delta: Pixels) {
        let delta = if matches!(self.target, Sidebar::ConnectionDrawer) {
            -delta
        } else {
            delta
        };
        let width = (self.width + delta).clamp(self.min, self.max);
        match self.target {
            Sidebar::ConnectionDrawer => workspace.connection_drawer_width = Some(width),
            Sidebar::ConnectionList => workspace.connection_list_width = width,
            Sidebar::Settings => workspace.settings_sidebar_width = width,
        }
    }
}

impl Render for ConnectionDividerDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

fn divider(drag: ConnectionDividerDrag, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    // Keep the original layout width, placing the splitter over the card edge.
    let shift = match drag.target {
        Sidebar::Settings => ui::space::SM + DIVIDER * 0.5,
        Sidebar::ConnectionList => DIVIDER * 0.5,
        Sidebar::ConnectionDrawer => -DIVIDER * 0.5,
    };
    let ring = cx.theme().ring;
    let (id, label) = match drag.target {
        Sidebar::ConnectionDrawer => ("connections-drawer-divider", "Connections panel width"),
        Sidebar::ConnectionList => ("connections-list-divider", "Connection list width"),
        Sidebar::Settings => ("settings-sidebar-divider", "Settings sidebar width"),
    };
    div()
        .id(id)
        .role(Role::Splitter)
        .aria_label(label)
        .aria_numeric_value(f64::from(f32::from(drag.width)))
        .aria_min_numeric_value(f64::from(f32::from(drag.min)))
        .aria_max_numeric_value(f64::from(f32::from(drag.max)))
        .tab_index(0)
        .w(DIVIDER)
        .flex_none()
        .ml(-shift)
        .mr(shift)
        .my(ui::space::SM)
        .rounded_full()
        .occlude()
        .map(|handle| crate::workspace_smoke::track_edge(handle, label, cx))
        .cursor_col_resize()
        .hover(move |style| style.bg(ring.opacity(0.50)))
        .focus_visible(move |style| style.bg(ring))
        .on_key_down(cx.listener({
            let drag = drag.clone();
            move |workspace, event: &KeyDownEvent, _, cx| {
                let Some(delta) = ui::horizontal_resize_delta(event.keystroke.key.as_str()) else {
                    return;
                };
                drag.resize(workspace, delta);
                drag.save_width(workspace);
                cx.stop_propagation();
                cx.notify();
            }
        }))
        .on_drag(drag, |drag, _, window, cx| {
            drag.start_x.set(window.mouse_position().x);
            cx.new(|_| drag.clone())
        })
}

pub(crate) fn settings_sidebar_divider(
    width: Pixels,
    min: Pixels,
    max: Pixels,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + use<> {
    divider(
        ConnectionDividerDrag {
            target: Sidebar::Settings,
            width,
            min,
            max,
            start_x: Cell::default(),
        },
        cx,
    )
}

impl Workspace {
    pub(crate) fn connection_panel(
        &self,
        available: Pixels,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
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
                    .gap(ui::space::SM)
                    .p(ui::space::SM)
                    .child(div().flex_1().body_text(cx).child(notice.clone()))
                    .child(
                        ui::button("dismiss-import-notice")
                            .ghost()
                            .label("Dismiss")
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.clear_import_notice();
                                cx.notify();
                            })),
                    ),
            );
        }
        let groups = self.connection_groups();
        let entries = || {
            groups.iter().flat_map(|(folder, rows)| {
                rows.iter()
                    .map(move |&(managed, profile)| (folder.as_str(), managed, profile))
            })
        };
        let explicit = self.selected_connection.as_ref().and_then(|(managed, id)| {
            entries().find(|(_, candidate, profile)| candidate == managed && profile.id == *id)
        });
        let selection = explicit.or_else(|| {
            entries().find(|(folder, _, _)| !self.collapsed_connection_folders.contains(*folder))
        });
        let selected = selection.map(|(_, managed, profile)| (managed, profile.id.as_str()));
        let details =
            selection.map(|(folder, managed, profile)| (folder.to_owned(), managed, profile));
        let narrow_details = self.connection_details_open && explicit.is_some();
        let mut columns = connections_smoke::track_columns(div(), cx)
            .flex()
            .flex_1()
            .min_w_0()
            .min_h_0();
        if side_by_side || (editor.is_none() && !narrow_details) {
            let mut list = ui::sidebar_card(cx)
                .min_h_0()
                .flex()
                .flex_col()
                .when(!self.profiles_open, |list| list.p(ui::space::SM))
                .gap(ui::space::SM)
                .when(side_by_side, |list| {
                    list.w(self.connection_list_width.clamp(MIN_LIST, max_list))
                        .flex_none()
                })
                .when(!side_by_side, |list| list.flex_1())
                .when(!self.profiles_open, |list| {
                    crate::panel_layout::track(
                        list,
                        crate::panel_layout::Part::SettingsStack("Saved connections list"),
                        cx,
                    )
                })
                .id("saved-connections-list")
                .overflow_y_scroll();
            list = self.connection_management(list, cx);
            if editor.is_none()
                && let Some(status) = &self.login_status
            {
                list = list.child(div().body_text(cx).child(status.clone()));
            }
            let query = self
                .connection_search
                .read(cx)
                .value()
                .trim()
                .to_lowercase();
            columns = columns.child(self.connection_directory(
                list,
                groups,
                selected,
                &query,
                !side_by_side,
                cx,
            ));
            if side_by_side {
                columns = columns.child(divider(
                    ConnectionDividerDrag {
                        target: Sidebar::ConnectionList,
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
                .p(ui::density(cx).panel());
            let (fields, actions) = self.login_form(
                editor,
                div()
                    .id("connection-editor-fields")
                    .flex()
                    .flex_col()
                    .gap(ui::space::SM)
                    .w_full()
                    .min_w_0(),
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
                            .px(ui::density(cx).panel())
                            .py(ui::density(cx).control_gap())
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
        } else if side_by_side || narrow_details {
            columns = columns.child(self.connection_details(details, !side_by_side, cx));
        }
        panel.child(columns)
    }

    fn connection_details(
        &self,
        details: Option<(String, bool, &Profile)>,
        show_back: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let muted = cx.theme().muted_foreground;
        let body = ui::settings_surface(cx)
            .id("connection-details")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .p(ui::density(cx).page());
        let Some((folder, managed, profile)) = details else {
            return body;
        };
        let open = std::rc::Rc::new(profile.clone());
        let edit = open.clone();
        let fields = match &profile.transport {
            Transport::Ssh(ssh) => vec![
                ("Host", ssh.host.clone()),
                ("Username", ssh.user.clone()),
                ("Port", ssh.port.to_string()),
            ],
            Transport::Telnet { host, port } => {
                vec![("Host", host.clone()), ("Port", port.to_string())]
            }
            Transport::Serial { port, baud_rate } => {
                vec![("Port", port.clone()), ("Baud rate", baud_rate.to_string())]
            }
            Transport::Local { .. } => Vec::new(),
        };
        body.child(
            div()
                .flex()
                .flex_col()
                .gap(ui::space::XS)
                .when(show_back, |body| {
                    body.child(
                        ui::button("back-to-connection-list")
                            .ghost()
                            .label("Back to connections")
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.connection_details_open = false;
                                let focus = view.connection_search.focus_handle(cx);
                                ui::focus_next_frame(window, focus);
                                cx.notify();
                            })),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(ui::space::SM)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .gap(ui::space::XS)
                                .child(div().body_text(cx).text_color(muted).child(folder))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(ui::space::SM)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(appearance::profile_icon(&profile.transport))
                                        .child(
                                            div().min_w_0().truncate().child(profile.name.clone()),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(ui::space::SM)
                                .when(managed, |actions| {
                                    actions.child(
                                        ui::button("edit-selected-connection")
                                            .outline()
                                            .label("Edit")
                                            .disabled(!self.logins_writable)
                                            .on_click(cx.listener(move |view, _, window, cx| {
                                                view.edit_login(
                                                    LoginEditor::new(
                                                        Some(edit.as_ref().clone()),
                                                        window,
                                                        cx,
                                                    ),
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    )
                                })
                                .child(
                                    ui::button("open-selected-connection")
                                        .primary()
                                        .label("Connect")
                                        .on_click(cx.listener(move |view, _, window, cx| {
                                            if view.profiles_open {
                                                view.toggle_profiles(window, cx);
                                            }
                                            view.open_selected_profile(
                                                open.as_ref().clone(),
                                                managed,
                                                None,
                                                window,
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                )
                .children(fields.into_iter().map(|(label, value)| {
                    let description = match label {
                        "Baud rate" => "Bits per second.",
                        "Port" if matches!(&profile.transport, Transport::Serial { .. }) => {
                            "Local serial device."
                        }
                        _ => "",
                    };
                    ui::setting_row(
                        cx,
                        label,
                        description,
                        div().min_w_0().max_w_full().body_text(cx).child(value),
                    )
                })),
        )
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
                            target: Sidebar::ConnectionDrawer,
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
                            .px(ui::space::MD)
                            .py(ui::density(cx).control_gap())
                            .child(div().section_heading(cx).child("Connections"))
                            .child(
                                ui::button("close-profile-drawer")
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
