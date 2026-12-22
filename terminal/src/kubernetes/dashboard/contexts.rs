//! Dashboard tab setup, kubeconfig selection, and context discovery.

use crate::*;

impl Workspace {
    pub(crate) fn open_kubernetes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| matches!(tab, WorkspaceTab::Kubernetes(_)))
        {
            self.select_tab(index, window, cx);
            return;
        }
        let tab = self.kubernetes_tab(window, cx);
        self.tabs.push(tab);
        self.new_tab_ripple = appearance::TabAnimation::motion_allowed(cx).then(Instant::now);
        self.select_tab(self.tabs.len() - 1, window, cx);
        self.load_kubernetes_contexts(cx);
    }

    pub(crate) fn kubernetes_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> WorkspaceTab {
        if self.kubernetes_filter.is_none() {
            let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter clusters"));
            cx.subscribe(&filter, |_, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            })
            .detach();
            self.kubernetes_filter = Some(filter);
        }
        let input = self.kubernetes_input.get_or_insert_with(|| {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Type a read-only command, then press Enter")
            });
            cx.subscribe(&input, |workspace, input, event, cx| {
                if matches!(event, InputEvent::Change) {
                    let value = input.read(cx).value();
                    workspace.kubernetes_suggestion = kubernetes::command_suggestion(&value);
                    workspace.kubernetes_invalid = workspace.kubernetes_suggestion.is_some()
                        || (!value.trim().is_empty() && kubernetes::custom_plan(&value).is_err());
                    cx.notify();
                } else if matches!(
                    event,
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    }
                ) {
                    workspace.run_kubernetes_command(cx);
                }
            })
            .detach();
            let focus = input.focus_handle(cx);
            let command = input.downgrade();
            let target = window.window_handle();
            self._kubernetes_command_keys =
                Some(cx.intercept_keystrokes(move |event, window, cx| {
                    let mods = event.keystroke.modifiers;
                    if window.window_handle() == target
                        && event.keystroke.key == "tab"
                        && !mods.control
                        && !mods.alt
                        && !mods.platform
                        && !mods.shift
                        && focus.is_focused(window)
                        && let Some(command) = command.upgrade()
                        && let Some(suggestion) =
                            kubernetes::command_suggestion(&command.read(cx).value())
                    {
                        command.update(cx, |input, cx| input.set_value(suggestion, window, cx));
                        cx.stop_propagation();
                    }
                }));
            input
        });
        WorkspaceTab::Kubernetes(input.entity_id())
    }

    pub(crate) fn load_kubernetes_contexts(&mut self, cx: &mut Context<Self>) {
        self.kubernetes_contexts = None;
        let executable = self.kubectl_executable.clone();
        let kubeconfig = self.kubeconfig.clone();
        let load = cx
            .background_executor()
            .spawn(async move { kubernetes::contexts(&executable, kubeconfig.as_deref()) });
        self.kubernetes_load = Some(cx.spawn(async move |workspace, cx| {
            let result = load.await;
            let _ = workspace.update(cx, |workspace, cx| {
                if let Ok(contexts) = &result {
                    workspace
                        .kubernetes_selected
                        .retain(|context| contexts.contains(context));
                }
                workspace.kubernetes_contexts = Some(result);
                workspace.kubernetes_load = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(crate) fn choose_kubectl(&mut self, window: &Window, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose your kubectl executable".into()),
        });
        cx.spawn_in(window, async move |workspace, cx| {
            let result = async {
                let Some(path) = selection.await??.and_then(|paths| paths.into_iter().next()) else {
                    return Ok(None);
                };
                if !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe")) {
                    anyhow::bail!("Choose the kubectl .exe file.");
                }
                let executable = path.into_os_string().into_string()
                    .map_err(|_| anyhow::anyhow!("The executable path could not be read as Unicode."))?;
                Ok::<_, anyhow::Error>(Some(executable))
            }.await;
            let _ = cx.update(|window, cx| workspace.update(cx, |workspace, cx| {
                let result = match result {
                    Ok(Some(executable)) => {
                        let saved = preference_path(kubernetes::EXECUTABLE_PREFERENCE)
                            .and_then(|path| write_json(&path, &executable));
                        workspace.kubectl_executable = executable;
                        workspace.stop_kubernetes_checks(cx);
                        workspace.kubernetes_run = None;
                        workspace.kubernetes_history.clear();
                        workspace.kubernetes_selected.clear();
                        if workspace.kubernetes_load.is_some() || workspace.kubernetes_contexts.is_some() {
                            workspace.load_kubernetes_contexts(cx);
                        }
                        saved.map_err(|error| anyhow::anyhow!("Using the selected executable for this session. Could not save its path: {error}"))
                    }
                    Ok(None) => return,
                    Err(error) => Err(error),
                };
                if let Err(error) = result {
                    drop(window.prompt(PromptLevel::Warning, "Kubernetes executable", Some(&error.to_string()), &["OK"], cx));
                }
            }));
        }).detach();
    }

    pub(crate) fn set_kubeconfig_files(
        &mut self,
        files: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let kubeconfig = match kubernetes::join_kubeconfigs(&files) {
            Ok(kubeconfig) => kubeconfig,
            Err(error) => {
                drop(window.prompt(
                    PromptLevel::Warning,
                    "Kubeconfig files",
                    Some(&format!("{error:#}")),
                    &["OK"],
                    cx,
                ));
                return;
            }
        };
        let saved = preference_path(kubernetes::KUBECONFIG_PREFERENCE)
            .and_then(|path| write_json(&path, &files));
        self.kubeconfig_files = files;
        self.kubeconfig = kubeconfig;
        self.stop_kubernetes_checks(cx);
        self.kube_logs = None;
        self.kubernetes_run = None;
        self.kubernetes_history.clear();
        self.kubernetes_selected.clear();
        self.load_kubernetes_contexts(cx);
        if let Err(error) = saved {
            drop(window.prompt(
                PromptLevel::Warning,
                "Kubeconfig files",
                Some(&format!(
                    "Using these files for this session. Could not save the list: {error}"
                )),
                &["OK"],
                cx,
            ));
        }
    }

    pub(crate) fn add_kubeconfig_files(&mut self, window: &Window, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Choose kubeconfig files to add".into()),
        });
        cx.spawn_in(window, async move |workspace, cx| {
            let chosen = match selection.await {
                Ok(Ok(Some(paths))) => paths,
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(error)) => {
                    let _ = cx.update(|window, cx| {
                        drop(window.prompt(
                            PromptLevel::Warning,
                            "Kubeconfig files",
                            Some(&format!("Could not read the selection: {error}")),
                            &["OK"],
                            cx,
                        ));
                    });
                    return;
                }
            };
            let _ = cx.update(|window, cx| {
                let _ = workspace.update(cx, |workspace, cx| {
                    let mut files = workspace.kubeconfig_files.clone();
                    for path in chosen {
                        let Ok(path) = path.into_os_string().into_string() else {
                            continue;
                        };
                        if !files.contains(&path) {
                            files.push(path);
                        }
                    }
                    workspace.set_kubeconfig_files(files, window, cx);
                });
            });
        })
        .detach();
    }
}
