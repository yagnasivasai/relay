use super::*;

#[derive(Default)]
pub(crate) struct TabFireProbe {
    painted: Cell<bool>,
    animated_phase: Cell<Option<f32>>,
    advanced: Cell<bool>,
}

impl Global for TabFireProbe {}

impl TabFireProbe {
    pub(crate) fn record(&self, phase: f32, animated: bool) {
        self.painted.set(true);
        if animated
            && let Some(previous) = self.animated_phase.replace(Some(phase))
            && (previous - phase).abs() > 0.001
        {
            self.advanced.set(true);
        }
    }
}

pub(super) fn run(test_workspace: Entity<Workspace>, window: &mut Window) {
    window.on_next_frame(move |window, cx| {
                        let outcome = test_workspace.update(cx, |workspace, cx| {
                            workspace_smoke_test(workspace, window, cx)
                        });
                        if let Err(error) = outcome {
                            eprintln!("GPUI workspace smoke test: {error}");
                            cx.quit();
                            return;
                        }
                        let (first, second) = test_workspace.update(cx, |workspace, cx| {
                            let mut profile = workspace.profiles.default_profile().clone();
                            profile.name = "Overflow fixture".into();
                            for _ in 0..10 {
                                workspace.open(profile.clone(), None, window, cx);
                            }
                            if !workspace.profiles_open {
                                workspace.toggle_profiles(window, cx);
                            }
                            let editor = LoginEditor::new_ec2(window, cx);
                            let first = editor.fields[0].focus_handle(cx);
                            let second = editor.fields[1].focus_handle(cx);
                            workspace.login_editor = Some(editor);
                            (first, second)
                        });
                        window.on_next_frame(move |window, cx| {
                            let workspace = test_workspace.read(cx);
                            let scroll = &workspace.tab_scroll;
                            let visible = scroll.bounds_for_item(workspace.active).is_some_and(|tab| {
                                let viewport = scroll.bounds();
                                let offset = scroll.offset().x;
                                tab.left() + offset >= viewport.left() - px(1.)
                                    && tab.right() + offset <= viewport.right() + px(1.)
                                    && offset < px(0.)
                            });
                            if !visible {
                                eprintln!("GPUI tab overflow smoke failed: the active tab was clipped");
                                cx.quit();
                                return;
                            }
                            println!("GPUI tab overflow smoke passed: active tab fully visible");
                            first.focus(window, cx);
                            let key = |key| PlatformInput::KeyDown(KeyDownEvent {
                                keystroke: Keystroke::parse(key).expect("smoke keystroke"),
                                is_held: false,
                                prefer_character_input: false,
                            });
                            window.dispatch_event(key("tab"), cx);
                            let tab_moved = second.is_focused(window);
                            window.dispatch_event(key("shift-tab"), cx);
                            let returned = first.is_focused(window);
                            window.dispatch_event(key("escape"), cx);
                            if tab_moved && returned && !test_workspace.read(cx).profiles_open {
                                println!("GPUI workspace tabs, splits, and layout round-trip passed");
                                println!("GPUI profile modal Tab, Shift+Tab, and Esc passed");
                            } else {
                                eprintln!("GPUI profile modal focus smoke failed (Tab moved: {tab_moved}, Shift+Tab returned: {returned}, Esc closed: {})", !test_workspace.read(cx).profiles_open);
                                cx.quit();
                                return;
                            }
                            let narrow = px(620.);
                            window.resize(size(narrow, px(440.)));
                            wait_for_tab_layout(test_workspace.clone(), window, narrow, 30, move |passed, window, cx| {
                                if !passed {
                                    eprintln!("GPUI narrow workspace smoke failed");
                                    cx.quit();
                                    return;
                                }
                                let wide = window.display(cx).map_or(px(1190.), |display| {
                                    px(1190.).min(display.visible_bounds().size.width - px(48.))
                                });
                                if wide <= narrow {
                                    eprintln!("GPUI display is too narrow for the wide workspace smoke check");
                                    cx.quit();
                                    return;
                                }
                                test_workspace.update(cx, |workspace, cx| workspace.select_tab(0, window, cx));
                                window.resize(size(wide, px(650.)));
                                wait_for_tab_layout(test_workspace.clone(), window, wide, 30, move |passed, window, cx| {
                                    if !passed {
                                        eprintln!("GPUI wide workspace smoke failed");
                                        cx.quit();
                                        return;
                                    }
                                    test_workspace.update(cx, |workspace, cx| {
                                        let tab = workspace.kubernetes_tab(window, cx);
                                        workspace.tabs.push(tab);
                                        workspace.select_tab(workspace.tabs.len() - 1, window, cx);
                                        workspace.kubernetes_load = None;
                                        workspace.kubernetes_contexts = Some(Ok(vec!["fixture".into()]));
                                        workspace.kubernetes_selected.insert("fixture".into());
                                        workspace.kubernetes_run = Some(KubernetesRun {
                                            plan: kubernetes::RunPlan::Preset(kubernetes::Preset::Pods),
                                            active: 0,
                                            started: Instant::now(),
                                            elapsed: Some(Duration::from_millis(100)),
                                            log: None,
                                            rows: vec![KubernetesRunRow {
                                                context: "fixture".into(),
                                                checks: Some(vec![kubernetes::CheckResult {
                                                    index: 0,
                                                    label: "Pod issues",
                                                    command: "kubectl get pods -A -o json".into(),
                                                    summary: "1/1 pods need attention".into(),
                                                    output: "NAME          STATUS\nfixture-pod   CrashLoopBackOff\n".into(),
                                                    failed: false,
                                                    issues: true,
                                                    pods: Some(vec![kubernetes::PodRow {
                                                        namespace: "default".into(),
                                                        name: "fixture-pod".into(),
                                                        ready: "0/1".into(),
                                                        status: "CrashLoopBackOff".into(),
                                                        restarts: 2,
                                                        age: "1m".into(),
                                                        state: kubernetes::Status::Failed,
                                                    }]),
                                                }]),
                                                expanded: true,
                                            }],
                                        });
                                        cx.notify();
                                    });
                                    window.on_next_frame(move |window, _| {
                                        window.on_next_frame(move |window, cx| {
                                            check_kubernetes_sidebar_drag(&test_workspace, window, cx);
                                        });
                                    });
                                });
                            });
                        });
                    });
}

