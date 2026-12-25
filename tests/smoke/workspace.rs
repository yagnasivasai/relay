use super::*;

#[derive(Default)]
pub(crate) struct FastLineProbe {
    painted: Cell<bool>,
    animated_phase: Cell<Option<f32>>,
    advanced: Cell<bool>,
}

impl Global for FastLineProbe {}

impl FastLineProbe {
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

#[derive(Default)]
pub(crate) struct TabWaveProbe {
    phase: Cell<Option<f32>>,
    looped: Cell<bool>,
}

impl Global for TabWaveProbe {}

impl TabWaveProbe {
    pub(crate) fn record(&self, phase: f32) {
        if self
            .phase
            .replace(Some(phase))
            .is_some_and(|previous| previous - phase > 0.3)
        {
            self.looped.set(true);
        }
    }
}

#[derive(Default)]
struct KubernetesCompareProbe {
    settings: Cell<Option<Point<Pixels>>>,
    grid_rows: RefCell<Vec<Bounds<Pixels>>>,
    grid_columns: RefCell<HashMap<usize, usize>>,
    context_output: Cell<Option<Point<Pixels>>>,
    output_eye: Cell<Option<Point<Pixels>>>,
    command_submissions: Cell<usize>,
    run_bar: Cell<bool>,
}

pub(super) fn record_kubernetes_command_submission(cx: &App) {
    if let Some(probe) = cx.try_global::<KubernetesCompareProbe>() {
        probe
            .command_submissions
            .set(probe.command_submissions.get() + 1);
    }
}

pub(super) fn track_kubernetes_grid_rows(element: Div, cx: &App) -> Div {
    if !cx.has_global::<KubernetesCompareProbe>() {
        return element;
    }
    element.on_children_prepainted(|bounds, _, cx| {
        cx.global::<KubernetesCompareProbe>()
            .grid_rows
            .replace(bounds);
    })
}

pub(super) fn track_kubernetes_grid_row(element: Div, cx: &App, row: usize) -> Div {
    if !cx.has_global::<KubernetesCompareProbe>() {
        return element;
    }
    element.on_children_prepainted(move |bounds, _, cx| {
        cx.global::<KubernetesCompareProbe>()
            .grid_columns
            .borrow_mut()
            .insert(row, bounds.len());
    })
}

pub(super) fn track_kubernetes_output_toggle(element: Div, cx: &App, index: usize) -> Div {
    if index != 0 || !cx.has_global::<KubernetesCompareProbe>() {
        return element;
    }
    element.on_children_prepainted(|bounds, _, cx| {
        cx.global::<KubernetesCompareProbe>()
            .context_output
            .set(bounds.first().map(Bounds::center));
    })
}

impl Global for KubernetesCompareProbe {}

pub(super) fn track_kubernetes_settings(element: Div, cx: &App) -> Div {
    if !cx.has_global::<KubernetesCompareProbe>() {
        return element;
    }
    element.on_children_prepainted(|bounds, _, cx| {
        let probe = cx.global::<KubernetesCompareProbe>();
        probe.settings.set(bounds.last().map(Bounds::center));
        probe
            .output_eye
            .set((bounds.len() == 3).then(|| bounds[1].center()));
    })
}

pub(super) fn track_kubernetes_run_bar(element: Div, cx: &App) -> Div {
    if !cx.has_global::<KubernetesCompareProbe>() {
        return element;
    }
    element.on_children_prepainted(|bounds, _, cx| {
        cx.global::<KubernetesCompareProbe>()
            .run_bar
            .set(bounds.len() == 2 && bounds.iter().all(|b| b.size.height > px(0.)));
    })
}

// GPUI runs next-frame callbacks before layout. The second callback observes
// the first frame's painted controls, including their updated hit targets.
pub(super) async fn painted(cx: &mut AsyncWindowContext) -> anyhow::Result<()> {
    let (done, ready) = async_channel::bounded(1);
    cx.update(|window, _| {
        window.on_next_frame(move |window, _| {
            window.refresh();
            window.on_next_frame(move |_, _| {
                let _ = done.try_send(());
            });
        });
    })?;
    ready.recv().await?;
    Ok(())
}

async fn choose_kubernetes_setting(
    cx: &mut AsyncWindowContext,
    keys: &[&'static str],
) -> anyhow::Result<()> {
    cx.update(|window, cx| {
        let gear = cx
            .global::<KubernetesCompareProbe>()
            .settings
            .get()
            .ok_or_else(|| anyhow::anyhow!("Kubernetes settings gear did not render"))?;
        click_kubernetes_control(gear, window, cx);
        Ok::<_, anyhow::Error>(())
    })??;
    connections_smoke::press(cx, keys).await
}

pub(super) fn run(test_workspace: Entity<Workspace>, window: &mut Window) {
    window.on_next_frame(move |window, cx| {
        let view = test_workspace.read(cx);
        let tab = view.tabs[view.active].terminal().unwrap();
        let dock = tab.dock.read(cx);
        let terminal = terminal_target(dock, window, cx, tab.last_focus.as_ref())
            .and_then(|(_, id, _)| dock.panel(id))
            .and_then(|panel| panel.view().downcast::<TerminalView>().ok());
        let Some(terminal) = terminal else {
            eprintln!("No fixture terminal");
            cx.quit();
            return;
        };
        window
            .spawn(cx, async move |cx| {
                let result = async {
                    TerminalView::verify_commands(&terminal, cx).await?;
                    crate::forwards::smoke::verify(&test_workspace, cx).await?;
                    verify_tab_hover(&test_workspace, cx).await
                }
                .await;
                cx.update(|window, cx| match result {
                    Ok(()) => {
                        println!("GPUI snippet persistence, Tab completion and Escape passed");
                        run_workspace(test_workspace, window);
                    }
                    Err(error) => {
                        eprintln!("GPUI terminal fixture failed: {error:#}");
                        cx.quit();
                    }
                })
            })
            .detach_and_log_err(cx);
    });
}

async fn verify_tab_hover(
    workspace: &Entity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<()> {
    use anyhow::Context as _;

    let previous_motion = cx.update(|window, cx| {
        let previous = cx.reduce_motion();
        cx.set_reduce_motion(true);
        workspace.update(cx, |workspace, cx| {
            let profile = workspace.profiles.default_profile().clone();
            workspace.new_tab(profile, false, window, cx);
        });
        previous
    })?;
    painted(cx).await?;
    for index in [0, 1] {
        let expected = cx.update(|window, cx| {
            let scroll = &workspace.read(cx).tab_scroll;
            let tab = scroll
                .bounds_for_item(index)
                .context("hover fixture tab missing")?;
            let expected = (tab.left() - scroll.bounds().left(), tab.size.width);
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: tab.center() + scroll.offset(),
                    ..Default::default()
                }),
                cx,
            );
            Ok::<_, anyhow::Error>(expected)
        })??;
        painted(cx).await?;
        let highlight = cx.update(|_, cx| workspace.read(cx).tab_hover.painted.get())?;
        anyhow::ensure!(
            highlight == Some(expected),
            "tab hover did not snap to tab {index}"
        );
    }
    cx.update(|window, cx| {
        cx.set_reduce_motion(previous_motion);
        workspace.update(cx, |workspace, cx| workspace.close_tab(1, window, cx));
    })?;
    println!("GPUI tab hover snaps between tabs with Reduce motion enabled");
    Ok(())
}

