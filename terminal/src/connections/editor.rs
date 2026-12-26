//! SSH and EC2 login editor, keyboard focus, and save controls.

use crate::*;
use gpui_component::notification::NotificationType;

fn login_field(editor: &LoginEditor, label: &'static str, index: usize, cx: &App) -> Div {
    let input = &editor.fields[index];
    let field = crate::ui::labeled_input(label, input, cx);
    if editor.show_validation
        && let Some(error) = editor.field_error(index, &input.read(cx).value())
    {
        field.child(div().text_xs().text_color(cx.theme().danger).child(error))
    } else {
        field
    }
}

impl Workspace {
    fn ec2_key_form(&self, editor: &LoginEditor, cx: &mut Context<Self>) -> impl IntoElement {
        let field = |label, input| crate::ui::labeled_input(label, input, cx);
        let username = editor.fields[2].clone();
        let selected = username.read(cx).value().to_string();
        let mut form = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(login_field(editor, "Profile Name", 0, cx))
            .child(
                div().flex().gap_1().children(
                    [
                        ("Ubuntu", "ubuntu"),
                        ("Amazon Linux", "ec2-user"),
                        ("Debian", "admin"),
                    ]
                    .into_iter()
                    .map(|(label, user)| {
                        let username = username.clone();
                        Button::new(format!("ec2-os-{user}"))
                            .small()
                            .rounded(px(999.))
                            .label(label)
                            .when(selected == user, |button| button.primary())
                            .on_click(move |_, window, cx| {
                                username.update(cx, |input, cx| input.set_value(user, window, cx));
                            })
                    }),
                ),
            )
            .child(login_field(editor, "Host (Public IP or DNS)", 1, cx))
            .child(login_field(editor, "Username", 2, cx))
            .child(login_field(editor, "Port", 3, cx))
            .child(login_field(editor, "Private Key (.pem)", 5, cx));
        #[cfg(windows)]
        {
            let input = editor.fields[5].clone();
            form = form.child(
                Button::new("ec2-key-picker")
                    .label("Choose key fileâ€¦")
                    .on_click(cx.listener(move |_, _, window, cx| {
                        let owner = ec2_key_picker::owner(window);
                        let input = input.clone();
                        cx.spawn_in(window, async move |workspace, cx| {
                            let picked = ec2_key_picker::pick_private_key(owner);
                            let _ = cx.update(|window, cx| {
                                let _ = workspace.update(cx, |workspace, cx| {
                                    if !workspace
                                        .login_editor
                                        .as_ref()
                                        .is_some_and(|editor| editor.fields[5] == input)
                                    {
                                        return;
                                    }
                                    match picked {
                                        Ok(Some(path)) => input.update(cx, |input, cx| {
                                            input.set_value(path.display().to_string(), window, cx);
                                        }),
                                        Ok(None) => {}
                                        Err(error) => {
                                            workspace.login_status =
                                                Some(format!("{error:#}").into())
                                        }
                                    }
                                    cx.notify();
                                });
                            });
                        })
                        .detach();
                    })),
            );
        }
        form = form
            .child(field("Passphrase (optional)", &editor.passphrase))
            .child(
                Button::new("ec2-advanced")
                    .track_focus(&self.profiles_advanced_focus)
                    .ghost()
                    .label(if editor.advanced {
                        "â–¾ Advanced"
                    } else {
                        "â–¸ Advanced"
                    })
                    .on_click(cx.listener(|view, _, _, cx| {
                        if let Some(editor) = &mut view.login_editor {
                            editor.advanced = !editor.advanced;
                            cx.notify();
                        }
                    })),
            );
        if editor.advanced {
            form = form
                .child(div().text_xs().child("Host verification"))
                .child(
                    div().flex().gap_1().children(
                        [("Trust on First Use", false), ("Known hosts", true)]
                            .into_iter()
                            .map(|(label, strict)| {
                                Button::new(("ec2-trust", usize::from(strict)))
                                    .small()
                                    .label(label)
                                    .when(editor.require_known_hosts == strict, |button| {
                                        button.primary()
                                    })
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        if let Some(editor) = &mut view.login_editor {
                                            editor.require_known_hosts = strict;
                                            cx.notify();
                                        }
                                    }))
                            }),
                    ),
                );
            if editor.require_known_hosts {
                form = form.child(login_field(editor, "OpenSSH known_hosts path", 4, cx));
            }
            let jump = editor.fields[6].clone();
            let selected = jump.read(cx).value().to_string();
            let mut hosts = vec![(String::new(), String::from("None"))];
            for profile in self
                .saved_logins
                .profiles
                .iter()
                .chain(&self.profiles.profiles)
            {
                if matches!(profile.transport, Transport::Ssh(_))
                    && editor.original_id() != Some(profile.id.as_str())
                    && !hosts.iter().any(|(id, _)| id == &profile.id)
                {
                    hosts.push((profile.id.clone(), profile.name.clone()));
                }
            }
            let label = hosts
                .iter()
                .find(|(id, _)| id == &selected)
                .map(|(_, name)| name.clone())
                .unwrap_or(selected);
            form = form
                .child(div().text_xs().child("Jump Host (optional)"))
                .child(Button::new("ec2-jump-host").label(label).dropdown_menu(
                    move |mut menu, _, _| {
                        for (id, name) in &hosts {
                            let id = id.clone();
                            let jump = jump.clone();
                            menu = menu.item(PopupMenuItem::new(name.clone()).on_click(
                                move |_, window, cx| {
                                    jump.update(cx, |field, cx| {
                                        field.set_value(id.clone(), window, cx)
                                    });
                                },
                            ));
                        }
                        menu
                    },
                ));
        }
        form
    }
}