fn check_kubernetes_sidebar_drag(workspace: &Entity<Workspace>, window: &mut Window, cx: &mut App) {
    let original = workspace.read(cx).kubernetes_sidebar_width;
    let start = point(original + px(2.5), px(160.));
    window.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            position: start,
            click_count: 1,
            ..Default::default()
        }),
        cx,
    );
    let mut position = start;
    for offset in [12., 46.] {
        position.x = start.x + px(offset);
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position,
                pressed_button: Some(MouseButton::Left),
                ..Default::default()
            }),
            cx,
        );
    }
    window.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            position,
            click_count: 1,
            ..Default::default()
        }),
        cx,
    );
    if workspace.read(cx).kubernetes_sidebar_width <= original {
        eprintln!("GPUI Kubernetes sidebar did not resize after dragging its divider");
        cx.quit();
    } else {
        println!("GPUI Kubernetes dashboard rendered fixture results and resized its sidebar");
        let input = workspace.read(cx).kubernetes_input.clone().unwrap();
        input.update(cx, |input, cx| input.set_value("get podss", window, cx));
        input.focus_handle(cx).focus(window, cx);
        window.dispatch_event(
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke: Keystroke::parse("tab").expect("smoke keystroke"),
                is_held: false,
                prefer_character_input: false,
            }),
            cx,
        );
        if input.read(cx).value().as_str() != "get pods" {
            eprintln!("GPUI Kubernetes command suggestion was not accepted with Tab");
            cx.quit();
            return;
        }
        println!("GPUI Kubernetes command suggestion accepted with Tab");
        check_tab_fire(workspace.clone(), window, cx);
    }
}

