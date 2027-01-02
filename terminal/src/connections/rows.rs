//! Saved connection rows and folder actions.

use crate::*;

impl Workspace {
    pub(crate) fn connection_list_label(icon: Icon, label: String) -> impl IntoElement {
        div()
            .flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(ui::space::XS)
            .child(icon.small().flex_shrink_0())
            .child(div().min_w_0().truncate().child(label))
    }

    pub(crate) fn connection_row(
        &self,
        profile: &Profile,
        managed: bool,
        selected: bool,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Share the immutable row snapshot between click and menu callbacks.
        let profile = std::sync::Arc::new(profile.clone());
        let open = profile.clone();
        let mut row = connections_smoke::track(div(), "connection actions", 1, cx)
            .flex()
            .items_center()
            .gap(ui::space::XS)
            .rounded(ui::tokens::CONTROL_RADIUS)
            .when(selected, |row| row.bg(cx.theme().secondary))
            .child(
                ui::button(SharedString::from(format!("connect-{}", profile.id)))
                    .ghost()
                    .small()
                    .flex_1()
                    .min_w_0()
                    .accessibility_label(profile.name.clone())
                    .child(Self::connection_list_label(
                        appearance::profile_icon(&profile.transport),
                        profile.name.clone(),
                    ))
                    .disabled(self.login_editor.is_some())
                    .on_click(
                        cx.listener(move |workspace, event: &ClickEvent, window, cx| {
                            workspace.connection_selection_task = None;
                            if event.click_count() == 2 {
                                if workspace.profiles_open {
                                    workspace.toggle_profiles(window, cx);
                                }
                                workspace.open_selected_profile(
                                    open.as_ref().clone(),
                                    managed,
                                    None,
                                    window,
                                    cx,
                                );
                                return;
                            }
                            workspace.selected_connection = Some((managed, open.id.clone()));
                            if narrow && !event.is_keyboard() {
                                // Keep the row under the pointer for the second click.
                                let active =
                                    workspace.tabs.get(workspace.active).map(WorkspaceTab::id);
                                // SAFETY: GetDoubleClickTime takes no arguments and reads a system setting.
                                let delay = unsafe {
                                    windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime(
                                    )
                                };
                                let timer = cx
                                    .background_executor()
                                    .timer(Duration::from_millis(u64::from(delay)));
                                workspace.connection_selection_task =
                                    Some(cx.spawn(async move |view, cx| {
                                        timer.await;
                                        let _ = view.update(cx, |view, cx| {
                                            if view.tabs.get(view.active).map(WorkspaceTab::id)
                                                == active
                                            {
                                                view.connection_details_open = true;
                                                cx.notify();
                                            }
                                        });
                                    }));
                            } else {
                                workspace.connection_details_open = true;
                            }
                            cx.notify();
                        }),
                    ),
            );

        if let Transport::Ssh(ssh) = &profile.transport {
            let password = ssh.password_prompt;
            let passphrase = ssh.can_save_key_passphrase();
            if managed || password || passphrase {
                let workspace = cx.entity().downgrade();
                row = row.child(
                    ui::button(SharedString::from(format!(
                        "connection-options-{}",
                        profile.id
                    )))
                    .ghost()
                    .small()
                    .flex_none()
                    .icon(Icon::default().path("icons/ellipsis.svg"))
                    .tooltip("Connection actions")
                    .accessibility_label(format!("Actions for {}", profile.name))
                    .dropdown_menu(move |mut menu, window, cx| {
                        if managed {
                            let edit = profile.clone();
                            let target = workspace.clone();
                            menu = menu.item(PopupMenuItem::new("Edit login").on_click(
                                move |_, window, cx| {
                                    let _ = target.update(cx, |workspace, cx| {
                                        let editor = LoginEditor::new(
                                            Some(edit.as_ref().clone()),
                                            window,
                                            cx,
                                        );
                                        workspace.edit_login(editor, window, cx);
                                    });
                                },
                            ));
                            if let Some(view) = workspace.upgrade() {
                                let saved = &view.read(cx).saved_logins;
                                let folders = saved.folders.clone();
                                let current = saved.folder_for(&profile.id).map(str::to_owned);
                                if !folders.is_empty() {
                                    let target = workspace.clone();
                                    let id = profile.id.clone();
                                    menu = menu.submenu(
                                        "Move to folder",
                                        window,
                                        cx,
                                        move |mut menu, _, _| {
                                            let locations = std::iter::once(None)
                                                .chain(folders.iter().cloned().map(Some));
                                            for folder in locations {
                                                let target = target.clone();
                                                let id = id.clone();
                                                let selected = current == folder;
                                                menu = menu.item(
                                                    PopupMenuItem::new(
                                                        folder
                                                            .as_deref()
                                                            .unwrap_or(
                                                                ProfileFolder::Default.label(),
                                                            )
                                                            .to_owned(),
                                                    )
                                                    .checked(selected)
                                                    .disabled(selected)
                                                    .on_click(move |_, _, cx| {
                                                        let _ =
                                                            target.update(cx, |workspace, cx| {
                                                                workspace.login_status = workspace
                                                                    .saved_logins
                                                                    .move_to_folder(
                                                                        &id,
                                                                        folder.as_deref(),
                                                                    )
                                                                    .err()
                                                                    .map(|error| {
                                                                        format!("{error:#}").into()
                                                                    });
                                                                cx.notify();
                                                            });
                                                    }),
                                                );
                                            }
                                            menu
                                        },
                                    );
                                }
                            }
                        }
                        for (enabled, is_password, label, cleared) in [
                            (
                                password,
                                true,
                                "Forget saved password",
                                "Saved SSH password cleared",
                            ),
                            (
                                passphrase,
                                false,
                                "Forget key passphrase",
                                "Saved key passphrase cleared",
                            ),
                        ] {
                            if !enabled {
                                continue;
                            }
                            let target = workspace.clone();
                            let profile = profile.clone();
                            menu =
                                menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                                    let _ = target.update(cx, |workspace, cx| {
                                    let Transport::Ssh(ssh) = &profile.transport else {
                                        return;
                                    };
                                    let credential = if is_password {
                                        Some(ssh.password_store(&profile.id))
                                    } else {
                                        ssh.key_passphrase_store(&profile.id)
                                    };
                                    if let Some(credential) = credential {
                                        workspace.login_status = Some(match credential.forget() {
                                            Ok(()) => cleared.into(),
                                            Err(error) => format!(
                                                "Could not clear saved credential: {error:#}"
                                            )
                                            .into(),
                                        });
                                        cx.notify();
                                    }
                                });
                                }));
                        }
                        if managed {
                            let remove = profile.clone();
                            let target = workspace.clone();
                            menu =
                                menu.separator()
                                    .item(PopupMenuItem::new("Remove login").on_click(
                                        move |_, window, cx| {
                                            let _ = target.update(cx, |workspace, cx| {
                                                workspace.remove_ssh_login(
                                                    remove.as_ref().clone(),
                                                    window,
                                                    cx,
                                                );
                                            });
                                        },
                                    ));
                        }
                        menu
                    }),
                );
            }
        }
        row.into_any_element()
    }

    pub(crate) fn edit_connection_folder(
        &mut self,
        original: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Folder name")
                .default_value(original.clone().unwrap_or_default())
        });
        let focus = input.focus_handle(cx);
        self.connection_folder_input = Some(ConnectionFolderEditor { original, input });
        self.login_status = None;
        ui::focus_next_frame(window, focus);
        cx.notify();
    }

    pub(crate) fn delete_connection_folder(
        &mut self,
        folder: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = format!("Delete folder \"{folder}\"?");
        let choice = window.prompt(
            PromptLevel::Warning,
            &title,
            Some("Saved connections in this folder will return to their default groups."),
            &["Cancel", "Delete folder"],
            cx,
        );
        cx.spawn(async move |workspace, cx| {
            if matches!(choice.await, Ok(1)) {
                let _ = workspace.update(cx, |workspace, cx| {
                    match workspace.saved_logins.delete_folder(&folder) {
                        Ok(()) => {
                            workspace.collapsed_connection_folders.remove(&folder);
                            workspace.login_status = None;
                        }
                        Err(error) => workspace.login_status = Some(error.to_string().into()),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn connection_folder_eye(
        &self,
        name: &str,
        label: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let builtin = name == ProfileFolder::Default.label();
        let hidden = if builtin {
            self.hide_empty_default_folder
        } else {
            self.saved_logins.hides_empty_folder(name)
        };
        let action = if hidden {
            format!("Show {name} when empty")
        } else {
            format!("Hide {name} when empty")
        };
        let name = SharedString::from(name.to_owned());
        let folder_name = name.clone();
        let button = ui::button(SharedString::from(format!("empty-visibility-{name}")))
            .xsmall()
            .ghost()
            .icon(Icon::default().path(if hidden {
                "icons/eye-off.svg"
            } else {
                "icons/eye.svg"
            }))
            .when(label, |button| button.label(name))
            .tooltip(action.clone())
            .accessibility_label(action)
            .on_click(cx.listener(move |view, _, _, cx| {
                let saved = if builtin {
                    let saved =
                        view.default_folder_visibility_path
                            .as_deref()
                            .map_or(Ok(()), |path| {
                                if let Some(parent) = path.parent() {
                                    std::fs::create_dir_all(parent)?;
                                }
                                write_json(path, &!hidden)
                            });
                    if saved.is_ok() {
                        view.hide_empty_default_folder = !hidden;
                    }
                    saved
                } else {
                    view.saved_logins
                        .set_hide_empty_folder(folder_name.as_ref(), !hidden)
                };
                match saved {
                    Ok(()) => view.login_status = None,
                    Err(error) => {
                        view.login_status =
                            Some(format!("Could not save folder visibility: {error:#}").into());
                    }
                }
                cx.notify();
            }));
        let container = if builtin {
            connections_smoke::track(div(), "Default visibility", 0, cx)
        } else {
            connections_smoke::track(div(), "custom folder visibility", 0, cx)
        };
        container.child(button)
    }
}
