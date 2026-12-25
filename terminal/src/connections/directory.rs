//! Connection folder toolbar and the grouped saved connection list.

use crate::*;

impl Workspace {
    pub(super) fn connection_management(
        &self,
        mut drawer: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        drawer = drawer.child(
            connections_smoke::track(div(), "add connection", 1, cx)
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_1()
                .child(
                    Button::new("new-connection-folder")
                        .small()
                        .icon(Icon::default().path("icons/folder-plus.svg"))
                        .label("New folder")
                        .disabled(!self.logins_writable || self.connection_folder_input.is_some())
                        .on_click(cx.listener(|workspace, _, window, cx| {
                            workspace.edit_connection_folder(None, window, cx);
                        })),
                )
                .child(self.add_connection_button("add-connection", cx)),
        );
        if let Some(editor) = &self.connection_folder_input {
            drawer = drawer.child(
                connections_smoke::track(div(), "rename", 1, cx)
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&editor.input).small().aria_label("Folder name")),
                    )
                    .child(
                        Button::new("save-connection-folder")
                            .small()
                            .label(if editor.original.is_some() {
                                "Rename"
                            } else {
                                "Create"
                            })
                            .on_click(cx.listener(|workspace, _, window, cx| {
                                let Some(editor) = &workspace.connection_folder_input else {
                                    return;
                                };
                                let value = editor.input.read(cx).value();
                                let name = value.trim();
                                let original = editor.original.clone();
                                let reserved = ProfileFolder::ALL
                                    .iter()
                                    .any(|folder| folder.label().eq_ignore_ascii_case(name))
                                    || ["Kubernetes", "Split right", "Split down", "Open tabs"]
                                        .iter()
                                        .any(|label| label.eq_ignore_ascii_case(name));
                                let result = if reserved {
                                    Err(anyhow::anyhow!(
                                        "Choose a name different from a built-in group"
                                    ))
                                } else if let Some(original) = &original {
                                    workspace.saved_logins.rename_folder(original, name)
                                } else {
                                    workspace.saved_logins.create_folder(name)
                                };
                                match result {
                                    Ok(()) => {
                                        if let Some(original) = original
                                            && workspace
                                                .collapsed_connection_folders
                                                .remove(&original)
                                        {
                                            workspace
                                                .collapsed_connection_folders
                                                .insert(name.into());
                                        }
                                        workspace.connection_folder_input = None;
                                        workspace.login_status = None;
                                        workspace.profiles_focus.focus(window, cx);
                                    }
                                    Err(error) => {
                                        workspace.login_status = Some(error.to_string().into())
                                    }
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("cancel-connection-folder")
                            .small()
                            .ghost()
                            .label("Cancel")
                            .on_click(cx.listener(|workspace, _, window, cx| {
                                workspace.connection_folder_input = None;
                                workspace.profiles_focus.focus(window, cx);
                                cx.notify();
                            })),
                    ),
            );
        }
        drawer
    }

    pub(super) fn add_connection_button(
        &self,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let workspace = cx.entity().downgrade();
        Button::new(id)
            .small()
            .primary()
            .icon(Icon::default().path(appearance::NEW_TAB))
            .label("Add connection")
            .disabled(!self.logins_writable)
            .dropdown_menu(move |mut menu, _, _| {
                for (label, ec2) in [("Add SSH login", false), ("Add EC2 login", true)] {
                    let target = workspace.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .icon(appearance::ssh_icon(ec2))
                            .on_click(move |_, window, cx| {
                                let _ = target.update(cx, |workspace, cx| {
                                    let editor = if ec2 {
                                        LoginEditor::new_ec2(window, cx)
                                    } else {
                                        LoginEditor::new(None, window, cx)
                                    };
                                    workspace.edit_login(editor, window, cx);
                                });
                            }),
                    );
                }
                menu = menu.separator();
                let target = workspace.clone();
                menu = menu.item(PopupMenuItem::new("Import OpenSSH config").on_click(
                    move |_, window, cx| {
                        let _ = target.update(cx, |workspace, cx| {
                            workspace.import_openssh_config(window, cx);
                        });
                    },
                ));
                menu
            })
    }

    pub(super) fn connection_groups(&self) -> ProfileGroups<&Profile> {
        let connections = self
            .profiles
            .profiles
            .iter()
            .filter(|profile| !matches!(profile.transport, Transport::Local { .. }))
            .map(|profile| (false, profile))
            .chain(
                self.saved_logins
                    .profiles
                    .iter()
                    .map(|profile| (true, profile)),
            );
        grouped_profiles(
            connections,
            &self.saved_logins,
            self.hide_empty_default_folder,
        )
    }

