//! Saved custom Kubernetes preset editing and menus.

use crate::*;

impl Workspace {
    fn run_custom_kubernetes_preset(
        &mut self,
        plan: anyhow::Result<kubernetes::RunPlan>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let plan = match plan {
            Ok(plan) => plan,
            Err(error) => {
                drop(window.prompt(
                    PromptLevel::Warning,
                    "Check the kubectl command",
                    Some(&error.to_string()),
                    &["OK"],
                    cx,
                ));
                return;
            }
        };
        self.run_kubernetes(plan, self.kubernetes_targets(), cx);
    }

    fn save_kubernetes_presets(
        &mut self,
        presets: Vec<kubernetes::CustomPreset>,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let path = self
            .kubernetes_preset_path
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("The custom preset settings are unavailable."))?;
        write_json(path, &presets)?;
        self.kubernetes_custom_presets = presets;
        cx.notify();
        Ok(())
    }

    fn edit_kubernetes_preset(
        &mut self,
        preset: Option<kubernetes::CustomPreset>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = if preset.is_some() {
            "Edit custom preset"
        } else {
            "New custom preset"
        };
        let original = preset.as_ref().map(|preset| preset.name.clone());
        let initial_command = preset.map_or_else(
            || {
                self.kubernetes_input
                    .as_ref()
                    .map_or_else(String::new, |input| input.read(cx).value().to_string())
            },
            |preset| preset.command,
        );
        let name = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("Preset name");
            if let Some(original) = &original {
                input.set_value(original.clone(), window, cx);
            }
            input
        });
        let command = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("get pods -A");
            input.set_value(initial_command, window, cx);
            input
        });
        let error = Rc::new(RefCell::new(None::<SharedString>));
        let initial_focus = Cell::new(true);
        let workspace = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, window, cx| {
            if initial_focus.replace(false) {
                name.focus_handle(cx).focus(window, cx);
            }
            let (name_field, command_field) = (name.clone(), command.clone());
            let (workspace, original, save_error) =
                (workspace.clone(), original.clone(), error.clone());
            dialog
                .title(title)
                .description("Save a read-only kubectl command for reuse across selected clusters.")
                .child(Input::new(&name).aria_label("Preset name"))
                .child(Input::new(&command).aria_label("Read-only kubectl command"))
                .children(
                    error.borrow().clone().map(|message| {
                        div().text_sm().text_color(cx.theme().danger).child(message)
                    }),
                )
                .show_cancel(true)
                .ok_text("Save preset")
                .on_ok(move |_, window, cx| {
                    let name = name_field.read(cx).value().trim().to_owned();
                    let command = command_field.read(cx).value().trim().to_owned();
                    let result = workspace
                        .update(cx, |workspace, cx| {
                            anyhow::ensure!(
                                !name.is_empty() && !name.chars().any(char::is_control),
                                "Enter a preset name."
                            );
                            let mut presets = workspace.kubernetes_custom_presets.clone();
                            anyhow::ensure!(
                                !presets.iter().any(|preset| {
                                    Some(&preset.name) != original.as_ref()
                                        && preset.name.eq_ignore_ascii_case(&name)
                                }),
                                "A custom preset already uses that name."
                            );
                            let preset = kubernetes::CustomPreset { name, command };
                            preset.plan()?;
                            if let Some(original) = &original {
                                let existing = presets
                                    .iter_mut()
                                    .find(|preset| &preset.name == original)
                                    .ok_or_else(|| anyhow::anyhow!("This preset was removed."))?;
                                *existing = preset;
                            } else {
                                presets.push(preset);
                            }
                            workspace.save_kubernetes_presets(presets, cx)
                        })
                        .and_then(|result| result);
                    if let Err(error) = result {
                        *save_error.borrow_mut() = Some(error.to_string().into());
                        window.refresh();
                        return false;
                    }
                    true
                })
        });
    }

    fn remove_kubernetes_preset(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let choice = window.prompt(
            PromptLevel::Warning,
            &format!("Remove the custom preset {name}?"),
            None,
            &["Cancel", "Remove"],
            cx,
        );
        cx.spawn_in(window, async move |workspace, cx| {
            if !matches!(choice.await, Ok(1)) {
                return;
            }
            let _ = cx.update(|window, cx| {
                let _ = workspace.update(cx, |workspace, cx| {
                    let mut presets = workspace.kubernetes_custom_presets.clone();
                    presets.retain(|preset| preset.name != name);
                    if let Err(error) = workspace.save_kubernetes_presets(presets, cx) {
                        drop(window.prompt(
                            PromptLevel::Warning,
                            "Could not remove preset",
                            Some(&error.to_string()),
                            &["OK"],
                            cx,
                        ));
                    }
                });
            });
        })
        .detach();
    }

    pub(crate) fn custom_kubernetes_menu(
        menu: PopupMenu,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
        workspace: WeakEntity<Self>,
        presets: Vec<kubernetes::CustomPreset>,
        can_run: bool,
    ) -> PopupMenu {
        menu.submenu("Custom presets", window, cx, move |mut menu, window, cx| {
            let add = workspace.clone();
            menu = menu.item(
                PopupMenuItem::new("New preset…").on_click(move |_, window, cx| {
                    let _ = add.update(cx, |workspace, cx| {
                        workspace.edit_kubernetes_preset(None, window, cx)
                    });
                }),
            );
            if presets.is_empty() {
                return menu;
            }
            menu = menu.separator();
            for preset in &presets {
                let (workspace, preset) = (workspace.clone(), preset.clone());
                menu = menu.item(
                    PopupMenuItem::new(preset.name.clone())
                        .disabled(!can_run)
                        .on_click(move |_, window, cx| {
                            let _ = workspace.update(cx, |workspace, cx| {
                                workspace.run_custom_kubernetes_preset(preset.plan(), window, cx);
                            });
                        }),
                );
            }
            menu = menu.separator();
            for (label, remove) in [("Edit preset", false), ("Remove preset", true)] {
                let (workspace, presets) = (workspace.clone(), presets.clone());
                menu = menu.submenu(label, window, cx, move |mut menu, _, _| {
                    for preset in &presets {
                        let (workspace, preset) = (workspace.clone(), preset.clone());
                        menu = menu.item(PopupMenuItem::new(preset.name.clone()).on_click(
                            move |_, window, cx| {
                                let _ = workspace.update(cx, |workspace, cx| {
                                    if remove {
                                        workspace.remove_kubernetes_preset(
                                            preset.name.clone(),
                                            window,
                                            cx,
                                        );
                                    } else {
                                        workspace.edit_kubernetes_preset(
                                            Some(preset.clone()),
                                            window,
                                            cx,
                                        );
                                    }
                                });
                            },
                        ));
                    }
                    menu.scrollable(true)
                });
            }
            menu.scrollable(true)
        })
    }
}
