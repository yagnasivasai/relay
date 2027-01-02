use super::*;

const ORIGINAL: &str = "Connections smoke folder";
const RENAMED: &str = "Renamed smoke folder";
const LOGIN: &str = "connections-smoke";

#[derive(Default)]
pub(super) struct Probe {
    pub(super) points: RefCell<HashMap<&'static str, Point<Pixels>>>,
    columns: RefCell<Vec<Bounds<Pixels>>>,
    ssh_fields: RefCell<[Option<Bounds<Pixels>>; 4]>,
    toolbar_edges: Cell<Option<(Pixels, Pixels)>>,
    folder_row_edges: Cell<Option<(Pixels, Pixels)>>,
    default_visible: Cell<bool>,
    visible_logins: Cell<usize>,
    launcher_default_visible: Cell<Option<bool>>,
}

impl Global for Probe {}

impl Probe {
    pub(super) fn record_launcher(&self, groups: &ProfileGroups<Profile>) {
        self.launcher_default_visible.set(Some(
            groups
                .iter()
                .any(|(name, _)| name == ProfileFolder::Default.label()),
        ));
    }

    pub(super) fn record_connections(&self, groups: &ProfileGroups<&Profile>) {
        self.visible_logins
            .set(groups.iter().map(|(_, rows)| rows.len()).sum());
        self.default_visible.set(
            groups
                .iter()
                .any(|(name, _)| name == ProfileFolder::Default.label()),
        );
    }
}

pub(super) fn track(element: Div, control: &'static str, child: usize, cx: &App) -> Div {
    if !cx.has_global::<Probe>() {
        return element;
    }
    element.on_children_prepainted(move |bounds, _, cx| {
        let probe = cx.global::<Probe>();
        // The launcher follows the optional arrows and the new-tab button.
        let child = if control == "launcher" {
            let mut points = probe.points.borrow_mut();
            points.remove("previous tab");
            points.remove("next tab");
            let launcher = bounds.len().saturating_sub(1);
            for (name, button) in ["previous tab", "next tab"]
                .into_iter()
                .zip(bounds.iter().take(launcher.saturating_sub(1)))
            {
                points.insert(name, button.center());
            }
            launcher
        } else {
            child
        };
        if let Some(target) = bounds.get(child) {
            probe.points.borrow_mut().insert(control, target.center());
        }
        if let Some((first, last)) = bounds.first().zip(bounds.last()) {
            let edges = Some((first.left(), last.right()));
            match control {
                "add connection" => probe.toolbar_edges.set(edges),
                "folder actions" => probe.folder_row_edges.set(edges),
                _ => {}
            }
        }
    })
}

pub(super) fn track_columns(element: Div, cx: &App) -> Div {
    if !cx.has_global::<Probe>() {
        return element;
    }
    element.on_children_prepainted(|bounds, _, cx| {
        cx.global::<Probe>().columns.replace(bounds);
    })
}

fn reset_layout(cx: &mut AsyncWindowContext) -> anyhow::Result<()> {
    cx.update(|window, cx| {
        let probe = cx.global::<Probe>();
        probe.columns.borrow_mut().clear();
        probe.ssh_fields.replace([None; 4]);
        probe.toolbar_edges.set(None);
        probe.folder_row_edges.set(None);
        window.refresh();
    })?;
    Ok(())
}

pub(super) fn track_ssh_field(element: Div, index: usize, cx: &App) -> Div {
    workspace_smoke::track_control(element, 1, cx, move |probe: &Probe, field| {
        probe.ssh_fields.borrow_mut()[index] = field;
    })
}

fn check_toolbar(probe: &Probe, list: Option<Bounds<Pixels>>) -> anyhow::Result<()> {
    let toolbar = probe
        .toolbar_edges
        .get()
        .ok_or_else(|| anyhow::anyhow!("Connections toolbar did not render"))?;
    if let Some(list) = list {
        // The SSH fixture hides both empty folders before opening the editor.
        anyhow::ensure!(
            toolbar.0 >= list.left() - px(1.)
                && toolbar.1 > toolbar.0
                && toolbar.1 <= list.right() + px(1.),
            "Connections toolbar {toolbar:?} does not fit the saved list {list:?}"
        );
        return Ok(());
    }
    let folder = probe
        .folder_row_edges
        .get()
        .ok_or_else(|| anyhow::anyhow!("Connections folder row did not render"))?;
    anyhow::ensure!(
        (toolbar.0 - folder.0).abs() <= px(1.) && toolbar.1 <= folder.1 + px(1.),
        "Connections toolbar {toolbar:?} does not fit the folder row {folder:?}"
    );
    Ok(())
}