fn run_workspace(test_workspace: Entity<Workspace>, window: &mut Window) {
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
                            let active = test_workspace.read(cx).active;
                            let tab_count = test_workspace.read(cx).tabs.len();
                            window.dispatch_event(key("ctrl-pagedown"), cx);
                            let moved = test_workspace.read(cx).active == (active + 1) % tab_count;
                            window.dispatch_event(key("ctrl-pageup"), cx);
                            if !moved || test_workspace.read(cx).active != active {
                                eprintln!("GPUI workspace tab keyboard navigation failed");
                                cx.quit();
                                return;
                            }
                            println!("GPUI workspace tab keyboard navigation wrapped and returned");
                            let narrow = px(620.);
                            resize_and_check_tab_layout(test_workspace.clone(), window, cx, size(narrow, px(440.)), move |passed, window, cx| {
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
                                resize_and_check_tab_layout(test_workspace.clone(), window, cx, size(wide, px(650.)), move |passed, window, cx| {
                                    if !passed {
                                        eprintln!("GPUI wide workspace smoke failed");
                                        cx.quit();
                                        return;
                                    }
                                    cx.set_global(KubernetesCompareProbe::default());
                                    test_workspace.update(cx, |workspace, cx| {
                                        let tab = workspace.kubernetes_tab(window, cx);
                                        workspace.tabs.push(tab);
                                        workspace.select_tab(workspace.tabs.len() - 1, window, cx);
                                        workspace.kubernetes_load = None;
                                        let contexts = ["fixture-a", "fixture-b", "fixture-c", "fixture-d"];
                                        workspace.kubernetes_contexts = Some(Ok(contexts.map(str::to_owned).into()));
                                        workspace.kubernetes_selected.extend(contexts.map(str::to_owned));
                                        workspace.kubernetes_run = Some(KubernetesRun {
                                            plan: kubernetes::RunPlan::Preset(kubernetes::Preset::Pods),
                                            active: 0,
                                            started: Instant::now(),
                                            elapsed: Some(Duration::from_millis(100)),
                                            log: None,
                                            rows: contexts.map(|context| KubernetesRunRow {
                                                context: context.into(),
                                                checks: Some(vec![kubernetes::CheckResult {
                                                    index: 0,
                                                    label: "Pod issues",
                                                    command: "kubectl get pods -A -o json".into(),
                                                    summary: "1/1 pods need attention".into(),
                                                    output: format!("NAME          STATUS\n{context}-pod   CrashLoopBackOff\n").into(),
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
                                                single_output_expanded: true,
                                                compare_output_expanded: false,
                                            }).into(),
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
        // Exercise command submission without starting a process or touching a real kubeconfig.
        let selected =
            workspace.update(cx, |view, _| std::mem::take(&mut view.kubernetes_selected));
        let key = |name| {
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke: Keystroke::parse(name).expect("smoke keystroke"),
                is_held: false,
                prefer_character_input: false,
            })
        };
        window.dispatch_event(key("enter"), cx);
        let workspace = workspace.clone();
        window.on_next_frame(move |window, cx| {
            let rejected_typo = cx
                .global::<KubernetesCompareProbe>()
                .command_submissions
                .get()
                == 0;
            window.dispatch_event(key("tab"), cx);
            if input.read(cx).value().as_str() != "get pods" {
                eprintln!("GPUI Kubernetes command suggestion was not accepted with Tab");
                cx.quit();
                return;
            }
            println!("GPUI Kubernetes command suggestion accepted with Tab");
            window.dispatch_event(key("enter"), cx);
            window.on_next_frame(move |window, cx| {
                workspace.update(cx, |view, cx| {
                    view.kubernetes_selected = selected;
                    cx.notify();
                });
                if !rejected_typo
                    || cx
                        .global::<KubernetesCompareProbe>()
                        .command_submissions
                        .get()
                        != 1
                {
                    eprintln!("GPUI Kubernetes Enter did not submit exactly one valid command");
                    cx.quit();
                    return;
                }
                println!("GPUI Kubernetes Enter submitted the corrected command");
                check_kubernetes_compare(workspace, window, cx);
            });
        });
    }
}

fn check_kubernetes_compare(workspace: Entity<Workspace>, window: &mut Window, cx: &mut App) {
    window
        .spawn(cx, async move |cx| {
            match verify_kubernetes_comparison(&workspace, cx).await {
                Ok(()) => cx.update(|window, cx| {
                    println!("GPUI Kubernetes checked a 2×2 grid, six side-by-side contexts, resizing, and horizontal collapse");
                    check_fast_line(workspace, window, cx);
                }),
                Err(error) => cx.update(|_, cx| {
                    eprintln!("GPUI Kubernetes compare layout failed: {error:#}");
                    cx.quit();
                }),
            }
        })
        .detach_and_log_err(cx);
}

async fn verify_kubernetes_comparison(
    workspace: &Entity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<()> {
    // Exercise horizontal overflow even on desktops wider than the CI runner.
    let original = cx.update(|window, _| {
        let original = window.viewport_size();
        if original.width > px(976.) {
            window.resize(size(px(976.), original.height));
        }
        original
    })?;
    let fixture = tempfile::tempdir()?;
    let path = fixture.path().join("kubernetes-view.json");
    cx.update(|_, cx| {
        workspace.update(cx, |view, _| view.kubernetes_view_path = Some(path.clone()))
    })?;
    painted(cx).await?;
    cx.update(|_, cx| {
        let bar = &cx.global::<KubernetesCompareProbe>().run_bar;
        anyhow::ensure!(bar.replace(false), "Preset result bar missing");
        let plan = kubernetes::custom_plan("get pods")?;
        workspace.update(cx, |view, cx| {
            let run = view.kubernetes_run.as_mut().unwrap();
            run.plan = plan;
            run.rows[0].checks.as_mut().unwrap()[0].failed = true;
            cx.notify();
        });
        Ok::<_, anyhow::Error>(())
    })??;
    painted(cx).await?;
    cx.update(|_, cx| {
        anyhow::ensure!(
            cx.global::<KubernetesCompareProbe>().run_bar.get()
                && workspace
                    .read(cx)
                    .kubernetes_run
                    .as_ref()
                    .unwrap()
                    .can_retry(),
            "Custom command retry bar missing"
        );
        Ok::<_, anyhow::Error>(())
    })??;
    for expanded in [false, true] {
        cx.update(|window, cx| {
            let eye = cx
                .global::<KubernetesCompareProbe>()
                .output_eye
                .get()
                .ok_or_else(|| {
                    anyhow::anyhow!("Single context output eye missing beside settings")
                })?;
            click_kubernetes_control(eye, window, cx);
            Ok::<_, anyhow::Error>(())
        })??;
        painted(cx).await?;
        cx.update(|_, cx| {
            let run = workspace.read(cx).kubernetes_run.as_ref().unwrap();
            anyhow::ensure!(
                run.rows
                    .iter()
                    .enumerate()
                    .all(
                        |(i, row)| row.single_output_expanded == (i != run.active || expanded)
                            && !row.compare_output_expanded
                    ),
                "Single context eye must toggle only the active output"
            );
            Ok::<_, anyhow::Error>(())
        })??;
    }
    choose_kubernetes_setting(cx, &["down", "down", "enter"]).await?;
    painted(cx).await?;
    cx.update(|window, cx| {
        let view = workspace.read(cx);
        let columns = view.kubernetes_column_bounds.borrow();
        anyhow::ensure!(
            view.kubernetes_run.as_ref().unwrap().rows.iter().all(|row| {
                row.single_output_expanded && !row.compare_output_expanded
            }),
            "Side by side should begin with all four outputs collapsed independently of the single-context view"
        );
        anyhow::ensure!(
            columns.len() == 4
                && columns.iter().all(|column| (column.size.width - COLLAPSED_KUBERNETES_COLUMN_WIDTH).abs() <= px(1.)
                    && column.size.height > px(0.))
                && columns
                    .windows(2)
                    .all(|pair| pair[1].left() >= pair[0].right() - px(1.)),
            "Expected four adjacent context boxes, got {columns:?}"
        );
        let position = cx.global::<KubernetesCompareProbe>().context_output.get()
            .ok_or_else(|| anyhow::anyhow!("Context output chevron did not render"))?;
        drop(columns);
        click_kubernetes_control(position, window, cx);
        Ok::<_, anyhow::Error>(())
    })??;
    painted(cx).await?;
    cx.update(|_, cx| {
        let view = workspace.read(cx);
        let columns = view.kubernetes_column_bounds.borrow();
        let first = columns[0];
        anyhow::ensure!(
            first.size.width > COLLAPSED_KUBERNETES_COLUMN_WIDTH
                && columns[1..].iter().all(|column| (column.size.width
                    - COLLAPSED_KUBERNETES_COLUMN_WIDTH)
                    .abs()
                    <= px(1.)),
            "Opening the first context did not widen just its card: expanded={}, bounds={columns:?}", view.kubernetes_run.as_ref().unwrap().rows[0].compare_output_expanded
        );
        Ok::<_, anyhow::Error>(())
    })??;
    let before_drag = cx.update(|window, cx| {
        anyhow::ensure!(
            workspace.read(cx).kubernetes_view.resize_columns,
            "Resize columns should be enabled by default"
        );
        let first = workspace.read(cx).kubernetes_column_bounds.borrow()[0];
        drag_first_column(first, window, cx);
        Ok::<_, anyhow::Error>(first.size.width)
    })??;
    painted(cx).await?;
    cx.update(|_, cx| {
        let view = workspace.read(cx);
        let columns = view.kubernetes_column_bounds.borrow();
        anyhow::ensure!(
            columns[0].size.width >= before_drag + px(40.),
            "Dragging the comparison divider changed column width from {before_drag:?} to {:?} with {} stored widths",
            columns[0].size.width,
            view.kubernetes_column_widths.len()
        );
        Ok::<_, anyhow::Error>(())
    })??;
    choose_kubernetes_setting(cx, &["down", "down", "down", "down", "enter"]).await?;
    painted(cx).await?;
    let saved: KubernetesView = read_json(&path)?;
    anyhow::ensure!(
        saved.layout == KubernetesResultLayout::SideBySide && !saved.resize_columns,
        "Kubernetes view preferences did not survive reload"
    );
    cx.update(|window, cx| {
        let view = workspace.read(cx);
        let columns = view.kubernetes_column_bounds.borrow();
        println!("GPUI comparison at {:?}: automatic width {before_drag:?}, restored {:?}", window.viewport_size().width, columns[0].size.width);
        anyhow::ensure!(
            !view.kubernetes_view.resize_columns
                && view.kubernetes_column_widths.is_empty()
                && (columns[0].size.width - before_drag).abs() <= px(1.),
            "Automatic width reset failed: before_drag={before_drag:?}, columns={columns:?}, stored={:?}",view.kubernetes_column_widths
        );
        drop(columns);
        let position = cx
            .global::<KubernetesCompareProbe>()
            .context_output
            .get()
            .ok_or_else(|| anyhow::anyhow!("Context output chevron did not render"))?;
        click_kubernetes_control(position, window, cx);
        Ok::<_, anyhow::Error>(())
    })??;
    let expanded = |cx: &App| {
        workspace
            .read(cx)
            .kubernetes_run
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .map(|row| row.compare_output_expanded)
            .collect::<Vec<_>>()
    };
    for expected in [[false; 4], [true; 4]] {
        if expected[0] {
            painted(cx).await?;
            choose_kubernetes_setting(cx, &["down", "down", "down", "down", "enter"]).await?;
            painted(cx).await?;
            let before = cx.update(|window, cx| {
                let columns = workspace.read(cx).kubernetes_column_bounds.borrow().clone();
                drag_first_column(columns[0], window, cx);
                columns
            })?;
            painted(cx).await?;
            cx.update(|_, cx| {
                let columns = workspace.read(cx).kubernetes_column_bounds.borrow();
                anyhow::ensure!(
                    columns.len() == 4
                        && columns[0].size.width >= before[0].size.width + px(40.)
                        && columns[1..]
                            .iter()
                            .zip(&before[1..])
                            .all(|(a, b)| (a.size.width - b.size.width).abs() <= px(1.)),
                    "Resizing with all outputs open must preserve the other widths"
                );
                Ok::<_, anyhow::Error>(())
            })??;
        }
        painted(cx).await?;
        cx.update(|window, cx| {
            anyhow::ensure!(
                expanded(cx) == expected,
                "Unexpected visibility for the four context outputs"
            );
            let position = cx
                .global::<KubernetesCompareProbe>()
                .output_eye
                .get()
                .ok_or_else(|| anyhow::anyhow!("All output button did not render"))?;
            click_kubernetes_control(position, window, cx);
            Ok::<_, anyhow::Error>(())
        })??;
    }
    painted(cx).await?;
    anyhow::ensure!(
        cx.update(|_, cx| expanded(cx))? == [false; 4],
        "Hide all output did not collapse all four outputs"
    );
    choose_kubernetes_setting(cx, &["down", "down", "down", "enter"]).await?;
    painted(cx).await?;
    let saved: KubernetesView = read_json(&path)?;
    anyhow::ensure!(
        saved.layout == KubernetesResultLayout::Grid && saved.resize_columns,
        "Grid and resizing preferences did not survive reload"
    );
    cx.update(|_, cx| {
        let probe = cx.global::<KubernetesCompareProbe>();
        anyhow::ensure!(
            probe.grid_rows.borrow().len() == 2
                && (0..2).all(|row| probe.grid_columns.borrow().get(&row) == Some(&2)),
            "Four contexts did not render in a 2×2 grid"
        );
        workspace.update(cx, |view, cx| {
            let run = view.kubernetes_run.as_mut().unwrap();
            run.rows
                .extend(["fixture-e", "fixture-f"].map(|context| KubernetesRunRow {
                    context: context.into(),
                    checks: None,
                    single_output_expanded: false,
                    compare_output_expanded: false,
                }));
            cx.notify();
        });
        Ok::<_, anyhow::Error>(())
    })??;
    painted(cx).await?;
    cx.update(|_, cx| {
        let probe = cx.global::<KubernetesCompareProbe>();
        anyhow::ensure!(
            probe.grid_rows.borrow().len() == 3
                && (0..3).all(|row| probe.grid_columns.borrow().get(&row) == Some(&2)),
            "Six contexts did not wrap to three grid rows"
        );
        Ok::<_, anyhow::Error>(())
    })??;
    choose_kubernetes_setting(cx, &["down", "down", "enter"]).await?;
    painted(cx).await?;
    cx.update(|_, cx| {
        let view = workspace.read(cx);
        let columns = view.kubernetes_column_bounds.borrow();
        anyhow::ensure!(
            columns.len() == 6
                && columns
                    .windows(2)
                    .all(|pair| pair[1].left() >= pair[0].right() - px(1.)),
            "Six contexts did not render in one row"
        );
        Ok::<_, anyhow::Error>(())
    })??;
    // Restore the completed four-context fixture after exercising the six-card layout.
    let kube_tab = cx.update(|_, cx| {
        workspace.update(cx, |view, cx| {
            view.kubernetes_run.as_mut().unwrap().rows.truncate(4);
            cx.notify();
            view.active
        })
    })?;
    painted(cx).await?;
    let toggle = ["down", "down", "down", "down", "down", "enter"];
    choose_kubernetes_setting(cx, &toggle).await?;
    painted(cx).await?;
    cx.update(|_, cx| {
        anyhow::ensure!(
            workspace.read(cx).kube_refresh.is_some(),
            "Auto-refresh did not arm on the Kubernetes tab"
        );
        Ok::<_, anyhow::Error>(())
    })??;
    let saved: KubernetesView = read_json(&path)?;
    anyhow::ensure!(
        saved.auto_refresh && saved.refresh_interval.seconds() == 30,
        "Auto-refresh settings did not persist"
    );
    cx.update(|window, cx| workspace.update(cx, |view, cx| view.select_tab(0, window, cx)))?;
    painted(cx).await?;
    anyhow::ensure!(
        cx.update(|_, cx| workspace.read(cx).kube_refresh.is_none())?,
        "Auto-refresh stayed scheduled on a terminal tab"
    );
    cx.update(|window, cx| workspace.update(cx, |view, cx| view.select_tab(kube_tab, window, cx)))?;
    painted(cx).await?;
    anyhow::ensure!(
        cx.update(|_, cx| workspace.read(cx).kube_refresh.is_some())?,
        "Auto-refresh did not resume after returning to Kubernetes"
    );
    choose_kubernetes_setting(cx, &toggle).await?;
    painted(cx).await?;
    anyhow::ensure!(
        cx.update(|_, cx| workspace.read(cx).kube_refresh.is_none())?,
        "Turning off auto-refresh left a scheduled check"
    );
    println!("GPUI Kubernetes auto-refresh armed, paused, resumed, and disabled");
    if let Some(fixture) = std::env::var_os("RELAY_FORWARD_SMOKE_FIXTURE") {
        let fixture: serde_json::Value = serde_json::from_slice(&std::fs::read(fixture)?)?;
        let executable = fixture["kubectl"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Kubernetes fixture executable missing"))?;
        let (original_exe, history_count, selected_result) = cx.update(|_, cx| {
            workspace.update(cx, |view, cx| {
                let original =
                    std::mem::replace(&mut view.kubectl_executable, executable.to_owned());
                view.kubernetes_view.auto_refresh = true;
                view.kubernetes_view.refresh_interval = crate::kube_refresh::Interval::Five;
                let selected = view.kubernetes_run.as_ref().unwrap().active;
                cx.notify();
                (original, view.kubernetes_history.len(), selected)
            })
        })?;
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let updated = cx.update(|_, cx| {
                let run = workspace.read(cx).kubernetes_run.as_ref().unwrap();
                run.rows.iter().all(|row| {
                    row.checks.as_ref().is_some_and(|checks| {
                        checks
                            .iter()
                            .any(|check| check.output.contains("REFRESH_FIXTURE_POD"))
                    })
                })
            })?;
            if updated {
                break;
            }
            anyhow::ensure!(
                Instant::now() < deadline,
                "Auto-refresh did not publish fixture results"
            );
        }
        cx.update(|_, cx| {
            workspace.update(cx, |view, cx| {
                view.kubernetes_view.auto_refresh = false;
                view.kubernetes_view.refresh_interval = crate::kube_refresh::Interval::Thirty;
                view.kubectl_executable = original_exe;
                anyhow::ensure!(
                    view.kubernetes_history.len() == history_count
                        && view.kubernetes_run.as_ref().unwrap().active == selected_result,
                    "Auto-refresh changed the run history or selection"
                );
                cx.notify();
                Ok::<_, anyhow::Error>(())
            })
        })??;
        println!("GPUI Kubernetes auto-refresh replaced fixture results without changing history");
    }
    if original.width > px(976.) {
        cx.update(|window, _| window.resize(original))?;
        painted(cx).await?;
    }
    Ok(())
}

fn drag_first_column(first: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let position = point(first.right() - px(2.), first.top() + px(12.));
    window.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            position,
            click_count: 1,
            ..Default::default()
        }),
        cx,
    );
    for delta in [12., 32., 72., 112.] {
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: point(position.x + px(delta), position.y),
                pressed_button: Some(MouseButton::Left),
                ..Default::default()
            }),
            cx,
        );
    }
    window.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            position: point(position.x + px(112.), position.y),
            click_count: 1,
            ..Default::default()
        }),
        cx,
    );
}

