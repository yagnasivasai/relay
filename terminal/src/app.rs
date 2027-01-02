//! Application startup, key binding registration, and window setup.

use crate::*;

pub(super) fn startup_resolver(
    startup_profiles: Profiles,
    executable: String,
    config: Option<String>,
) -> impl Fn(Option<&str>) -> Profile {
    // Build the shared lookup only when a saved panel requests a profile.
    let indices = std::cell::OnceCell::new();
    move |id: Option<&str>| {
        let mut profile = id
            .and_then(|id| {
                let indices = indices.get_or_init(|| {
                    let mut by_id = HashMap::with_capacity(startup_profiles.profiles.len());
                    for (index, profile) in startup_profiles.profiles.iter().enumerate() {
                        by_id.entry(profile.id.clone()).or_insert(index);
                    }
                    by_id
                });
                indices
                    .get(id)
                    .map(|&index| startup_profiles.profiles[index].clone())
                    .or_else(|| kubernetes::saved_profile(id, &executable, config.as_deref()))
            })
            .unwrap_or_else(|| startup_profiles.default_profile().clone());
        profile.resolve_route(startup_profiles.profiles.iter());
        profile
    }
}

pub(crate) fn workspace_key_bindings() -> [KeyBinding; 33] {
    [
        KeyBinding::new("ctrl-enter", RunKubernetesCommand, Some("KubernetesTab")),
        KeyBinding::new("ctrl-l", FocusKubernetesCommand, Some("KubernetesTab")),
        KeyBinding::new("escape", DismissKubernetesPanel, Some("KubernetesTab")),
        KeyBinding::new("f6", FocusWorkspaceLauncher, Some("Workspace")),
        KeyBinding::new("shift-f6", FocusWorkspaceContent, Some("Workspace")),
        KeyBinding::new("ctrl-shift-y", ReadTerminalOutput, Some("Terminal")),
        KeyBinding::new("escape", DismissTerminalOutput, Some("TerminalReadout")),
        KeyBinding::new("tab", NoAction, Some("Terminal")),
        KeyBinding::new("shift-tab", NoAction, Some("Terminal")),
        KeyBinding::new("ctrl-shift-c", CopySelection, Some("Terminal")),
        KeyBinding::new("ctrl-shift-v", Paste, Some("Terminal")),
        KeyBinding::new("ctrl-=", IncreaseTerminalFontSize, Some("Terminal")),
        KeyBinding::new("ctrl-+", IncreaseTerminalFontSize, Some("Terminal")),
        KeyBinding::new("ctrl--", DecreaseTerminalFontSize, Some("Terminal")),
        KeyBinding::new("ctrl-0", ResetTerminalFontSize, Some("Terminal")),
        KeyBinding::new("ctrl-f", Find, Some("Terminal")),
        KeyBinding::new("ctrl-shift-f", Find, Some("Terminal")),
        KeyBinding::new("escape", DismissSearch, Some("TerminalSearch")),
        KeyBinding::new("escape", DismissProfiles, Some("ProfilesDialog")),
        KeyBinding::new("escape", DismissWorkspaceTool, Some("WorkspaceTool")),
        KeyBinding::new("ctrl-alt-shift-f", ToggleSftp, Some("Terminal")),
        KeyBinding::new("escape", DismissSftp, Some("SftpDrawer")),
        KeyBinding::new("ctrl-shift-q", Quit, None),
        KeyBinding::new("ctrl-shift-t", NewTab, Some("Workspace")),
        KeyBinding::new("ctrl-shift-k", OpenQuickSwitcher, Some("Workspace")),
        KeyBinding::new("ctrl-pagedown", NextWorkspaceTab, Some("Workspace")),
        KeyBinding::new("ctrl-pageup", PreviousWorkspaceTab, Some("Workspace")),
        KeyBinding::new("ctrl-shift-d", SplitRight, Some("Workspace")),
        KeyBinding::new("ctrl-alt-shift-d", SplitDown, Some("Workspace")),
        KeyBinding::new("ctrl-shift-p", ToggleProfiles, Some("Workspace")),
        KeyBinding::new("ctrl-shift-s", SaveWorkspace, Some("Workspace")),
        KeyBinding::new("ctrl-shift-w", CloseTab, Some("Workspace")),
        KeyBinding::new("ctrl-alt-shift-w", ClosePane, Some("Workspace")),
    ]
}

