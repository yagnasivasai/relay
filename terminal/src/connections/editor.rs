//! SSH and EC2 login editor, keyboard focus, and save controls.

use crate::ui::RelayStyle as _;
use crate::*;
use gpui_component::notification::NotificationType;

fn login_field(editor: &LoginEditor, label: &'static str, index: usize, cx: &App) -> Div {
    let input = &editor.fields[index];
    let description = match index {
        0 => "Choose a name for the connections list.",
        1 => "Enter the server address or DNS name.",
        2 => "Sign in as this user on the server.",
        3 => "SSH uses port 22 by default.",
        4 => {
            "Optional: pin a verified fingerprint or known_hosts file. Leave blank to confirm unknown host keys when connecting."
        }
        5 => "Choose the private key used to authenticate.",
        6 => "List saved jump profiles in connection order.",
        7 => "Route the SSH connection through this proxy.",
        8 => "Sign in to the proxy with this account.",
        _ => "Name the environment variable containing the proxy password.",
    };
    let field = ui::preference_field(cx, label, description, input);
    if editor.show_validation
        && let Some(error) = editor.field_error(index, &input.read(cx).value())
    {
        field.child(
            div()
                .caption_text()
                .text_color(cx.theme().danger)
                .child(error),
        )
    } else {
        field
    }
}

impl Workspace {
    fn login_advanced_button(
        &self,
        id: &'static str,
        label: &'static str,
        cx: &Context<Self>,
    ) -> Button {
        ui::button(id)
            .track_focus(&self.profiles_advanced_focus)
            .ghost()
            .label(label)
            .on_click(cx.listener(|view, _, _, cx| {
                if let Some(editor) = &mut view.login_editor {
                    editor.advanced = !editor.advanced;
                    cx.notify();
                }
            }))
    }