fn click_kubernetes_control(position: Point<Pixels>, window: &mut Window, cx: &mut App) {
    window.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            ..Default::default()
        }),
        cx,
    );
    window.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            position,
            click_count: 1,
            ..Default::default()
        }),
        cx,
    );
    window.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            position,
            click_count: 1,
            ..Default::default()
        }),
        cx,
    );
}

fn check_fast_line(workspace: Entity<Workspace>, window: &mut Window, cx: &mut App) {
    cx.set_global(FastLineProbe::default());
    window.refresh();
    window
        .spawn(cx, async move |cx| {
            // Observe the animation's own paints without requesting frames that
            // would mask a stalled animation. A background window paints once.
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(2) {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                if cx.update(|window, cx| {
                    let probe = cx.global::<FastLineProbe>();
                    probe.painted.get()
                        && (!window.is_window_active()
                            || cx.reduce_motion()
                            || probe.advanced.get())
                })? {
                    break;
                }
            }
            let passed = cx.update(|window, cx| {
                let probe = cx.global::<FastLineProbe>();
                if !probe.painted.get() {
                    eprintln!("GPUI active-tab fast line did not paint a visible hotspot");
                } else if window.is_window_active() && !cx.reduce_motion() && !probe.advanced.get()
                {
                    eprintln!("GPUI active-tab fast line did not advance");
                } else {
                    println!(
                        "GPUI active-tab fast line painted its border and respected window focus"
                    );
                    return true;
                }
                cx.quit();
                false
            })?;
            if passed {
                let result = async {
                    check_tab_wave(cx).await?;
                    check_panel_keyboard(&workspace, cx).await
                }
                .await;
                cx.update(|window, cx| match result {
                    Ok(()) => connections_smoke::run(workspace, window, cx),
                    Err(error) => {
                        eprintln!("GPUI keyboard walkthrough failed: {error:#}");
                        cx.quit();
                    }
                })?;
            }
            Ok::<(), anyhow::Error>(())
        })
        .detach_and_log_err(cx);
}