impl Workspace {
    pub(crate) fn step_profile_focus(&self, backward: bool, window: &mut Window, cx: &mut App) {
        if let Some(editor) = self.login_editor.as_ref().filter(|editor| editor.ec2) {
            let mut fields: Vec<_> = [0, 1, 2, 3, 5]
                .into_iter()
                .map(|index| editor.fields[index].focus_handle(cx))
                .collect();
            fields.insert(0, self.profiles_folder_focus.clone());
            fields.push(editor.passphrase.focus_handle(cx));
            fields.push(self.profiles_advanced_focus.clone());
            if editor.advanced && editor.require_known_hosts {
                fields.push(editor.fields[4].focus_handle(cx));
            }
            fields.push(self.profiles_save_focus.clone());
            fields.push(self.profiles_cancel_focus.clone());
            let current = window
                .focused(cx)
                .and_then(|current| fields.iter().position(|field| field == &current));
            let index = match (current, backward) {
                (Some(index), false) => (index + 1) % fields.len(),
                (Some(index), true) => (index + fields.len() - 1) % fields.len(),
                (None, false) => 0,
                (None, true) => fields.len() - 1,
            };
            fields[index].focus(window, cx);
        } else {
            if backward {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            if !self.profiles_focus.contains_focused(window, cx) {
                self.profiles_focus.focus(window, cx);
                if !backward {
                    window.focus_next(cx);
                }
            }
        }
    }

    pub(crate) fn edit_login(
        &mut self,
        mut editor: LoginEditor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = editor.fields[0].focus_handle(cx);
        editor.folder = editor
            .original_id()
            .and_then(|id| self.saved_logins.folder_for(id))
            .map(str::to_owned);
        self.connection_selection_task = None;
        self.login_editor = Some(editor);
        self.login_status = None;
        window.on_next_frame(move |window, cx| focus.focus(window, cx));
        cx.notify();
    }

    fn login_folder_picker(&self, editor: &LoginEditor, cx: &mut Context<Self>) -> Div {
        let default = ProfileFolder::Default.label();
        let selected = editor.folder.clone();
        let folders = self.saved_logins.folders.clone();
        let workspace = cx.entity().downgrade();
        let button = Button::new("login-destination-folder")
            .small()
            .track_focus(&self.profiles_folder_focus)
            .icon(Icon::new(IconName::ChevronDown))
            .label(selected.as_deref().unwrap_or(default).to_owned())
            .accessibility_label("Save login to folder")
            .dropdown_menu(move |mut menu, _, _| {
                for folder in std::iter::once(None).chain(folders.iter().cloned().map(Some)) {
                    let target = workspace.clone();
                    let label = folder.as_deref().unwrap_or(default).to_owned();
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .checked(folder == selected)
                            .on_click(move |_, _, cx| {
                                let _ = target.update(cx, |view, cx| {
                                    if let Some(editor) = &mut view.login_editor {
                                        editor.folder = folder.clone();
                                        cx.notify();
                                    }
                                });
                            }),
                    );
                }
                menu
            });
        connections_smoke::track(div(), "save destination", 1, cx)
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(div().text_sm().child("Save to folder"))
            .child(button)
    }
}