#[cfg(windows)]
fn attach_parent_console() {
    use std::os::windows::io::IntoRawHandle;
    use windows_sys::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
        SetStdHandle,
    };

    // SAFETY: these calls only read and update this process's console state.
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            return;
        }
        for std_handle in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            if !GetStdHandle(std_handle).is_null() {
                continue;
            }
            if let Ok(console) = std::fs::OpenOptions::new().write(true).open("CONOUT$") {
                // The handle stays open for the life of the process.
                SetStdHandle(std_handle, console.into_raw_handle());
            }
        }
    }
}

#[cfg(not(windows))]
fn attach_parent_console() {}

pub(super) fn run() {
    attach_parent_console();
    run_with_args(
        std::env::args_os().skip(1),
        #[cfg(all(test, windows))]
        None,
    );
}

#[cfg(all(test, windows))]
pub(super) fn run_mixed_workload(benchmark: crate::mixed_workload::Benchmark) {
    run_with_args(["--workspace-smoke".into()].into_iter(), Some(benchmark));
}

pub(super) fn run_with_args(
    mut args: impl Iterator<Item = std::ffi::OsString>,
    #[cfg(all(test, windows))] benchmark: Option<crate::mixed_workload::Benchmark>,
) {
    let mut smoke = false;
    let mut workspace_smoke = false;
    let mut split = false;
    let mut check_saved_logins = false;
    let mut legacy_profiles = false;
    let mut layout_path = None;
    let mut directory = None;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--smoke") => smoke = true,
            Some("--workspace-smoke") => workspace_smoke = true,
            Some("--split") => split = true,
            Some("--check-saved-logins") => check_saved_logins = true,
            Some("--profiles") => legacy_profiles = true,
            Some("--workspace") => layout_path = args.next().map(PathBuf::from),
            Some("--directory") => {
                directory = args.next().map(PathBuf::from);
                if !directory.as_deref().is_some_and(std::path::Path::is_dir) {
                    eprintln!("--directory requires an existing directory");
                    std::process::exit(2);
                }
            }
            _ => {}
        }
    }
    if smoke || workspace_smoke || directory.is_some() {
        layout_path = None;
    }
    if !smoke
        && !workspace_smoke
        && !check_saved_logins
        && let Err(error) = crate::settings::explorer::apply_default()
    {
        eprintln!("Could not register Open with Relay: {error}");
    }
    let migration = if smoke || workspace_smoke {
        Ok(())
    } else {
        storage::migrate()
    };
    if check_saved_logins {
        match migration
            .map_err(Into::into)
            .and_then(|()| SavedLogins::load())
        {
            Ok(logins) => println!("Loaded {} saved SSH profiles", logins.profiles.len()),
            Err(error) => {
                eprintln!("Saved SSH logins: {error:#}");
                std::process::exit(1);
            }
        }
        return;
    }
    let (kubernetes_custom_presets, kubernetes_preset_path) = if smoke || workspace_smoke {
        (Vec::new(), None)
    } else {
        let loaded = preference_path(kubernetes::CUSTOM_PRESETS_PREFERENCE)
            .and_then(|path| read_json(&path).map(|presets| (presets, Some(path))));
        loaded.unwrap_or_else(|error| {
            eprintln!("Could not read custom Kubernetes presets: {error}");
            (Vec::new(), None)
        })
    };
    let kubernetes_view_path = if smoke || workspace_smoke {
        None
    } else {
        preference_path("kubernetes-view.json")
            .inspect_err(|error| eprintln!("Kubernetes view settings unavailable: {error}"))
            .ok()
    };
    let kubernetes_view: KubernetesView = kubernetes_view_path
        .as_deref()
        .map(read_json)
        .transpose()
        .unwrap_or_else(|error| {
            eprintln!("Could not read Kubernetes view settings: {error}");
            None
        })
        .unwrap_or_default();
    let kubeconfig_files: Vec<String> = if smoke || workspace_smoke {
        Vec::new()
    } else {
        preference_path(kubernetes::KUBECONFIG_PREFERENCE)
            .and_then(|path| read_json(&path))
            .unwrap_or_else(|error| {
                eprintln!("Could not read kubeconfig file preference: {error}");
                Vec::new()
            })
    };
    let (kubeconfig_files, kubeconfig) = match kubernetes::join_kubeconfigs(&kubeconfig_files) {
        Ok(joined) => (kubeconfig_files, joined),
        Err(error) => {
            eprintln!("Ignoring the saved kubeconfig files: {error:#}");
            (Vec::new(), None)
        }
    };
    let kubectl_executable = (!smoke && !workspace_smoke)
        .then(|| {
            preference_path(kubernetes::EXECUTABLE_PREFERENCE)
                .and_then(|path| read_json(&path))
                .unwrap_or_else(|error| {
                    eprintln!("Could not read kubectl executable preference: {error}");
                    String::new()
                })
        })
        .filter(|path| !path.is_empty())
        .unwrap_or_else(|| kubernetes::DEFAULT_EXECUTABLE.into());
    let profiles = Profiles::default();
    let config_status = legacy_profiles.then(|| {
        "The --profiles option was removed. Use Settings > Connections to manage logins.".into()
    });

    let (saved_logins, login_status, logins_writable) = if smoke || workspace_smoke {
        (SavedLogins::default(), None, false)
    } else {
        match migration
            .map_err(Into::into)
            .and_then(|()| SavedLogins::load())
        {
            Ok(logins) => (logins, None, true),
            Err(error) => (
                SavedLogins::default(),
                Some(format!("Saved SSH logins: {error:#}").into()),
                false,
            ),
        }
    };
    let profile_workspace = if smoke || workspace_smoke {
        None
    } else {
        storage::directory()
            .ok()
            .map(|dir| dir.join(settings::scrollback::WORKSPACE_FILE))
    };
    // Explicit launches and diagnostics must never replace the last normal window.
    let last_workspace =
        if !logins_writable || split || directory.is_some() || layout_path.is_some() {
            None
        } else {
            profile_workspace.clone()
        };
    #[cfg(all(test, windows))]
    let last_workspace = if workspace_smoke {
        crate::workspace_tests::restart_path()
    } else {
        last_workspace
    };
    let scrollback_settings = settings::scrollback::ScrollbackSettings::load(
        last_workspace.clone().or(profile_workspace),
    );
    let startup_profile_path = if smoke || workspace_smoke {
        None
    } else {
        preference_path("startup-profile.json").ok()
    };
    let startup_profile_id = startup_profile_path.as_deref().and_then(|path| {
        read_json(path).unwrap_or_else(|error| {
            eprintln!("Could not load startup profile: {error:#}");
            None
        })
    });
    let recent_profiles_path = if smoke || workspace_smoke {
        None
    } else {
        preference_path("recent-profiles.json").ok()
    };
    let recent_profiles = recent_profiles_path
        .as_deref()
        .and_then(|path| read_json(path).ok())
        .unwrap_or_default();
    let sidebar_smoke_path = workspace_smoke
        .then(|| std::env::var_os(settings_sidebar_smoke::PATH_ENV).map(PathBuf::from))
        .flatten();
    let sidebar_smoke = sidebar_smoke_path.is_some();
    let settings_sidebar_width_path = if sidebar_smoke {
        sidebar_smoke_path
    } else if smoke || workspace_smoke {
        None
    } else {
        preference_path(preferences::SETTINGS_SIDEBAR_PREFERENCE).ok()
    };
    let settings_sidebar_width =
        preferences::load_settings_sidebar_width(settings_sidebar_width_path.as_deref());
    let default_folder_visibility_path = if smoke || workspace_smoke {
        None
    } else {
        preference_path("hide-empty-default-folder.json").ok()
    };
    let hide_empty_default_folder = default_folder_visibility_path
        .as_deref()
        .is_some_and(load_default_folder_visibility);
    gpui_kit::application()
        .with_assets(appearance::Assets)
        .run(move |cx| {
            gpui_component::init(cx);
            cx.set_global(scrollback_settings);
            if smoke || workspace_smoke {
                crate::settings::tab::smoke_features(cx);
            } else {
                crate::settings::tab::load_features(cx);
                match preference_path(crate::preferences::COMPACT_MODE_PREFERENCE)
                    .and_then(|path| read_json::<Option<bool>>(&path))
                {
                    Ok(Some(enabled)) => cx.set_global(crate::ui::Density::from_compact(enabled)),
                    Ok(None) => {}
                    Err(error) => eprintln!("Could not load compact mode preference: {error}"),
                }
                match preference_path(crate::preferences::MOTION_PREFERENCE)
                    .and_then(|path| read_json::<Option<bool>>(&path))
                {
                    Ok(Some(reduce)) => cx.set_reduce_motion(reduce),
                    Ok(None) => {}
                    Err(error) => eprintln!("Could not load motion preference: {error}"),
                }
            }
            sftp_menu::init(cx);
            let terminal_theme = if smoke || workspace_smoke {
                appearance::TerminalTheme::default()
            } else {
                preference_path(preferences::TERMINAL_THEME_PREFERENCE)
                    .and_then(|path| read_json(&path))
                    .unwrap_or_else(|error| {
                        eprintln!("Could not load terminal theme: {error}");
                        appearance::TerminalTheme::default()
                    })
            };
            appearance::apply_theme(terminal_theme, cx);
            let tab_motion = if smoke || workspace_smoke {
                settings::tab_motion::TabMotionSettings::default()
            } else {
                settings::tab_motion::TabMotionSettings::load().unwrap_or_else(|error| {
                    eprintln!("Could not load tab animation settings: {error}");
                    settings::tab_motion::TabMotionSettings::default()
                })
            };
            let tab_animation = tab_motion.effect.unwrap_or_else(|| {
                if smoke || workspace_smoke {
                    return appearance::TabAnimation::default();
                }
                preference_path(preferences::TAB_ANIMATION_PREFERENCE)
                    .and_then(|path| read_json(&path))
                    .unwrap_or_else(|error| {
                        eprintln!("Could not load tab animation preference: {error}");
                        appearance::TabAnimation::default()
                    })
            });
            cx.set_global(tab_animation);
            cx.set_global(tab_motion);
            if !smoke && !workspace_smoke {
                terminal_view::commands::load_snippets(cx);
                command_history::init(cx);
            }
            let terminal_font = if smoke || workspace_smoke {
                terminal_font::TerminalFont::default()
            } else {
                preference_path("terminal-font.json")
                    .and_then(|path| read_json(&path))
                    .unwrap_or_else(|error| {
                        eprintln!("Could not load terminal font preference: {error}");
                        terminal_font::TerminalFont::default()
                    })
            };
            let font_size = if smoke || workspace_smoke {
                terminal_font::DEFAULT_FONT_SIZE
            } else {
                preference_path("terminal-font-size.json")
                    .and_then(|path| read_json::<Option<u16>>(&path))
                    .unwrap_or_else(|error| {
                        eprintln!("Could not load terminal font size: {error}");
                        None
                    })
                    .unwrap_or(terminal_font::DEFAULT_FONT_SIZE)
            };
            let typography = terminal_font::TerminalTypography::register_fonts(cx)
                .and_then(|()| {
                    terminal_font::TerminalTypography::measure(terminal_font, font_size, cx)
                })
                .unwrap_or_else(|error| {
                    eprintln!("Could not initialize terminal fonts: {error}");
                    terminal_font::TerminalTypography::default()
                });
            let layout = if smoke || workspace_smoke {
                terminal_font::TerminalLayout::default()
            } else {
                terminal_font::TerminalLayout::load().unwrap_or_else(|error| {
                    eprintln!("Could not load terminal layout: {error}");
                    terminal_font::TerminalLayout::default()
                })
            };
            cx.set_global(typography.with_layout(layout));
            let ssh_settings = if smoke || workspace_smoke {
                crate::settings::tab::SshPreferences::default()
            } else {
                crate::settings::tab::SshPreferences::load().unwrap_or_else(|error| {
                    eprintln!("Could not load SSH preferences: {error}");
                    Default::default()
                })
            };
            cx.set_global(ssh_settings);
            cx.bind_keys(workspace_key_bindings());
            cx.on_action(|_: &Quit, cx| cx.quit());
            if workspace_smoke {
                #[cfg(all(test, windows))]
                let run_watchdog = benchmark.is_none();
                #[cfg(not(all(test, windows)))]
                let run_watchdog = true;
                if run_watchdog {
                    workspace_smoke::start_watchdog(cx);
                }
            } else if smoke {
                let timeout = cx
                    .background_executor()
                    .timer(std::time::Duration::from_secs(12));
                cx.spawn(async move |cx| {
                    timeout.await;
                    eprintln!("GPUI smoke check timed out");
                    cx.update(|cx| cx.quit());
                })
                .detach();
            }
            let mut options = WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("Relay".into()),
                    ..TitleBar::title_bar_options()
                }),
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1070.), px(700.)),
                    cx,
                ))),
                window_min_size: Some(size(px(490.), px(300.))),
                ..TitleBar::window_options()
            };
            if workspace_smoke {
                // The fixture drives frame-by-frame input even when another window has focus.
                options.inactive_frame_interval = None;
                options.low_power_frame_interval = None;
            }
            // Kit wraps the workspace in gpui-base's Root, shared by the components.
            let restore_scrollback = last_workspace.is_some() && cx.global::<settings::scrollback::ScrollbackSettings>().enabled();
            gpui_kit::open_window(options, cx, move |window, cx| {
                #[cfg(windows)]
                if smoke || workspace_smoke {
                    match window.gpu_specs() {
                        Some(gpu) => println!(
                            "GPUI Direct3D 11 adapter: {} (software emulation: {})",
                            gpu.device_name, gpu.is_software_emulated,
                        ),
                        None => println!("GPUI did not report Direct3D 11 adapter information"),
                    }
                }
                #[cfg(windows)]
                if let Err(error) = explorer_drop::install(window, cx) {
                    eprintln!("Could not register native Explorer drops: {error:#}");
                }
                let mut startup_profiles = profiles.clone();
                startup_profiles
                    .profiles
                    .extend(saved_logins.profiles.iter().cloned());
                startup_profiles
                    .profiles
                    .extend(quick_shells().iter().cloned());
                let resolve = Rc::new(startup_resolver(
                    startup_profiles,
                    kubectl_executable.clone(),
                    kubeconfig.clone(),
                ));
                register_panel(cx, terminal_view::PANEL_NAME, move |context, window, cx| {
                    let (profile, restored) = match context.info() {
                        PanelInfo::Panel(value) => {
                            let mut profile =
                                resolve(terminal_view::local_directory::panel_profile(value));
                            terminal_view::local_directory::restore_working_directory(&mut profile, value);
                            let remote_directory = if matches!(&profile.transport, Transport::Ssh(ssh) if ssh.login_script.is_empty()) {
                                value.get("remote_cwd").and_then(serde_json::Value::as_str)
                                    .filter(|directory| terminal_core::ssh::is_posix_working_directory(directory))
                                    .map(str::to_owned)
                            } else {
                                None
                            };
                            let scrollback = (restore_scrollback
                                && profile.scrollback != 0
                                && matches!(&profile.transport, Transport::Local { .. } | Transport::Ssh(_)))
                                .then(|| value.get("scrollback").and_then(serde_json::Value::as_str))
                                .flatten()
                                .filter(|text| text.len() <= terminal_core::MAX_SAVED_SCROLLBACK_BYTES)
                                .map(std::sync::Arc::from);
                            (profile, terminal_view::RestoredPane { remote_directory, scrollback })
                        }
                        _ => (resolve(None), terminal_view::RestoredPane::default()),
                    };
                    panel_handle(cx.new(|cx| TerminalView::new_with_state(profile, false, restored, window, cx)))
                });
                let connection_search =
                    cx.new(|cx| InputState::new(window, cx).placeholder("Search connections"));
                let workspace = cx.new(|cx| Workspace {
                    broadcast: None,
                    forwards: None,
                    kube_forwards: None,
                    tool_returns: HashMap::new(),
                    kubectl_executable,
                    kubeconfig_files,
                    kubeconfig,
                    kubernetes_selected: HashSet::new(),
                    kubernetes_input: None,
                    kubernetes_explorer: None,
                    kubernetes_explorer_open: false,
                    kube_logs: None,
                    kubernetes_invalid: false,
                    kubernetes_suggestion: None,
                    _kubernetes_command_keys: None,
                    kubernetes_filter: None,
                    kubernetes_sidebar_width: px(260.),
                    kubernetes_view,
                    kube_refresh: None,
                    kubernetes_view_path,
                    kubernetes_column_widths: HashMap::new(),
                    kubernetes_column_bounds: Rc::default(),
                    kubernetes_custom_presets,
                    kubernetes_preset_path,
                    kubernetes_run: None,
                    kubernetes_collapsed_contexts: HashSet::new(),
                    kubernetes_task: None,
                    kubernetes_history: Vec::new(),
                    kubernetes_contexts: None,
                    kubernetes_load: None,
                    kubernetes_focus: cx.focus_handle(),
                    tabs: Vec::new(),
                    active: 0,
                    tab_scroll: ScrollHandle::new(),
                    pinned_tab_scroll: ScrollHandle::new(),
                    tab_hover: Default::default(),
                    tab_reorder: None,
                    new_tab_ripple: None,
                    tab_viewport_width: None,
                    profiles,
                    startup_profile_id,
                    startup_profile_path,
                    recent_profiles,
                    recent_profiles_path,
                    config_status,
                    profiles_open: false,
                    connection_drawer_width: None,
                    connection_list_width: px(286.),
                    settings_sidebar_width,
                    settings_sidebar_width_path,
                    connection_search: connection_search.clone(),
                    selected_connection: None,
                    connection_details_open: false,
                    connection_selection_task: None,
                    hidden_connection_folders_open: false,
                    hide_empty_default_folder,
                    default_folder_visibility_path,
                    collapsed_connection_folders: HashSet::new(),
                    connection_folder_input: None,
                    profiles_focus: cx.focus_handle(),
                    launcher_focus: cx.focus_handle(),
                    _profiles_keys: None,
                    profiles_advanced_focus: cx.focus_handle().tab_stop(true),
                    profiles_folder_focus: cx.focus_handle().tab_stop(true),
                    profiles_save_focus: cx.focus_handle().tab_stop(true),
                    profiles_cancel_focus: cx.focus_handle().tab_stop(true),
                    saved_logins,
                    login_editor: None,
                    login_status,
                    import_notice: None,
                    import_generation: 0,
                    _import_notice_timer: None,
                    logins_writable,
                    layout_path: layout_path.clone(),
                    layout_status: None,
                    saving: false,
                });
                workspace.update(cx, |workspace, cx| {
                    let path = layout_path
                        .as_deref()
                        .filter(|_| !split)
                        .or(last_workspace.as_deref());
                    let restored =
                        path.is_some_and(|path| match workspace.restore_file(path, window, cx) {
                            Ok(restored) => restored,
                            Err(error) => {
                                workspace.layout_status =
                                    Some(format!("Workspace: {error:#}").into());
                                false
                            }
                        });
                    // Preserve a damaged workspace instead of saving the fallback shell over it.
                    if let Some(path) = last_workspace
                        && workspace.layout_status.is_none()
                    {
                        cx.on_release(move |workspace, cx| {
                            // Complete the atomic replacement before the last window exits.
                            if let Err(error) = settings::scrollback::save_workspace(&path, workspace, cx) {
                                eprintln!("Could not save the last workspace: {error:#}");
                            }
                        })
                        .detach();
                    }
                    if !restored {
                        let mut profile = if let Some(directory) = directory {
                            let mut profile = workspace.profiles.default_profile().clone();
                            // cmd.exe falls back to the Windows directory for UNC paths.
                            if cfg!(windows)
                                && directory.as_os_str().to_string_lossy().starts_with(r"\\")
                            {
                                profile.transport = Transport::Local {
                                    command: "powershell.exe".into(),
                                    args: vec!["-NoProfile".into()],
                                };
                            }
                            profile.cwd = Some(directory);
                            profile
                        } else {
                            workspace.default_launch_profile()
                        };
                        if workspace_smoke {
                            // Use a short cmd prompt independent of the runner's PROMPT and cwd.
                            profile.env.insert("PROMPT".into(), "$G".into());
                        }
                        #[cfg(all(test, windows))]
                        if let Some(benchmark) = &benchmark {
                            benchmark.configure_profile(&mut profile);
                        }
                        let split_profile =
                            (split && !smoke && !workspace_smoke).then(|| profile.clone());
                        workspace.new_tab(profile, smoke, window, cx);
                        workspace.new_tab_ripple = None;
                        if let Some(profile) = split_profile {
                            workspace.open(profile, Some(Placement::Right), window, cx);
                        }
                    }
                });
                workspace.update(cx, |_, cx| {
                    ui::notify_on_input_change(&connection_search, cx);
                });
                #[cfg(all(test, windows))]
                if let Some(benchmark) = benchmark {
                    benchmark.start(workspace.clone(), window, cx);
                    return workspace;
                }
                #[cfg(all(test, windows))]
                if workspace_smoke && crate::workspace_tests::restart_path().is_some() {
                    crate::workspace_tests::close_after_check(&workspace, window);
                    return workspace;
                }
                if sidebar_smoke {
                    settings_sidebar_smoke::run(workspace.clone(), window, cx);
                } else if workspace_smoke {
                    workspace_smoke::run(workspace.clone(), window);
                }
                workspace
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