async fn check_tab_wave(cx: &mut AsyncWindowContext) -> anyhow::Result<()> {
    use appearance::TabAnimation;

    let previous_motion = cx.update(|window, cx| {
        let previous_motion = cx.reduce_motion();
        cx.set_reduce_motion(false);
        cx.set_global(TabWaveProbe::default());
        cx.set_global(TabAnimation::Wave);
        window.refresh();
        previous_motion
    })?;
    painted(cx).await?;
    let start = Instant::now();
    loop {
        let looped = cx.update(|window, cx| {
            !window.is_window_active() || cx.global::<TabWaveProbe>().looped.get()
        })?;
        if looped {
            break;
        }
        anyhow::ensure!(
            start.elapsed() < Duration::from_secs(2),
            "active-tab wave did not loop"
        );
        cx.background_executor()
            .timer(Duration::from_millis(40))
            .await;
    }

    cx.update(|window, cx| {
        cx.set_reduce_motion(true);
        cx.set_global(TabWaveProbe::default());
        window.refresh();
    })?;
    painted(cx).await?;
    anyhow::ensure!(
        cx.update(|_, cx| cx.global::<TabWaveProbe>().phase.get().is_none())?,
        "active-tab wave painted with Reduce motion enabled"
    );
    cx.update(|window, cx| {
        cx.set_reduce_motion(false);
        cx.set_global(TabAnimation::Off);
        cx.set_global(FastLineProbe::default());
        window.refresh();
    })?;
    painted(cx).await?;
    anyhow::ensure!(
        cx.update(|_, cx| {
            !cx.global::<FastLineProbe>().painted.get()
                && cx.global::<TabWaveProbe>().phase.get().is_none()
        })?,
        "active-tab effect painted with tab animation set to Off"
    );
    cx.update(|window, cx| {
        cx.set_global(TabAnimation::FastLine);
        cx.set_reduce_motion(previous_motion);
        window.refresh();
    })?;
    println!("GPUI active-tab wave loops and tab animations respect Off and Reduce motion");
    Ok(())
}