impl Workspace {
    fn saved_jump_picker(&self, editor: &LoginEditor, cx: &mut Context<Self>) -> Div {
        let selected = editor.fields[6].read(cx).value().trim().to_string();
        let mut logins = vec![(
            String::new(),
            String::from("None (direct, or manual jump host below)"),
        )];
        for profile in self
            .saved_logins
            .profiles
            .iter()
            .chain(&self.profiles.profiles)
        {
            if let Transport::Ssh(ssh) = &profile.transport
                && editor.original_id() != Some(profile.id.as_str())
                && !logins.iter().any(|(id, _)| id == &profile.id)
            {
                logins.push((
                    profile.id.clone(),
                    format!("{}  ({}@{})", profile.name, ssh.user, ssh.host),
                ));
            }
        }
        let label = if selected.is_empty() {
            logins[0].1.clone()
        } else {
            selected
                .split(',')
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(|id| {
                    logins
                        .iter()
                        .find(|(known, _)| known == id)
                        .map_or_else(|| format!("Unknown login ({id})"), |(_, name)| name.clone())
                })
                .collect::<Vec<_>>()
                .join(" â†’ ")
        };
        let current = selected;
        let target = cx.entity().downgrade();
        let fields = (
            editor.fields[6].clone(),
            editor.jump_fields.clone(),
            editor.jump_password.clone(),
        );
        div().flex().flex_col().gap_1().child(
            Button::new("ssh-jump-saved-login")
                .small()
                .icon(Icon::new(IconName::ChevronDown))
                .label(label)
                .accessibility_label("Jump through a saved login")
                .dropdown_menu(move |mut menu, _, _| {
                    for (id, name) in &logins {
                        let (id, target, fields) = (id.clone(), target.clone(), fields.clone());
                        menu = menu.item(
                            PopupMenuItem::new(name.clone())
                                .checked(id == current)
                                .on_click(move |_, window, cx| {
                                    let (ids, manual, password) = &fields;
                                    ids.update(cx, |field, cx| {
                                        field.set_value(id.clone(), window, cx)
                                    });
                                    if !id.is_empty() {
                                        // A saved login replaces the manual jump host.
                                        for (field, value) in manual.iter().zip(["", "", "22"]) {
                                            field.update(cx, |field, cx| {
                                                field.set_value(value, window, cx)
                                            });
                                        }
                                        password.update(cx, |field, cx| {
                                            field.set_value("", window, cx)
                                        });
                                    }
                                    let _ = target.update(cx, |_, cx| cx.notify());
                                }),
                        );
                    }
                    menu
                }),
        )
    }