fn check_editor(cx: &App, split: bool) -> anyhow::Result<Bounds<Pixels>> {
    let probe = cx.global::<Probe>();
    let columns = probe.columns.borrow();
    let close = |a: Pixels, b: Pixels| (a - b).abs() <= px(1.);
    let editor = match (split, columns.as_slice()) {
        (true, [list, divider, editor]) => {
            anyhow::ensure!(
                divider.size.width > px(0.)
                    && close(list.right(), divider.center().x)
                    && close(list.right() + divider.size.width, editor.left())
                    && close(list.top(), editor.top()),
                "Connections list and editor do not meet at the divider: {columns:?}"
            );
            check_toolbar(probe, Some(*list))?;
            *editor
        }
        (false, [editor]) => *editor,
        _ => anyhow::bail!("Unexpected Connections columns for split={split}: {columns:?}"),
    };
    let fields = probe.ssh_fields.borrow();
    let [Some(first), Some(host), Some(user), Some(port)] = *fields else {
        anyhow::bail!("Missing SSH editor inputs: {fields:?}");
    };
    let inputs = [first, host, user, port];
    anyhow::ensure!(
        first.left() >= editor.left()
            && first.right() <= editor.right() + px(1.)
            && inputs.iter().all(|field| field.size.width > px(0.)
                && field.size.height > px(0.)
                && close(field.left(), first.left())
                && close(field.right(), first.right()))
            && inputs
                .windows(2)
                .all(|pair| pair[0].bottom() < pair[1].top()),
        "SSH inputs overlap, clip or have uneven edges: {fields:?} in {editor:?}"
    );
    // The divider resizes the editor. Right-aligned inputs can retain their
    // preferred width and position while their descriptions wrap.
    Ok(editor)
}