    fn ec2_key_form(&self, editor: &LoginEditor, cx: &mut Context<Self>) -> impl IntoElement {
        let username = editor.fields[2].clone();
        let selected = username.read(cx).value().to_string();
        let mut form = ui::settings_card(cx)
            .flex()
            .flex_col()
            .gap(ui::space::XS)
            .child(login_field(editor, "Profile Name", 0, cx))
            .child(
                div().flex().gap(ui::space::XS).children(
                    [
                        ("Ubuntu", "ubuntu"),
                        ("Amazon Linux", "ec2-user"),
                        ("Debian", "admin"),
                    ]
                    .into_iter()
                    .map(|(label, user)| {
                        let username = username.clone();
                        ui::button(format!("ec2-os-{user}"))
                            .rounded_full()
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
                ui::button("ec2-key-picker")
                    .label("Choose key file…")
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
            .child(ui::preference_field(
                cx,
                "Passphrase (optional)",
                "Unlock the selected private key.",
                &editor.passphrase,
            ))
            .child(self.login_advanced_button(
                "ec2-advanced",
                if editor.advanced {
                    "▾ Advanced"
                } else {
                    "▸ Advanced"
                },
                cx,
            ));
        if editor.advanced {
            form = form.child(ui::setting_row(
                cx,
                "Host verification",
                "Confirm unknown host keys when connecting, or verify them against a known_hosts file.",
                ui::toolbar(cx).justify_end().children(
                    [("Ask on first connection", false), ("Known hosts", true)]
                        .into_iter()
                        .map(|(label, strict)| {
                            ui::button(("ec2-trust", usize::from(strict)))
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
            ));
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
            form = form.child(ui::setting_row(
                cx,
                "Jump host (optional)",
                "Connect through a saved SSH profile.",
                ui::button("ec2-jump-host")
                    .label(label)
                    .dropdown_menu(move |mut menu, _, _| {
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
                    }),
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
        ui::focus_next_frame(window, focus);
        cx.notify();
    }

    fn login_folder_picker(&self, editor: &LoginEditor, cx: &mut Context<Self>) -> Div {
        let default = ProfileFolder::Default.label();
        let selected = editor.folder.clone();
        let folders = self.saved_logins.folders.clone();
        let workspace = cx.entity().downgrade();
        let button = ui::button("login-destination-folder")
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
            .border_b_1()
            .border_color(cx.theme().border)
            .pb(ui::space::SM)
            .flex_wrap()
            .flex()
            .items_center()
            .justify_between()
            .gap(ui::space::SM)
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(ui::space::XS)
                    .child(div().body_text(cx).child("Save to folder"))
                    .child(
                        div()
                            .caption_text()
                            .text_color(cx.theme().muted_foreground)
                            .child("Choose where this profile appears."),
                    ),
            )
            .child(button)
    }
}

impl Workspace {
    fn saved_jump_picker(&self, editor: &LoginEditor, cx: &mut Context<Self>) -> Div {
        let selected = editor.fields[6].read(cx).value().trim().to_string();
        let mut logins = vec![(String::new(), String::from("Direct connection"))];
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
                .join(" → ")
        };
        let current = selected;
        let target = cx.entity().downgrade();
        let fields = (
            editor.fields[6].clone(),
            editor.jump_fields.clone(),
            editor.jump_password.clone(),
        );
        ui::setting_row(
            cx,
            "Saved jump profiles",
            "Choose a saved gateway to reach a private server.",
            ui::button("ssh-jump-saved-login")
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
                                    let _ = target.update(cx, |view, cx| {
                                        if let Some(editor) = &mut view.login_editor {
                                            editor.manual_gateway = false;
                                            editor.multiple_gateways = false;
                                        }
                                        cx.notify();
                                    });
                                }),
                        );
                    }
                    menu
                }),
        )
    }

    fn login_toggle(
        id: &'static str,
        enabled: bool,
        show: &'static str,
        hide: &'static str,
        field: fn(&mut LoginEditor) -> &mut bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        ui::button(id)
            .ghost()
            .label(if enabled { hide } else { show })
            .on_click(cx.listener(move |view, _, _, cx| {
                if let Some(editor) = &mut view.login_editor {
                    let value = field(editor);
                    *value = !*value;
                    cx.notify();
                }
            }))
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
                drawer = drawer.child(ui::setting_row(
cx,
"Password (optional)",
"Save in Windows Credential Manager. Leave blank to keep a saved password or enter it when connecting.",
ui::preference_control(ui::input(&editor.password).aria_label("SSH password")),
));
            }
            drawer = drawer.child(self.login_advanced_button(
                "ssh-login-advanced",
                if editor.advanced {
                    "Hide advanced settings"
                } else {
                    "Advanced settings"
                },
                cx,
            ));
            if editor.advanced {
                drawer = drawer.child(login_field(editor, LOGIN_FIELDS[4], 4, cx));
                if editor.has_existing_private_key() {
                    drawer = drawer.child(login_field(editor, LOGIN_FIELDS[5], 5, cx));
                }
                drawer = drawer.child(self.saved_jump_picker(editor, cx));
                if editor.fields[6].read(cx).value().trim().is_empty() {
                    drawer = drawer.child(Self::login_toggle(
                        "manual-gateway",
                        editor.manual_gateway,
                        "Enter a gateway manually",
                        "Hide manual gateway",
                        |editor| &mut editor.manual_gateway,
                        cx,
                    ));
                    if editor.manual_gateway {
                        let hints = [
                            "Enter the gateway address.",
                            "Leave blank to use your SSH username.",
                            "Usually 22.",
                        ];
                        for ((label, input), hint) in
                            JUMP_FIELDS.iter().zip(&editor.jump_fields).zip(hints)
                        {
                            drawer = drawer.child(ui::preference_field(cx, label, hint, input));
                        }
                        drawer = drawer.child(ui::setting_row(
                            cx,
                            "Jump password (optional)",
                            "Save the gateway password in Windows Credential Manager.",
                            ui::preference_control(
                                ui::input(&editor.jump_password).aria_label("Jump host password"),
                            ),
                        ));
                    }
                }
                if !editor.manual_gateway {
                    drawer = drawer.child(Self::login_toggle(
                        "multiple-gateways",
                        editor.multiple_gateways,
                        "Use multiple jump hosts",
                        "Hide jump profile IDs",
                        |editor| &mut editor.multiple_gateways,
                        cx,
                    ));
                    if editor.multiple_gateways {
                        drawer = drawer.child(login_field(editor, LOGIN_FIELDS[6], 6, cx));
                    }
                }
                drawer = drawer.child(Self::login_toggle(
                    "ssh-proxy-fields",
                    editor.show_proxy,
                    "Use a proxy",
                    "Hide proxy settings",
                    |editor| &mut editor.show_proxy,
                    cx,
                ));
                if editor.show_proxy {
                    drawer = drawer.child(login_field(editor, LOGIN_FIELDS[7], 7, cx));
                    if editor.fields[7..]
                        .iter()
                        .any(|field| !field.read(cx).value().trim().is_empty())
                    {
                        drawer = drawer
                            .child(login_field(editor, LOGIN_FIELDS[8], 8, cx))
                            .child(login_field(editor, LOGIN_FIELDS[9], 9, cx));
                    }
                }
                drawer = drawer
                    .child(ui::setting_row(
                        cx,
                        "Use SSH agent",
                        "Sign in with a key you already loaded. Run ssh-add -l locally to list available keys.",
                        ui::checkbox("ssh-login-agent")
                            .disabled(editor.iam)
                            .accessibility_label("Use SSH agent")
                            .checked(editor.agent)
                            .on_click(cx.listener(|view, checked, _, cx| {
                                if let Some(editor) = &mut view.login_editor {
                                    editor.agent = *checked;
                                }
                                cx.notify();
                            })),
                    ))
                    .child(ui::setting_row(
                        cx,
                        "Keyboard-interactive",
                        "Allow the server to ask additional sign-in questions.",
                        ui::checkbox("ssh-login-interactive")
                            .disabled(editor.iam)
                            .accessibility_label("Keyboard-interactive")
                            .checked(editor.interactive)
                            .on_click(cx.listener(|view, checked, _, cx| {
                                if let Some(editor) = &mut view.login_editor {
                                    editor.interactive = *checked;
                                }
                                cx.notify();
                            })),
                    ))
                    .when(editor.agent, |drawer| {
                        drawer.child(ui::setting_row(
                            cx,
                            "Use Pageant",
                            "Use the keys available through Pageant.",
                            ui::checkbox("ssh-login-pageant")
                                .disabled(editor.iam)
                                .accessibility_label("Use Pageant")
                                .checked(editor.pageant)
                                .on_click(cx.listener(|view, checked, _, cx| {
                                    if let Some(editor) = &mut view.login_editor {
                                        editor.pageant = *checked;
                                    }
                                    cx.notify();
                                })),
                        ))
                    })
                    .when(editor.interactive, |drawer| {
                        drawer.child(ui::setting_row(
                            cx,
                            "Send a password first",
                            "Try password authentication before other interactive prompts.",
                            ui::checkbox("ssh-login-password-first")
                                .disabled(editor.iam)
                                .accessibility_label("Send a password first")
                                .checked(editor.password_first)
                                .on_click(cx.listener(|view, checked, _, cx| {
                                    if let Some(editor) = &mut view.login_editor {
                                        editor.password_first = *checked;
                                    }
                                    cx.notify();
                                })),
                        ))
                    })
                    .child(ui::setting_row(
                        cx,
                        "Forward local agent",
                        "Only enable this on a trusted host. It can use your keys to sign in to other servers while connected.",
                        ui::checkbox("ssh-login-agent-forward")
                            .accessibility_label("Forward local agent")
                            .checked(editor.agent_forward)
                            .on_click(cx.listener(|view, checked, _, cx| {
                                if let Some(editor) = &mut view.login_editor {
                                    editor.agent_forward = *checked;
                                }
                                cx.notify();
                            })),
                    ))
                    .child(ui::setting_row(
                        cx,
                        "Reuse SSH connection",
                        "Share an existing connection between compatible sessions.",
                        ui::checkbox("ssh-login-share")
                            .accessibility_label("Reuse SSH connection")
                            .checked(editor.reuse_session)
                            .on_click(cx.listener(|view, checked, _, cx| {
                                if let Some(editor) = &mut view.login_editor {
                                    editor.reuse_session = *checked;
                                }
                                cx.notify();
                            })),
                    ));
            }
        }
        let footer = connections_smoke::track(div(), "save login", 1, cx)
            .flex()
            .flex_none()
            .justify_end()
            .items_center()
            .gap(ui::space::SM)
            .px(ui::space::MD)
            .py(ui::density(cx).control_gap())
            .border_b_1()
            .border_color(cx.theme().border)
            .when_some(self.login_status.clone(), |footer, message| {
                footer.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .caption_text()
                        .text_color(cx.theme().danger)
                        .child(message),
                )
            })
            .child(
                ui::button("cancel-ssh-login")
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
                ui::button("save-ssh-login")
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