async fn check_panel_keyboard(
    workspace: &Entity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<()> {
    let terminal_focus = cx.update(|window, cx| {
        workspace.update(cx, |view, cx| {
            let index = view
                .tabs
                .iter()
                .position(|tab| tab.terminal().is_some())
                .ok_or_else(|| anyhow::anyhow!("No terminal tab in keyboard fixture"))?;
            view.select_tab(index, window, cx);
            window
                .focused(cx)
                .ok_or_else(|| anyhow::anyhow!("Terminal did not receive focus"))
        })
    })??;
    connections_smoke::press(cx, &["f6"]).await?;
    anyhow::ensure!(
        cx.update(|window, cx| workspace.read(cx).launcher_focus.is_focused(window))?,
        "F6 did not focus the workspace launcher"
    );
    connections_smoke::press(cx, &["shift-f6"]).await?;
    anyhow::ensure!(
        cx.update(|window, _| terminal_focus.is_focused(window))?,
        "Shift+F6 did not return to the terminal"
    );
    connections_smoke::press(cx, &["ctrl-shift-y"]).await?;
    painted(cx).await?;
    anyhow::ensure!(
        cx.update(|window, cx| window
            .focused(cx)
            .is_some_and(|focus| focus != terminal_focus))?,
        "Visible terminal output did not take focus"
    );
    connections_smoke::press(cx, &["escape"]).await?;
    anyhow::ensure!(
        cx.update(|window, _| terminal_focus.is_focused(window))?,
        "Escape did not return focus from visible terminal output"
    );
    for forwarding in [Some(false), Some(true), None] {
        let tab_count = cx.update(|_, cx| workspace.read(cx).tabs.len())?;
        cx.update(|window, cx| {
            workspace.update(cx, |view, cx| {
                if let Some(kube) = forwarding {
                    view.toggle_forwards(kube, window, cx);
                } else {
                    view.toggle_broadcast(window, cx);
                }
            })
        })?;
        painted(cx).await?;
        anyhow::ensure!(
            cx.update(|_, cx| {
                let view = workspace.read(cx);
                view.tabs.len() == tab_count + 1
                    && view.tabs[view.active].is_tool()
                    && view.snapshot(cx).tabs.len() == tab_count
            })?,
            "Workspace tool did not open as a transient tab"
        );
        let panel_focus = cx
            .update(|window, cx| window.focused(cx))?
            .ok_or_else(|| anyhow::anyhow!("Workspace tool did not receive focus"))?;
        connections_smoke::press(cx, &["f6"]).await?;
        anyhow::ensure!(
            cx.update(|window, cx| workspace.read(cx).launcher_focus.is_focused(window))?,
            "F6 did not leave the workspace tool"
        );
        connections_smoke::press(cx, &["shift-f6"]).await?;
        anyhow::ensure!(
            cx.update(|window, _| panel_focus.is_focused(window))?,
            "Shift+F6 did not return to the workspace tool"
        );
        connections_smoke::press(cx, &["escape"]).await?;
        anyhow::ensure!(
            cx.update(|window, cx| {
                let view = workspace.read(cx);
                !view.tabs[view.active].is_tool() && terminal_focus.is_focused(window)
            })?,
            "Escape did not close the workspace tool and restore terminal focus"
        );
    }
    cx.update(|window, cx| {
        workspace.update(cx, |view, cx| {
            view.toggle_forwards(false, window, cx);
            view.toggle_forwards(true, window, cx);
            anyhow::ensure!(
                view.tabs
                    .iter()
                    .any(|tab| matches!(tab, WorkspaceTab::Forwards(_, false)))
                    && matches!(view.tabs[view.active], WorkspaceTab::Forwards(_, true)),
                "The forwarding tools did not open in separate workspace tabs"
            );
            view.toggle_forwards(true, window, cx);
            view.toggle_forwards(false, window, cx);
            Ok::<_, anyhow::Error>(())
        })
    })??;
    println!(
        "GPUI keyboard walkthrough passed for launcher, terminal readout, forwarding and broadcast"
    );
    Ok(())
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

    for theme in appearance::TerminalTheme::ALL {
        appearance::apply_theme(theme, cx);
        let colors = &cx.theme().colors;
        for status in [colors.danger, colors.warning, colors.success] {
            for surface in [
                colors.background,
                colors.sidebar,
                colors.secondary_hover,
                colors.secondary_active,
                colors.tab_active,
            ] {
                anyhow::ensure!(
                    appearance::contrast_ratio(status, surface) >= 4.5,
                    "{} semantic status text is below AA contrast",
                    theme.label()
                );
            }
        }
        for (label, text, backgrounds) in [
            (
                "muted chrome",
                colors.muted_foreground,
                [colors.background, colors.popover, colors.status_bar],
            ),
            (
                "inactive tab",
                colors.tab_foreground,
                [
                    colors.tab_bar,
                    colors.secondary_hover,
                    colors.secondary_active,
                ],
            ),
            (
                "active tab",
                colors.tab_active_foreground,
                [
                    colors.tab_active,
                    colors.tab_active,
                    colors.secondary_active,
                ],
            ),
            (
                "secondary button",
                colors.secondary_foreground,
                [
                    colors.secondary,
                    colors.secondary_hover,
                    colors.secondary_active,
                ],
            ),
        ] {
            for background in backgrounds {
                let ratio = appearance::contrast_ratio(text, background);
                anyhow::ensure!(
                    ratio >= 4.5,
                    "{} {label} contrast is {ratio}",
                    theme.label()
                );
            }
        }
    }
    appearance::apply_theme(current_theme, cx);
    println!("GPUI chrome and tab text meet AA contrast in every bundled theme");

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

    let typography = terminal_font::TerminalTypography::current(cx);
    let layout = terminal_font::TerminalLayout {
        line_spacing: 4,
        padding: 8,
    };
    let spaced = typography.with_layout(layout);
    let grid_bounds = Bounds::new(point(px(0.), px(0.)), size(px(640.), px(480.)));
    let normal_grid = crate::terminal_element::grid_size(grid_bounds, typography);
    let spaced_grid = crate::terminal_element::grid_size(grid_bounds, spaced);
    anyhow::ensure!(
        spaced.cell.height == typography.cell.height + px(4.)
            && spaced_grid.rows < normal_grid.rows
            && spaced_grid.columns < normal_grid.columns
            && spaced.with_layout(typography.layout).cell == typography.cell,
        "Terminal spacing must update the cell geometry and restore the original size"
    );
    println!("GPUI terminal spacing adjusted rows and columns and restored the defaults");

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
    anyhow::ensure!(matches!(
        password_editor.first_invalid_field(cx),
        Some((0, _))
    ));
    for (index, value) in [(0, "Password fixture"), (1, "fixture.invalid"), (2, "user")] {
        password_editor.fields[index].update(cx, |field, cx| field.set_value(value, window, cx));
    }
    password_editor.fields[3].update(cx, |field, cx| field.set_value("0", window, cx));
    anyhow::ensure!(
        matches!(password_editor.first_invalid_field(cx), Some((3, _)))
            && password_editor.profile(cx).is_err(),
        "Connections must flag port zero on the port field and prevent saving"
    );
    password_editor.fields[3].update(cx, |field, cx| field.set_value("22", window, cx));
    anyhow::ensure!(password_editor.first_invalid_field(cx).is_none());
    println!("GPUI Connections identifies invalid fields and clears the corrected port error");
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

fn resize_and_check_tab_layout(
    workspace: Entity<Workspace>,
    window: &mut Window,
    cx: &App,
    target: Size<Pixels>,
    complete: impl FnOnce(bool, &mut Window, &mut App) + 'static,
) {
    window
        .spawn(cx, async move |cx| {
            if let Err(error) = resize_smoke_window(cx, target) {
                eprintln!("GPUI smoke window resize failed: {error:#}");
                cx.update(|window, cx| complete(false, window, cx))?;
                return Ok::<_, anyhow::Error>(());
            }
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                painted(cx).await?;
                let expired = Instant::now() >= deadline;
                let ready = cx.update(|window, cx| {
                    check_visible_active_tab(workspace.read(cx), window, target.width, expired)
                })?;
                if ready || expired {
                    cx.update(|window, cx| complete(ready, window, cx))?;
                    return Ok::<_, anyhow::Error>(());
                }
            }
        })
        .detach_and_log_err(cx);
}

#[cfg(windows)]
fn resize_smoke_window(cx: &mut AsyncWindowContext, target: Size<Pixels>) -> anyhow::Result<()> {
    use anyhow::Context as _;
    use windows::Win32::{
        Foundation::{HWND, RECT},
        UI::WindowsAndMessaging::{
            GetClientRect, GetWindowRect, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SetWindowPos,
        },
    };

    let (owner, scale) =
        cx.update(|window, _| (crate::ec2_key_picker::owner(window), window.scale_factor()))?;
    let hwnd = HWND(owner.context("Smoke window has no Win32 handle")? as *mut _);
    let width = (f32::from(target.width) * scale).round() as i32;
    let height = (f32::from(target.height) * scale).round() as i32;
    let mut outer = RECT::default();
    let mut client = RECT::default();

    // This task runs on the window thread, outside the GPUI update borrow.
    // Win32 can deliver WM_SIZE synchronously while applying the new bounds.
    unsafe {
        GetWindowRect(hwnd, &mut outer).context("Read smoke window bounds")?;
        GetClientRect(hwnd, &mut client).context("Read smoke client bounds")?;
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            width + (outer.right - outer.left) - (client.right - client.left),
            height + (outer.bottom - outer.top) - (client.bottom - client.top),
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
        .context("Set smoke window client size")?;
    }
    Ok(())
}

#[cfg(not(windows))]
fn resize_smoke_window(cx: &mut AsyncWindowContext, target: Size<Pixels>) -> anyhow::Result<()> {
    cx.update(|window, _| window.resize(target))?;
    Ok(())
}