async fn check_editor_resize(
    workspace: &Entity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<()> {
    let (original, list) = cx.update(|_, cx| {
        let view = workspace.read(cx);
        (view.connection_drawer_width, view.connection_list_width)
    })?;
    let viewport = cx.update(|window, _| window.viewport_size())?;
    let wide = size(workspace_smoke::WIDE_WIDTH, viewport.height);
    cx.update(|_, cx| {
        workspace.update(cx, |view, cx| {
            view.connection_drawer_width = Some(px(880.));
            // Leave room for the divider drag even at the 976px comparison width.
            view.connection_list_width = px(260.);
            cx.notify();
        })
    })?;
    reset_layout(cx)?;
    workspace_smoke::resize_and_paint(cx, wide).await?;
    let (before, start) = cx.update(|_, cx| {
        let before = check_editor(cx, true)?;
        crate::workspace_smoke::require_edge(cx, "Connection list width")?;
        let columns = cx.global::<Probe>().columns.borrow();
        let start = point(columns[0].right(), columns[0].center().y);
        Ok::<_, anyhow::Error>((before, start))
    })??;
    reset_layout(cx)?;
    crate::settings_sidebar_smoke::drag(cx, start)?;
    workspace_smoke::painted(cx).await?;
    let resized = cx.update(|_, cx| check_editor(cx, true))??;
    anyhow::ensure!(
        resized.left() > before.left() + px(16.)
            && (resized.right() - before.right()).abs() <= px(2.),
        "SSH editor did not follow the list divider: {before:?} -> {resized:?}"
    );
    reset_layout(cx)?;
    workspace_smoke::resize_and_paint(cx, size(px(620.), viewport.height)).await?;
    let narrow = cx.update(|_, cx| check_editor(cx, false))??;
    anyhow::ensure!(
        narrow.size.width < resized.size.width,
        "SSH editor did not shrink"
    );
    reset_layout(cx)?;
    workspace_smoke::resize_and_paint(cx, wide).await?;
    let restored = cx.update(|_, cx| check_editor(cx, true))??;
    anyhow::ensure!(
        (restored.left() - resized.left()).abs() <= px(2.)
            && (restored.right() - resized.right()).abs() <= px(2.),
        "SSH editor did not recover its split layout"
    );
    cx.update(|_, cx| {
        workspace.update(cx, |view, cx| {
            view.connection_drawer_width = original;
            view.connection_list_width = list;
            cx.notify();
        })
    })?;
    workspace_smoke::resize_and_paint(cx, viewport).await?;
    println!("GPUI Connections divider, narrow SSH editor and restored split passed");
    Ok(())
}

pub(super) fn run(workspace: Entity<Workspace>, window: &mut Window, cx: &mut App) {
    window
        .spawn(cx, async move |cx| {
            let result = async {
                check(workspace.clone(), cx).await?;
                println!("GPUI Connections rename, delete, folder visibility, and launcher passed");
                settings::tab_motion::smoke::verify(&workspace, cx).await
            }
            .await;
            cx.update(|_, cx| {
                match result {
                    Ok(()) => {
                        println!("GPUI workspace smoke completed");
                    }
                    Err(error) => eprintln!("GPUI settings smoke failed: {error:#}"),
                }
                cx.quit();
            })
        })
        .detach_and_log_err(cx);
}

async fn check(workspace: Entity<Workspace>, cx: &mut AsyncWindowContext) -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let preference = directory.path().join("folder-visibility.json");
    let saved: SavedLogins = toml::from_str(
        r#"
folders = ["Connections smoke folder"]
[[profiles]]
id = "connections-smoke"
name = "Disposable EC2 login"
[profiles.transport]
type = "ssh"
host = "fixture.invalid"
user = "fixture"
ec2_key_pair = true
[folder_by_login]
connections-smoke = "Connections smoke folder"
"#,
    )?;
    cx.update(|window, cx| {
        cx.set_global(Probe::default());
        cx.set_prompt_builder(|_, _, _, buttons, handle, window, cx| {
            let choice = buttons
                .iter()
                .position(|button| matches!(button.label().as_ref(), "Delete folder" | "Remove"));
            let prompt = cx.new(|cx| ConfirmFixture {
                focus: cx.focus_handle(),
            });
            let rendered = handle.with_view(prompt.clone(), window, cx);
            window.on_next_frame(move |_, cx| {
                prompt.update(cx, |_, cx| cx.emit(PromptResponse(choice.unwrap_or(0))));
            });
            rendered
        });
        workspace.update(cx, |workspace, cx| {
            workspace.saved_logins =
                saved.with_fixture_path(directory.path().join("ssh-logins.toml"));
            workspace.default_folder_visibility_path = Some(preference.clone());
            workspace.logins_writable = true;
            workspace.toggle_profiles(window, cx);
        });
    })?;

    workspace_smoke::painted(cx).await?;
    cx.update(|window, cx| {
        let start = cx
            .global::<Probe>()
            .points
            .borrow()
            .get("connections divider")
            .copied()
            .ok_or_else(|| anyhow::anyhow!("Connections divider did not render"))?;
        crate::workspace_smoke::require_edge(cx, "Connections panel width")?;
        let old = workspace.read(cx).connection_drawer_width;
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                position: start,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
        for delta in [12., 32., 64.] {
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: start - point(px(delta), px(0.)),
                    pressed_button: Some(MouseButton::Left),
                    ..Default::default()
                }),
                cx,
            );
        }
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                position: start - point(px(64.), px(0.)),
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
        anyhow::ensure!(
            workspace
                .read(cx)
                .connection_drawer_width
                .unwrap_or_default()
                > old.unwrap_or(window.viewport_size().width * 0.48),
            "Dragging the Connections divider did not widen the panel"
        );
        workspace.update(cx, |view, cx| {
            view.connection_drawer_width = old;
            cx.notify();
        });
        Ok::<_, anyhow::Error>(())
    })??;
    workspace_smoke::painted(cx).await?;
    cx.update(|_, cx| {
        let probe = cx.global::<Probe>();
        check_toolbar(probe, None)
    })??;
    println!("GPUI Connections divider resizes and toolbar fits the saved list");
    for (query, expected) in [("unknown fixture", 0), ("FIXTURE.INVALID", 1), ("", 1)] {
        cx.update(|window, cx| {
            workspace
                .read(cx)
                .connection_search
                .clone()
                .update(cx, |input, cx| {
                    input.set_value(query, window, cx);
                });
        })?;
        workspace_smoke::painted(cx).await?;
        cx.update(|_, cx| {
            anyhow::ensure!(
                cx.global::<Probe>().visible_logins.get() == expected,
                "Connections search displayed the wrong results for {query:?}"
            );
            Ok::<_, anyhow::Error>(())
        })??;
    }

    click(cx, "folder actions").await?;
    press(cx, &["down", "enter"]).await?;
    cx.update(|window, cx| {
        let editor = workspace.read(cx).connection_folder_input.as_ref();
        anyhow::ensure!(
            editor.and_then(|editor| editor.original.as_deref()) == Some(ORIGINAL),
            "Rename folder did not open the folder editor"
        );
        editor
            .unwrap()
            .input
            .clone()
            .update(cx, |input, cx| input.set_value(RENAMED, window, cx));
        Ok::<_, anyhow::Error>(())
    })??;
    click(cx, "rename").await?;
    check_launcher(cx, &workspace, &[(RENAMED, &[LOGIN])], &[ORIGINAL]).await?;

    cx.update(|window, cx| workspace.update(cx, |view, cx| view.toggle_profiles(window, cx)))?;
    click(cx, "folder actions").await?;
    press(cx, &["up", "enter"]).await?;
    workspace_smoke::painted(cx).await?;
    cx.update(|_, cx| {
        let view = workspace.read(cx);
        anyhow::ensure!(
            view.saved_logins.folders.is_empty(),
            "Delete folder did not remove the custom folder (dialog open: {})",
            view.profiles_open
        );
        Ok::<_, anyhow::Error>(())
    })??;
    check_launcher(
        cx,
        &workspace,
        &[(ProfileFolder::Default.label(), &[LOGIN])],
        &[RENAMED],
    )
    .await?;

    cx.update(|window, cx| {
        workspace.update(cx, |view, cx| {
            view.toggle_profiles(window, cx);
            view.saved_logins.remove(LOGIN)?;
            cx.notify();
            Ok::<_, anyhow::Error>(())
        })
    })??;
    workspace_smoke::painted(cx).await?;
    cx.update(|_, cx| {
        anyhow::ensure!(
            workspace.read(cx).saved_logins.profiles.is_empty(),
            "The last EC2 login was not removed"
        );
        anyhow::ensure!(
            cx.global::<Probe>().default_visible.get(),
            "The empty Default folder did not render"
        );
        Ok::<_, anyhow::Error>(())
    })??;
    let default_folder = ProfileFolder::Default.label();
    check_launcher(cx, &workspace, &[(default_folder, &[])], &[RENAMED]).await?;

    cx.update(|window, cx| workspace.update(cx, |view, cx| view.toggle_profiles(window, cx)))?;
    click(cx, "Default visibility").await?;
    workspace_smoke::painted(cx).await?;
    cx.update(|_, cx| {
        anyhow::ensure!(
            !cx.global::<Probe>().default_visible.get(),
            "The eye did not hide the empty Default folder"
        );
        Ok::<_, anyhow::Error>(())
    })??;
    anyhow::ensure!(
        read_json::<bool>(&preference)?,
        "Default folder visibility was not saved"
    );
    check_launcher(cx, &workspace, &[], &[default_folder]).await?;

    cx.update(|window, cx| workspace.update(cx, |view, cx| view.toggle_profiles(window, cx)))?;
    click(cx, "add connection").await?;
    press(cx, &["down", "down", "enter"]).await?;
    let key = directory.path().join("fixture-key");
    cx.update(|window, cx| {
        let editor = workspace
            .read(cx)
            .login_editor
            .as_ref()
            .filter(|editor| editor.ec2)
            .ok_or_else(|| anyhow::anyhow!("Add EC2 login did not open the EC2 form"))?;
        let fields = editor.fields.clone();
        for (index, value) in [
            (0, "Second disposable EC2 login"),
            (1, "fixture.invalid"),
            (5, key.to_str().unwrap()),
        ] {
            fields[index].update(cx, |input, cx| input.set_value(value, window, cx));
        }
        Ok::<_, anyhow::Error>(())
    })??;
    click(cx, "save login").await?;
    workspace_smoke::painted(cx).await?;
    let added = cx.update(|_, cx| {
        let view = workspace.read(cx);
        anyhow::ensure!(
            cx.global::<Probe>().default_visible.get(),
            "Saving the EC2 login did not restore Default in Connections: {:?}",
            view.login_status
        );
        Ok::<_, anyhow::Error>(view.saved_logins.profiles[0].id.clone())
    })??;
    check_launcher(cx, &workspace, &[(default_folder, &[&added])], &[]).await?;
    check_visible_launcher(cx, true).await?;

    cx.update(|window, cx| workspace.update(cx, |view, cx| view.toggle_profiles(window, cx)))?;
    click(cx, "connection actions").await?;
    press(cx, &["down", "up", "enter"]).await?;
    workspace_smoke::painted(cx).await?;
    cx.update(|_, cx| {
        anyhow::ensure!(
            workspace.read(cx).saved_logins.profiles.is_empty(),
            "Remove login did not remove the last EC2 login: {:?}",
            workspace.read(cx).login_status
        );
        anyhow::ensure!(
            !cx.global::<Probe>().default_visible.get(),
            "Default stayed visible after its last login was removed"
        );
        Ok::<_, anyhow::Error>(())
    })??;
    check_launcher(cx, &workspace, &[], &[default_folder]).await?;
    check_visible_launcher(cx, false).await?;

    const DESTINATION: &str = "Direct save fixture";
    cx.update(|window, cx| {
        workspace.update(cx, |view, cx| {
            view.saved_logins.create_folder(DESTINATION)?;
            view.toggle_profiles(window, cx);
            Ok::<_, anyhow::Error>(())
        })
    })??;
    click(cx, "custom folder visibility").await?;
    cx.update(|_, cx| {
        let view = workspace.read(cx);
        anyhow::ensure!(
            view.saved_logins.hides_empty_folder(DESTINATION)
                && !view
                    .launcher_profile_groups()
                    .iter()
                    .any(|(name, _)| name == DESTINATION),
            "Empty custom folder still appeared in the launcher"
        );
        Ok::<_, anyhow::Error>(())
    })??;
    click(cx, "add connection").await?;
    press(cx, &["down", "enter"]).await?;
    check_editor_resize(&workspace, cx).await?;
    cx.update(|window, cx| {
        let editor = workspace
            .read(cx)
            .login_editor
            .as_ref()
            .filter(|editor| !editor.ec2)
            .ok_or_else(|| anyhow::anyhow!("Add SSH login did not open the SSH form"))?;
        let fields = editor.fields.clone();
        for (index, value) in [
            (0, "Custom folder SSH fixture"),
            (1, "fixture.invalid"),
            (2, "fixture"),
        ] {
            fields[index].update(cx, |input, cx| input.set_value(value, window, cx));
        }
        Ok::<_, anyhow::Error>(())
    })??;
    click(cx, "save destination").await?;
    press(cx, &["down", "down", "enter"]).await?;
    cx.update(|_, cx| {
        anyhow::ensure!(
            workspace
                .read(cx)
                .login_editor
                .as_ref()
                .and_then(|editor| editor.folder.as_deref())
                == Some(DESTINATION),
            "The folder picker did not select the custom folder"
        );
        Ok::<_, anyhow::Error>(())
    })??;
    click(cx, "save login").await?;
    workspace_smoke::painted(cx).await?;
    let direct_save = cx.update(|_, cx| {
        let view = workspace.read(cx);
        let profile =
            view.saved_logins.profiles.first().ok_or_else(|| {
                anyhow::anyhow!("The SSH form did not save: {:?}", view.login_status)
            })?;
        anyhow::ensure!(
            view.saved_logins.folder_for(&profile.id) == Some(DESTINATION),
            "SSH login was not saved directly to the selected custom folder"
        );
        Ok::<_, anyhow::Error>(profile.id.clone())
    })??;
    // Exercise the editor with disposable profiles only. Never connect or store credentials.
    cx.update(|window, cx| {
        workspace.update(cx, |view, cx| {
            for manual in [true, false] {
                let mut draft =
                    LoginEditor::new(Some(view.saved_logins.profiles[0].clone()), window, cx);
                anyhow::ensure!(
                    !draft.manual_gateway && !draft.multiple_gateways && !draft.show_proxy,
                    "Direct login exposed unused routing fields"
                );
                if manual {
                    draft.jump_fields[0].update(cx, |field, cx| {
                        field.set_value("gateway.invalid", window, cx)
                    });
                } else {
                    draft.fields[6]
                        .update(cx, |field, cx| field.set_value("first, second", window, cx));
                }
                for (index, value) in [
                    (7, "socks5://proxy.invalid:1080"),
                    (8, "fixture"),
                    (9, "RELAY_FIXTURE_PROXY"),
                ] {
                    draft.fields[index].update(cx, |field, cx| field.set_value(value, window, cx));
                }
                draft.agent = true;
                draft.agent_forward = true;
                draft.reuse_session = true;
                let saved = draft.profile(cx)?;
                let reopened = LoginEditor::new(Some(saved.clone()), window, cx);
                anyhow::ensure!(
                    reopened.advanced
                        && reopened.show_proxy
                        && reopened.manual_gateway == manual
                        && reopened.multiple_gateways != manual,
                    "Configured SSH fields did not expand"
                );
                let restored = reopened.profile(cx)?;
                anyhow::ensure!(
                    serde_json::to_value(&saved.transport)?
                        == serde_json::to_value(&restored.transport)?,
                    "Editing an SSH login changed the saved transport"
                );
            }
            Ok::<_, anyhow::Error>(())
        })
    })??;
    println!("GPUI SSH login retained gateway, proxy and authentication settings");
    check_launcher(cx, &workspace, &[(DESTINATION, &[&direct_save])], &[]).await?;
    cx.update(|_, cx| {
        workspace.update(cx, |view, _| {
            let mut ec2 = view.saved_logins.profiles[0].clone();
            ec2.id = "mixed-default-ec2".into();
            ec2.name = "Mixed Default EC2 fixture".into();
            if let Transport::Ssh(ssh) = &mut ec2.transport {
                ssh.ec2_key_pair = true;
            }
            view.saved_logins.move_to_folder(&direct_save, None)?;
            view.saved_logins.extend(vec![ec2])?;
            Ok::<_, anyhow::Error>(())
        })
    })??;
    check_launcher(
        cx,
        &workspace,
        &[(default_folder, &[&direct_save, "mixed-default-ec2"])],
        &["SSH connections", "EC2 connections"],
    )
    .await?;
    Ok(())
}