fn check_tab_fire(workspace: Entity<Workspace>, window: &mut Window, cx: &mut App) {
    cx.set_global(TabFireProbe::default());
    window.refresh();
    window
        .spawn(cx, async move |cx| {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            cx.update(|window, cx| {
                let probe = cx.global::<TabFireProbe>();
                if !probe.painted.get() {
                    eprintln!("GPUI active-tab fire did not paint a visible hotspot");
                } else if window.is_window_active() && !cx.reduce_motion() && !probe.advanced.get()
                {
                    eprintln!("GPUI active-tab fire did not advance");
                } else {
                    println!("GPUI active-tab fire painted its border and respected window focus");
                    connections_smoke::run(workspace, window, cx);
                    return;
                }
                cx.quit();
            })
        })
        .detach_and_log_err(cx);
}

fn workspace_smoke_test(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> gpui_kit::Result<()> {
    let current_theme = *cx.global::<appearance::TerminalTheme>();
    let dark_bar = cx.theme().title_bar;
    let dark_status = cx.theme().status_bar;
    appearance::apply_theme(appearance::TerminalTheme::TomorrowDefault, cx);
    let light_bar = cx.theme().title_bar;
    let light_status = cx.theme().status_bar;
    let light_controls = !cx.theme().mode.is_dark() && cx.theme().foreground.l < light_bar.l;
    appearance::apply_theme(appearance::TerminalTheme::GruvboxLight, cx);
    let distinct_palette =
        cx.theme().title_bar != light_bar && cx.theme().status_bar != light_status;
    appearance::apply_theme(current_theme, cx);
    anyhow::ensure!(
        light_controls
            && distinct_palette
            && light_bar.l > dark_bar.l
            && light_status.l > dark_status.l,
        "Terminal theme must update the top and bottom bars and their contrast"
    );
    println!("GPUI terminal themes update the top and bottom bars");

    for choice in terminal_font::TerminalFont::ALL {
        let typography = terminal_font::TerminalTypography::measure(
            choice,
            terminal_font::DEFAULT_FONT_SIZE,
            cx,
        )?;
        let text = cx.text_system();
        anyhow::ensure!(
            text.all_font_names()
                .iter()
                .any(|name| name == choice.family()),
            "Bundled terminal font was not registered: {}",
            choice.family()
        );
        let id = text.resolve_font(&typography.font());
        anyhow::ensure!(
            text.em_advance(id, typography.font_size_px())? == typography.cell.width,
            "Bundled terminal font is not monospaced: {}",
            choice.family()
        );
    }
    println!("GPUI loaded all four bundled terminal fonts");
    let choice = terminal_font::TerminalFont::default();
    let smaller = terminal_font::TerminalTypography::measure(choice, 0, cx)?;
    let larger = terminal_font::TerminalTypography::measure(choice, u16::MAX, cx)?;
    anyhow::ensure!(
        smaller.font_size == terminal_font::MIN_FONT_SIZE
            && larger.font_size == terminal_font::MAX_FONT_SIZE
            && smaller.cell.width < larger.cell.width
            && smaller.cell.height < larger.cell.height,
        "Terminal font sizing must clamp to the supported range and resize the grid"
    );
    println!("GPUI terminal font size limits and cell metrics passed");

    let profile = workspace.profiles.default_profile().clone();
    workspace.open(profile.clone(), None, window, cx);
    let second_shell = quick_shells()
        .iter()
        .find(|profile| profile.id == "builtin-powershell")
        .unwrap_or(&profile);
    workspace.open(second_shell.clone(), Some(Placement::Right), window, cx);
    // Moving focus to a control must leave the right pane as the split target.
    cx.focus_handle().focus(window, cx);
    let tab = workspace.tabs[workspace.active].terminal().unwrap();
    let dock = tab.dock.read(cx);
    let first = terminal_target(dock, window, cx, None).map(|(_, id, _)| id);
    let target = terminal_target(dock, window, cx, tab.last_focus.as_ref()).map(|(_, id, _)| id);
    anyhow::ensure!(
        target.is_some() && target != first,
        "Split target fell back to the first pane after the terminal lost focus"
    );
    workspace.open(profile.clone(), Some(Placement::Bottom), window, cx);
    let shape = |workspace: &Workspace, cx: &App| {
        workspace
            .tabs
            .iter()
            .filter_map(WorkspaceTab::terminal)
            .map(|tab| {
                let mut shape = (0, false, false);
                if let Some(tree) = tab.dock.read(cx).layout(DockPlacement::Center) {
                    tree.root().walk(&mut |node| match node.kind() {
                        PaneRef::Tabs { panels, .. } => shape.0 += panels.len(),
                        PaneRef::Split { axis, children, .. } if children.len() > 1 => {
                            shape.1 |= axis == Axis::Horizontal;
                            shape.2 |= axis == Axis::Vertical;
                        }
                        PaneRef::Split { .. } => {}
                    });
                }
                shape
            })
            .collect::<Vec<_>>()
    };
    let expected = [(1, false, false), (3, true, true)];
    if shape(workspace, cx) != expected {
        return Err(std::io::Error::other(format!(
            "Unexpected tab/pane shape: {:?}",
            shape(workspace, cx)
        ))
        .into());
    }
    workspace.select_tab(0, window, cx);
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("layout.json");
    anyhow::ensure!(Profiles::default().default_profile().name == "cmd");
    println!("GPUI built-in default shell label passed");
    if let Some(shell) = quick_shells()
        .iter()
        .find(|profile| profile.id == "builtin-powershell")
    {
        let recent_path = directory.path().join("recent-profiles.json");
        workspace.recent_profiles_path = Some(recent_path.clone());
        workspace.record_profile_use(&profile.id);
        workspace.record_profile_use(&shell.id);
        workspace.record_profile_use(&profile.id);
        workspace.recent_profiles = read_json(&recent_path)?;
        let ids: Vec<_> = workspace
            .launcher_profiles()
            .into_iter()
            .map(|(_, profile)| profile.id)
            .collect();
        anyhow::ensure!(ids.starts_with(&[profile.id.clone(), shell.id.clone()]));
        anyhow::ensure!(
            workspace
                .recent_profiles
                .iter()
                .filter(|id| *id == &profile.id)
                .count()
                == 1
        );
        workspace.recent_profiles_path = None;
        println!("GPUI recent profile ordering and persistence passed");
    }
    let startup_path = directory.path().join("startup-profile.json");
    if let Some(shell) = quick_shells()
        .iter()
        .find(|profile| profile.id == "builtin-powershell")
    {
        workspace.startup_profile_path = Some(startup_path.clone());
        workspace.set_startup_profile(Some(shell.id.clone()), window, cx);
        let saved: Option<String> = read_json(&startup_path)?;
        anyhow::ensure!(saved.as_deref() == Some(shell.id.as_str()));
        workspace.startup_profile_id = saved;
        anyhow::ensure!(workspace.default_launch_profile().id == shell.id);
        workspace.open_default_profile(None, window, cx);
        anyhow::ensure!(
            workspace.tabs[workspace.active]
                .terminal()
                .unwrap()
                .profile
                .id
                == shell.id
        );
        workspace.close_tab(workspace.active, window, cx);
        workspace.select_tab(0, window, cx);
        workspace.startup_profile_id = Some("fixture-missing-profile".into());
        anyhow::ensure!(
            workspace.default_launch_profile().id == workspace.profiles.default_profile().id
        );
        workspace.set_startup_profile(None, window, cx);
        anyhow::ensure!(read_json::<Option<String>>(&startup_path)?.is_none());
        workspace.startup_profile_path = None;
        println!("GPUI default profile persistence, new tab, and fallback passed");
    }
    write_json(&path, &workspace.snapshot(cx))?;
    workspace.restore(serde_json::from_slice(&std::fs::read(&path)?)?, window, cx)?;
    if workspace.active != 0 || shape(workspace, cx) != expected {
        return Err(
            std::io::Error::other("Tab selection or split geometry failed to restore").into(),
        );
    }
    workspace.select_tab(1, window, cx);
    for remaining in [2, 1] {
        workspace.close_pane(window, cx);
        let current = shape(workspace, cx);
        anyhow::ensure!(
            current.len() == 2 && current[0] == expected[0] && current[1].0 == remaining,
            "Closing a pane changed another tab or left the wrong number of panes: {current:?}"
        );
        let tab = workspace.tabs[1].terminal().unwrap();
        anyhow::ensure!(
            tab.last_focus
                .as_ref()
                .is_some_and(|focus| focus.is_focused(window)),
            "Focus did not move to a surviving pane"
        );
    }
    workspace.close_pane(window, cx);
    anyhow::ensure!(
        shape(workspace, cx) == expected[..1],
        "Closing the last pane did not remove its tab"
    );
    println!("GPUI pane closure, split collapse, and focus passed");
    let executable = std::mem::replace(
        &mut workspace.kubectl_executable,
        directory
            .path()
            .join("kubectl-fixture.exe")
            .to_string_lossy()
            .into_owned(),
    );
    workspace.open_kubernetes(window, cx);
    let kubernetes = workspace.tabs[workspace.active].id();
    anyhow::ensure!(matches!(
        workspace.tabs[workspace.active],
        WorkspaceTab::Kubernetes(_)
    ));
    workspace.select_tab(0, window, cx);
    workspace.open_kubernetes(window, cx);
    anyhow::ensure!(
        workspace.tabs.len() == 2 && workspace.tabs[workspace.active].id() == kubernetes
    );
    workspace.move_tab(kubernetes, 0, cx);
    anyhow::ensure!(workspace.active == 0);
    write_json(&path, &workspace.snapshot(cx))?;
    workspace.restore(
        read_json::<Option<SavedWorkspace>>(&path)?.unwrap(),
        window,
        cx,
    )?;
    anyhow::ensure!(matches!(
        workspace.tabs[workspace.active],
        WorkspaceTab::Kubernetes(_)
    ));
    workspace.close_tab(workspace.active, window, cx);
    workspace.kubectl_executable = executable;
    anyhow::ensure!(workspace.tabs.len() == 1 && workspace.tabs[0].terminal().is_some());
    println!("GPUI Kubernetes tab switches, reorders, restores, and closes");
    workspace.toggle_profiles(window, cx);
    workspace.import_notice = Some("Prior import result".into());
    let previous_generation = workspace.import_generation;
    workspace.toggle_profiles(window, cx);
    workspace.toggle_profiles(window, cx);
    anyhow::ensure!(
        workspace.import_notice.is_none() && workspace.import_generation != previous_generation,
        "Reopening Profiles retained a stale import result"
    );
    let password_editor = LoginEditor::new(None, window, cx);
    for (index, value) in [(0, "Password fixture"), (1, "fixture.invalid"), (2, "user")] {
        password_editor.fields[index].update(cx, |field, cx| field.set_value(value, window, cx));
    }
    let password_profile = password_editor.profile(cx)?;
    let Transport::Ssh(ssh) = password_profile.transport else {
        anyhow::bail!("Expected a password SSH profile");
    };
    anyhow::ensure!(ssh.password_prompt && ssh.identity_file.is_none() && ssh.trust_on_first_use);
    println!("GPUI password profile defaults passed");
    password_editor.jump_fields[0]
        .update(cx, |field, cx| field.set_value("192.0.2.10", window, cx));
    password_editor.jump_password.update(cx, |field, cx| {
        field.set_value("fixture-only-secret", window, cx)
    });
    let encoded = toml::to_string(&password_editor.profile(cx)?)?;
    anyhow::ensure!(
        !encoded.contains("fixture-only-secret"),
        "Jump password leaked into the profile"
    );
    let mut profile: Profile = toml::from_str(&encoded)?;
    profile.resolve_route(std::iter::empty());
    let Transport::Ssh(ssh) = &profile.transport else {
        anyhow::bail!("Expected an SSH profile with a jump host");
    };
    let options = ssh.connection_options(&profile.id)?;
    anyhow::ensure!(matches!(options.jump_hosts.as_slice(), [jump]
        if jump.host == "192.0.2.10" && jump.port == 22 && jump.user == "user"
            && jump.saved_password.is_some() && jump.tofu_directory.is_some()));
    println!("GPUI inline jump host route and password isolation passed");
    let editor = LoginEditor::new_ec2(window, cx);
    anyhow::ensure!(editor.fields[2].read(cx).value() == "ubuntu");
    let key = directory.path().join("ec2-fixture.pem");
    for (index, value) in [
        (0, "EC2 fixture".to_string()),
        (1, "ec2.fixture.invalid".to_string()),
        (5, key.display().to_string()),
    ] {
        editor.fields[index].update(cx, |field, cx| field.set_value(value, window, cx));
    }
    let profile = editor.profile(cx)?;
    let Transport::Ssh(ssh) = profile.transport else {
        anyhow::bail!("EC2 setup must use native SSH");
    };
    let ssh = ssh.connection_options(&profile.id)?;
    anyhow::ensure!(
        ssh.user == "ubuntu"
            && ssh.port == 22
            && ssh.identity_file.as_ref() == Some(&key)
            && ssh.tofu_directory.is_some()
    );
    let mut editor = editor;
    editor.require_known_hosts = true;
    anyhow::ensure!(editor.profile(cx).is_err());
    let known_hosts = directory.path().join("known_hosts");
    editor.fields[4].update(cx, |field, cx| {
        field.set_value(known_hosts.display().to_string(), window, cx)
    });
    let profile = editor.profile(cx)?;
    let reopened = LoginEditor::new(Some(profile.clone()), window, cx);
    anyhow::ensure!(reopened.ec2 && reopened.require_known_hosts);
    let Transport::Ssh(ssh) = profile.transport else {
        anyhow::bail!("Expected SSH profile");
    };
    let options = ssh.connection_options(&profile.id)?;
    anyhow::ensure!(
        options.known_hosts.as_ref() == Some(&known_hosts) && options.tofu_directory.is_none()
    );
    Ok(())
}

fn check_visible_active_tab(
    workspace: &Workspace,
    window: &Window,
    expected_width: Pixels,
    report: bool,
) -> bool {
    let scroll = &workspace.tab_scroll;
    let viewport = scroll.bounds();
    let offset = scroll.offset().x;
    let width = window.viewport_size().width;
    let visible = scroll.bounds_for_item(workspace.active).is_some_and(|tab| {
        tab.left() + offset >= viewport.left() - px(1.)
            && tab.right() + offset <= viewport.right() + px(1.)
    });
    let resized = (width - expected_width).abs() <= px(2.);
    if report || (visible && resized) {
        println!(
            "GPUI tab layout at {width:?} (requested {expected_width:?}), {:.0}% scaling: active tab visible = {visible}, expected width = {resized}",
            window.scale_factor() * 100.
        );
    }
    visible && resized
}

fn wait_for_tab_layout(
    workspace: Entity<Workspace>,
    window: &mut Window,
    expected_width: Pixels,
    attempts: u8,
    complete: impl FnOnce(bool, &mut Window, &mut App) + 'static,
) {
    window.on_next_frame(move |window, cx| {
        let ready =
            check_visible_active_tab(workspace.read(cx), window, expected_width, attempts == 1);
        if ready || attempts == 1 {
            complete(ready, window, cx);
        } else {
            wait_for_tab_layout(workspace, window, expected_width, attempts - 1, complete);
        }
    });
    window.refresh();
}