    pub(super) fn connection_directory(
        &self,
        mut drawer: Stateful<Div>,
        mut connections: ProfileGroups<&Profile>,
        selected: Option<(bool, &str)>,
        query: &str,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let searching = !query.is_empty();
        if searching {
            for (folder, rows) in &mut connections {
                if !folder.to_lowercase().contains(query) {
                    rows.retain(|(_, profile)| connection_matches(profile, query));
                }
            }
            connections.retain(|(_, rows)| !rows.is_empty());
        }
        if let Some(probe) = cx.try_global::<connections_smoke::Probe>() {
            probe.record_connections(&connections);
        }
        if connections.is_empty() {
            drawer = drawer.child(
                div()
                    .py_1()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(if searching {
                        "No matching connections"
                    } else {
                        "No saved connections"
                    }),
            );
        }
        let hidden = self
            .hide_empty_default_folder
            .then(|| ProfileFolder::Default.label().to_owned())
            .into_iter()
            .chain(
                self.saved_logins
                    .folders
                    .iter()
                    .filter(|name| self.saved_logins.hides_empty_folder(name))
                    .cloned(),
            )
            .filter(|hidden| !connections.iter().any(|(name, _)| name == hidden))
            .collect::<Vec<_>>();
        for (folder, rows) in connections {
            let collapsed = !searching && self.collapsed_connection_folders.contains(&folder);
            let custom = self.saved_logins.folders.contains(&folder);
            let builtin = folder == ProfileFolder::Default.label();
            let toggle = folder.clone();
            let actions = cx.entity().downgrade();
            let header = if custom {
                connections_smoke::track(div(), "folder actions", 3, cx)
            } else {
                div()
            };
            let header = header
                .flex()
                .w_full()
                .items_center()
                .gap_1()
                .rounded_md()
                .bg(cx.theme().muted.opacity(0.55))
                .child(
                    Button::new(SharedString::from(format!("connection-folder-{folder}")))
                        .small()
                        .ghost()
                        .flex_1()
                        .min_w_0()
                        .accessibility_label(folder.clone())
                        .child(Self::connection_list_label(
                            Icon::default().path(if collapsed {
                                "icons/folder.svg"
                            } else {
                                "icons/folder-open.svg"
                            }),
                            folder.clone(),
                        ))
                        .on_click(cx.listener(move |workspace, _, _, cx| {
                            if !workspace.collapsed_connection_folders.remove(&toggle) {
                                workspace
                                    .collapsed_connection_folders
                                    .insert(toggle.clone());
                            }
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(rows.len().to_string()),
                )
                .when(custom || builtin, |header| {
                    header.child(self.connection_folder_eye(&folder, false, cx))
                })
                .when(builtin, |header| header.child(div().size_5()))
                .when(custom, |header| {
                    header.child(
                        Button::new(SharedString::from(format!(
                            "connection-folder-actions-{folder}"
                        )))
                        .xsmall()
                        .ghost()
                        .icon(Icon::default().path("icons/ellipsis.svg"))
                        .accessibility_label(format!("Actions for {folder}"))
                        .disabled(!self.logins_writable || self.connection_folder_input.is_some())
                        .dropdown_menu(move |menu, _, _| {
                            let rename = actions.clone();
                            let delete = actions.clone();
                            let original = folder.clone();
                            let removed = folder.clone();
                            menu.item(PopupMenuItem::new("Rename folder").on_click(
                                move |_, window, cx| {
                                    let _ = rename.update(cx, |workspace, cx| {
                                        workspace.edit_connection_folder(
                                            Some(original.clone()),
                                            window,
                                            cx,
                                        );
                                    });
                                },
                            ))
                            .item(
                                PopupMenuItem::new("Delete folder").on_click(
                                    move |_, window, cx| {
                                        let _ = delete.update(cx, |workspace, cx| {
                                            workspace.delete_connection_folder(
                                                removed.clone(),
                                                window,
                                                cx,
                                            );
                                        });
                                    },
                                ),
                            )
                        }),
                    )
                });
            let section =
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(header)
                    .when(!collapsed, |section| {
                        section.child(
                            div()
                                .flex()
                                .flex_col()
                                .px_2()
                                .gap_1()
                                .when(rows.is_empty(), |body| {
                                    body.child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child("No saved connections"),
                                    )
                                })
                                .children(rows.into_iter().map(|(managed, profile)| {
                                    self.connection_row(
                                        profile,
                                        managed,
                                        selected == Some((managed, profile.id.as_str())),
                                        narrow,
                                        cx,
                                    )
                                })),
                        )
                    });
            drawer = drawer.child(section);
        }
        if !searching && !hidden.is_empty() {
            drawer = drawer.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        Button::new("hidden-connection-folders")
                            .ghost()
                            .small()
                            .label(format!("Hidden folders ({})", hidden.len()))
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.hidden_connection_folders_open =
                                    !view.hidden_connection_folders_open;
                                cx.notify();
                            })),
                    )
                    .when(self.hidden_connection_folders_open, |section| {
                        section.child(
                            div().flex().gap_1().flex_wrap().children(
                                hidden
                                    .into_iter()
                                    .map(|folder| self.connection_folder_eye(&folder, true, cx)),
                            ),
                        )
                    }),
            );
        }
        if self.layout_path.is_some() {
            drawer = drawer.child(
                Button::new("profile-save-workspace")
                    .small()
                    .ghost()
                    .label("Save workspace layout")
                    .disabled(self.saving)
                    .on_click(cx.listener(|workspace, _, _, cx| workspace.save(cx))),
            );
        }
        drawer
    }
}

fn connection_matches(profile: &Profile, query: &str) -> bool {
    profile.name.to_lowercase().contains(query)
        || match &profile.transport {
            Transport::Ssh(ssh) => {
                ssh.host.to_lowercase().contains(query) || ssh.user.to_lowercase().contains(query)
            }
            Transport::Telnet { host, .. } => host.to_lowercase().contains(query),
            Transport::Serial { port, .. } => port.to_lowercase().contains(query),
            Transport::Local { .. } => false,
        }
}