async fn check_visible_launcher(cx: &mut AsyncWindowContext, expected: bool) -> anyhow::Result<()> {
    cx.update(|_, cx| cx.global::<Probe>().launcher_default_visible.set(None))?;
    click(cx, "launcher").await?;
    workspace_smoke::painted(cx).await?;
    cx.update(|_, cx| {
        let groups = cx.global::<Probe>().launcher_default_visible.get();
        anyhow::ensure!(
            groups == Some(expected),
            "Opened terminal dropdown groups: {groups:?}, expected {expected:?}"
        );
        Ok::<_, anyhow::Error>(())
    })??;
    press(cx, &["escape"]).await
}

async fn check_launcher(
    cx: &mut AsyncWindowContext,
    workspace: &Entity<Workspace>,
    expected: &[(&str, &[&str])],
    absent: &[&str],
) -> anyhow::Result<()> {
    workspace_smoke::painted(cx).await?;
    cx.update(|window, cx| {
        let launcher = workspace.read(cx).launcher_profile_groups();
        workspace.update(cx, |view, cx| {
            if view.profiles_open {
                view.toggle_profiles(window, cx);
            }
        });
        for (group, profiles) in expected {
            anyhow::ensure!(
                launcher
                    .iter()
                    .find(|(name, _)| name == group)
                    .is_some_and(|(_, entries)| entries
                        .iter()
                        .map(|(_, profile)| profile.id.as_str())
                        .eq(profiles.iter().copied())),
                "Expected {group} with {profiles:?} in the launcher"
            );
        }
        for group in absent {
            anyhow::ensure!(
                !launcher.iter().any(|(name, _)| name == group),
                "{group} stayed in the launcher"
            );
        }
        Ok::<_, anyhow::Error>(())
    })?
}

pub(super) async fn click(cx: &mut AsyncWindowContext, control: &str) -> anyhow::Result<()> {
    workspace_smoke::painted(cx).await?;
    cx.update(|window, cx| {
        let position = cx
            .global::<Probe>()
            .points
            .borrow()
            .get(control)
            .copied()
            .ok_or_else(|| anyhow::anyhow!("Missing control: {control}"))?;
        workspace_smoke::click_at(window, cx, position, 1);
        Ok(())
    })?
}

pub(super) async fn press(
    cx: &mut AsyncWindowContext,
    keys: &[&'static str],
) -> anyhow::Result<()> {
    workspace_smoke::painted(cx).await?;
    cx.update(|window, cx| {
        for key in keys {
            workspace_smoke::key_down(window, cx, Keystroke::parse(key).expect("smoke keystroke"));
        }
    })
}

struct ConfirmFixture {
    focus: FocusHandle,
}

impl Focusable for ConfirmFixture {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EventEmitter<PromptResponse> for ConfirmFixture {}

impl Render for ConfirmFixture {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}