    pub(super) fn login_form(
        &self,
        editor: &LoginEditor,
        mut drawer: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> (Stateful<Div>, Div) {
        drawer = drawer.child(self.login_folder_picker(editor, cx));
        if editor.ec2 {
            drawer = drawer.child(self.ec2_key_form(editor, cx));
        } else {
            for (index, label) in LOGIN_FIELDS.iter().take(4).enumerate() {
                drawer = drawer.child(connections_smoke::track_ssh_field(
                    login_field(editor, label, index, cx),
                    index,
                    cx,
                ));
            }
            if !editor.iam {
                drawer = drawer
                        .child(div().text_xs().child("Password (optional)"))
                        .child(Input::new(&editor.password).aria_label("SSH password"))
                        .child(div().text_xs().text_color(cx.theme().muted_foreground)
                            .child("Enter a password to save it in Windows Credential Manager. Leave it blank to keep a saved password or be prompted when connecting."));
            }
            drawer = drawer.child(
                Button::new("ssh-login-advanced")
                    .track_focus(&self.profiles_advanced_focus)
                    .ghost()
                    .label(if editor.advanced {
                        "Hide advanced settings"
                    } else {
                        "Advanced settings"
                    })
                    .on_click(cx.listener(|view, _, _, cx| {
                        if let Some(editor) = &mut view.login_editor {
                            editor.advanced = !editor.advanced;
                            cx.notify();
                        }
                    })),
            );
            if editor.advanced {
                drawer = drawer.child(self.saved_jump_picker(editor, cx));
                drawer = drawer
                        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child("Jump host (optional)"))
                        .child(div().text_xs().text_color(cx.theme().muted_foreground)
                            .child("Connect through another SSH server. Leave the address blank for a direct connection or to use saved jump profiles."))
                        .children(JUMP_FIELDS.iter().zip(&editor.jump_fields).map(|(label, input)| {
                            crate::ui::labeled_input(label, input, cx)
                        }))
                        .child(div().text_xs().child("Jump password (optional)"))
                        .child(Input::new(&editor.jump_password).aria_label("Jump host password"))
                        .child(div().text_xs().text_color(cx.theme().muted_foreground)
                            .child("Leave the jump username blank to use your SSH username. An entered password is saved in Windows Credential Manager."));
                drawer = drawer.child(div().text_xs().text_color(cx.theme().muted_foreground)
                        .child("Leave host verification blank to trust the first host key. To verify it in advance, enter a fingerprint or known_hosts file below."));
                for (index, (label, input)) in
                    LOGIN_FIELDS.iter().zip(&editor.fields).enumerate().skip(4)
                {
                    if index != 5 || editor.has_existing_private_key() {
                        drawer = drawer.child(crate::ui::labeled_input(label, input, cx));
                    }
                }
                drawer = drawer
                    .child(
                        Checkbox::new("ssh-login-agent")
                            .disabled(editor.iam)
                            .label("Use SSH agent")
                            .checked(editor.agent)
                            .on_click(cx.listener(|view, checked, _, cx| {
                                if let Some(editor) = &mut view.login_editor {
                                    editor.agent = *checked;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("ssh-login-interactive")
                            .disabled(editor.iam)
                            .label("Keyboard-interactive")
                            .checked(editor.interactive)
                            .on_click(cx.listener(|view, checked, _, cx| {
                                if let Some(editor) = &mut view.login_editor {
                                    editor.interactive = *checked;
                                }
                                cx.notify();
                            })),
                    )
                    .when(editor.agent, |drawer| {
                        drawer.child(
                            Checkbox::new("ssh-login-pageant")
                                .disabled(editor.iam)
                                .label("Use Pageant")
                                .checked(editor.pageant)
                                .on_click(cx.listener(|view, checked, _, cx| {
                                    if let Some(editor) = &mut view.login_editor {
                                        editor.pageant = *checked;
                                    }
                                    cx.notify();
                                })),
                        )
                    })
                    .when(editor.interactive, |drawer| {
                        drawer.child(
                            Checkbox::new("ssh-login-password-first")
                                .disabled(editor.iam)
                                .label("Send a password first")
                                .checked(editor.password_first)
                                .on_click(cx.listener(|view, checked, _, cx| {
                                    if let Some(editor) = &mut view.login_editor {
                                        editor.password_first = *checked;
                                    }
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        Checkbox::new("ssh-login-agent-forward")
                            .label("Forward local agent")
                            .checked(editor.agent_forward)
                            .on_click(cx.listener(|view, checked, _, cx| {
                                if let Some(editor) = &mut view.login_editor {
                                    editor.agent_forward = *checked;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("ssh-login-share")
                            .label("Reuse SSH connection")
                            .checked(editor.reuse_session)
                            .on_click(cx.listener(|view, checked, _, cx| {
                                if let Some(editor) = &mut view.login_editor {
                                    editor.reuse_session = *checked;
                                }
                                cx.notify();
                            })),
                    );
            }
        }
        let footer = connections_smoke::track(div(), "save login", 1, cx)
            .flex()
            .flex_none()
            .justify_end()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .when_some(self.login_status.clone(), |footer, message| {
                footer.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(cx.theme().danger)
                        .child(message),
                )
            })
            .child(
                Button::new("cancel-ssh-login")
                    .track_focus(&self.profiles_cancel_focus)
                    .small()
                    .ghost()
                    .label("Cancel")
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.login_editor = None;
                        view.profiles_focus.focus(window, cx);
                        view.login_status = None;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("save-ssh-login")
                    .track_focus(&self.profiles_save_focus)
                    .small()
                    .primary()
                    .label(if editor.ec2 || editor.iam {
                        "Save EC2 login"
                    } else {
                        "Save SSH login"
                    })
                    .on_click(cx.listener(|view, _, window, cx| {
                        let Some(editor) = &mut view.login_editor else {
                            return;
                        };
                        view.login_status = None;
                        if let Some((index, _)) = editor.first_invalid_field(cx) {
                            editor.show_validation = true;
                            if index == 4 {
                                editor.advanced = true;
                            }
                            let field = editor.fields[index].clone();
                            window.on_next_frame(move |window, cx| {
                                field.focus_handle(cx).focus(window, cx);
                            });
                            cx.notify();
                            return;
                        }
                        match editor.save(&mut view.saved_logins, cx) {
                            Ok(id) => {
                                view.selected_connection = Some((true, id));
                                view.connection_details_open = false;
                                let status = if editor.ec2 || editor.iam {
                                    "EC2 login saved"
                                } else {
                                    "SSH login saved"
                                };
                                view.login_editor = None;
                                view.profiles_focus.focus(window, cx);
                                crate::ui::toast(window, cx, NotificationType::Success, status);
                            }
                            Err(error) => {
                                view.login_status = Some(format!("{error:#}").into());
                                crate::ui::toast(
                                    window,
                                    cx,
                                    NotificationType::Error,
                                    "Could not save connection",
                                );
                            }
                        }
                        cx.notify();
                    })),
            );
        (drawer, footer)
    }
}
