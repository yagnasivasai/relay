use super::{
    ClosePane, DismissProfiles, DismissSearch, DockAreaState, KubernetesResultLayout,
    KubernetesView, PanelInfo, PanelState, RunKubernetesCommand, SavedLogins, SavedWorkspace,
    SplitDown, SplitRight, grouped_profiles, kube_refresh, legacy_workspace, read_json, write_json,
};
use crate::app::workspace_key_bindings;
use gpui_kit::{Axis, KeyContext, Keymap, Keystroke};

#[test]
fn startup_resolver_preserves_profile_priority_and_fallbacks() {
    let mut profiles = crate::Profiles::default();
    let default_id = profiles.default_profile().id.clone();
    let mut first = profiles.default_profile().clone();
    first.id = "shared-id".into();
    first.name = "First profile".into();
    let mut duplicate = first.clone();
    duplicate.name = "Later profile".into();
    profiles.profiles.extend([first, duplicate]);

    let resolve = crate::app::startup_resolver(profiles, "kubectl.exe".into(), None);
    assert_eq!(resolve(None).id, default_id);
    assert_eq!(resolve(Some("shared-id")).name, "First profile");
    assert_eq!(resolve(Some("missing-profile")).id, default_id);
    assert_eq!(resolve(Some(&default_id)).id, default_id);
    assert_eq!(resolve(Some("shared-id")).name, "First profile");
}

#[test]
fn startup_resolver_restores_kubernetes_profiles_without_a_cluster() {
    let config = Some("fixture-config".to_owned());
    let expected = crate::kubernetes::profile("fixture", "kubectl.exe", config.as_deref());
    let resolve =
        crate::app::startup_resolver(crate::Profiles::default(), "kubectl.exe".into(), config);
    let restored = resolve(Some(&expected.id));
    assert_eq!(restored.id, expected.id);
    assert_eq!(restored.env, expected.env);
}

#[test]
fn settings_save_flushes_large_values_and_preserves_previous_file_on_error() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.json");
    let values = vec!["界".repeat(10_000), "last value".to_owned()];
    write_json(&path, &values).unwrap();
    assert_eq!(read_json::<Vec<String>>(&path).unwrap(), values);

    // JSON cannot encode a tuple as an object key. Fail after writing multiple buffers.
    let invalid = std::collections::BTreeMap::from([((1, 2), true)]);
    assert!(write_json(&path, &(&values, invalid)).is_err());
    assert_eq!(
        std::fs::read(&path).unwrap(),
        serde_json::to_vec_pretty(&values).unwrap()
    );
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);

    write_json(&path, &false).unwrap();
    assert_eq!(read_json::<Option<bool>>(&path).unwrap(), Some(false));
}

#[test]
fn settings_sidebar_width_restores_last_saved_value() {
    use crate::preferences::{
        SETTINGS_SIDEBAR_PREFERENCE, load_settings_sidebar_width, save_settings_sidebar_width,
    };
    use gpui_kit::px;

    let profile = tempfile::tempdir().unwrap();
    let path = profile
        .path()
        .join("preferences")
        .join(SETTINGS_SIDEBAR_PREFERENCE);
    assert_eq!(load_settings_sidebar_width(Some(&path)), px(256.));

    save_settings_sidebar_width(&path, px(300.)).unwrap();
    save_settings_sidebar_width(&path, px(344.)).unwrap();

    // Startup reads the preference from disk without any previous workspace state.
    assert_eq!(load_settings_sidebar_width(Some(&path)), px(344.));

    std::fs::write(path.with_file_name("state.json"), "invalid JSON").unwrap();
    assert_eq!(load_settings_sidebar_width(Some(&path)), px(256.));
}

#[test]
fn original_fire_preference_loads_as_fast_line() {
    use crate::appearance::TabAnimation;
    let old: TabAnimation = serde_json::from_str(r#""fire""#).unwrap();
    assert!(old == TabAnimation::FastLine);
    let fire = serde_json::to_string(&TabAnimation::Fire).unwrap();
    assert!(serde_json::from_str::<TabAnimation>(&fire).unwrap() == TabAnimation::Fire);
}

#[test]
fn tab_navigation_accepts_shift_and_leaves_other_shortcuts_alone() {
    let is_navigation = |key| crate::ui::is_tab_navigation_key(&Keystroke::parse(key).unwrap());
    assert!(is_navigation("tab"));
    assert!(is_navigation("shift-tab"));
    for key in ["ctrl-tab", "alt-tab", "enter"] {
        assert!(!is_navigation(key));
    }
    let mut windows_tab = Keystroke::parse("tab").unwrap();
    windows_tab.modifiers.platform = true;
    assert!(!crate::ui::is_tab_navigation_key(&windows_tab));
}

#[test]
fn workspace_keys_route_actions_by_focus_context() {
    let mut keymap = Keymap::default();
    keymap.add_bindings(workspace_key_bindings());
    let resolve = |key, context| {
        let input = Keystroke::parse(key).unwrap();
        let context = KeyContext::parse(context).unwrap();
        let (bindings, pending) = keymap.bindings_for_input(&[input], &[context]);
        assert!(!pending);
        bindings
    };
    assert!(
        resolve("escape", "WorkspaceTool")[0]
            .action()
            .as_any()
            .is::<super::DismissWorkspaceTool>()
    );
    assert!(
        resolve("escape", "SftpDrawer")[0]
            .action()
            .as_any()
            .is::<super::DismissSftp>()
    );
    assert!(
        resolve("ctrl-alt-shift-f", "Terminal")[0]
            .action()
            .as_any()
            .is::<super::ToggleSftp>()
    );
    assert!(
        resolve("ctrl-l", "KubernetesTab")[0]
            .action()
            .as_any()
            .is::<super::FocusKubernetesCommand>()
    );
    assert!(
        resolve("ctrl-pageup", "Workspace")[0]
            .action()
            .as_any()
            .is::<super::PreviousWorkspaceTab>()
    );
    assert!(
        resolve("ctrl-pagedown", "Workspace")[0]
            .action()
            .as_any()
            .is::<super::NextWorkspaceTab>()
    );
    assert!(
        resolve("ctrl-shift-d", "Workspace")[0]
            .action()
            .as_any()
            .is::<SplitRight>()
    );
    assert!(
        resolve("ctrl-alt-shift-d", "Workspace")[0]
            .action()
            .as_any()
            .is::<SplitDown>()
    );
    assert!(
        resolve("ctrl-alt-shift-w", "Workspace")[0]
            .action()
            .as_any()
            .is::<ClosePane>()
    );
    assert!(
        resolve("ctrl-enter", "KubernetesTab")[0]
            .action()
            .as_any()
            .is::<RunKubernetesCommand>()
    );
    assert!(
        resolve("escape", "TerminalSearch")[0]
            .action()
            .as_any()
            .is::<DismissSearch>()
    );
    assert!(
        resolve("escape", "ProfilesDialog")[0]
            .action()
            .as_any()
            .is::<DismissProfiles>()
    );
    assert!(resolve("ctrl-enter", "Terminal").is_empty());
    assert!(resolve("ctrl-shift-d", "Terminal").is_empty());
}

#[test]
fn preferences_preserve_defaults_overrides_and_invalid_json() -> gpui_kit::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("kubernetes-view.json");
    let defaults: KubernetesView = read_json(&path)?;
    assert!(matches!(defaults.layout, KubernetesResultLayout::Single));
    assert!(defaults.resize_columns);
    assert!(!defaults.auto_refresh);
    assert_eq!(defaults.refresh_interval.seconds(), 30);

    std::fs::write(&path, r#"{"layout":"grid","resize_columns":false}"#)?;
    let mut view: KubernetesView = read_json(&path)?;
    assert!(matches!(view.layout, KubernetesResultLayout::Grid));
    assert!(!view.resize_columns);
    assert!(!view.auto_refresh);
    view.auto_refresh = true;
    view.refresh_interval = kube_refresh::Interval::Ten;
    write_json(&path, &view)?;
    assert_eq!(
        read_json::<serde_json::Value>(&path)?,
        serde_json::json!({
            "layout": "grid",
            "resize_columns": false,
            "auto_refresh": true,
            "refresh_interval": "ten"
        })
    );
    std::fs::write(dir.path().join("state.json"), "{")?;
    assert!(read_json::<KubernetesView>(&path).is_err());
    Ok(())
}

fn pane(profile: &str) -> PanelState {
    PanelState {
        panel_name: "TerminalView".into(),
        children: Vec::new(),
        info: PanelInfo::panel(serde_json::json!(profile)),
    }
}

#[test]
fn workspace_restore_moves_nested_panels_without_copying_their_children() {
    let split = PanelState {
        panel_name: "StackPanel".into(),
        children: vec![pane("first"), pane("second")],
        info: PanelInfo::stack(Vec::new(), Axis::Horizontal),
    };
    // The nested allocation should survive migration even when the outer tab is rebuilt.
    let original_children = split.children.as_ptr();
    let dock = DockAreaState {
        version: Some(1),
        center: PanelState {
            panel_name: "TabPanel".into(),
            children: vec![split, pane("last")],
            info: PanelInfo::tabs(1),
        },
        ..Default::default()
    };
    let restored = legacy_workspace(dock, "fallback");
    assert_eq!(restored.active, 1);
    assert_eq!(restored.tabs.len(), 2);
    assert_eq!(restored.tabs[0].profile, "first");
    let center = &restored.tabs[0].dock.as_ref().unwrap().center;
    assert_eq!(center.children.len(), 1);
    let children = &center.children[0].children;
    assert_eq!(children.as_ptr(), original_children);
    assert_eq!(children, &[pane("first"), pane("second")]);
    assert_eq!(
        restored.tabs[1].dock.as_ref().unwrap().center.children,
        [pane("last")]
    );
}

#[test]
fn legacy_top_level_tabs_keep_their_profiles_and_active_index() -> gpui_kit::Result<()> {
    let first = pane("first");
    let second = pane("second");
    let dock = DockAreaState {
        version: Some(1),
        center: PanelState {
            panel_name: "TabPanel".into(),
            children: vec![first.clone(), second.clone()],
            info: PanelInfo::tabs(1),
        },
        ..Default::default()
    };
    let workspace = legacy_workspace(dock, "fallback");
    let saved = serde_json::to_value(workspace)?;
    let restored: SavedWorkspace = serde_json::from_value(saved)?;
    assert_eq!(restored.active, 1);
    assert_eq!(restored.tabs.len(), 2);
    for (tab, (profile, panel)) in restored
        .tabs
        .iter()
        .zip([("first", first), ("second", second)])
    {
        assert_eq!(tab.profile, profile);
        let dock = tab.dock.as_ref().unwrap();
        assert_eq!(dock.version, Some(1));
        assert_eq!(dock.center.info, PanelInfo::tabs(0));
        assert_eq!(dock.center.children, [panel]);
    }
    Ok(())
}

#[test]
fn legacy_nested_tabs_become_sibling_panes_in_the_original_order() {
    let first = pane("first");
    let second = pane("second");
    let third = pane("third");
    let dock = DockAreaState {
        center: PanelState {
            panel_name: "StackPanel".into(),
            children: vec![
                PanelState {
                    panel_name: "TabPanel".into(),
                    children: vec![first.clone(), second.clone()],
                    info: PanelInfo::tabs(1),
                },
                third.clone(),
            ],
            info: PanelInfo::stack(Vec::new(), Axis::Vertical),
        },
        ..Default::default()
    };
    let workspace = legacy_workspace(dock, "fallback");
    assert_eq!(workspace.active, 0);
    assert_eq!(workspace.tabs.len(), 1);
    assert_eq!(workspace.tabs[0].profile, "first");
    let root = &workspace.tabs[0].dock.as_ref().unwrap().center;
    assert_eq!(root.info.axis(), Some(Axis::Vertical));
    assert_eq!(root.children[0].info.axis(), Some(Axis::Horizontal));
    assert_eq!(root.children[0].children, [first, second]);
    assert_eq!(root.children[1], third);
}

#[test]
fn connections_group_ssh_and_ec2_together_unless_a_custom_folder_is_assigned()
-> gpui_kit::Result<()> {
    let saved: SavedLogins = toml::from_str(
        r#"
folders = ["Work", "Empty"]
hidden_empty_folders = ["Empty"]
[[profiles]]
id = "ssh"
name = "SSH fixture"
[profiles.transport]
type = "ssh"
host = "first.invalid"
user = "example"
[[profiles]]
id = "ec2"
name = "EC2 fixture"
[profiles.transport]
type = "ssh"
host = "second.invalid"
user = "example"
ec2_key_pair = true
[folder_by_login]
ec2 = "Work"
"#,
    )?;
    let items = || saved.profiles.iter().map(|profile| (true, profile));
    let groups = grouped_profiles(items(), &saved, true);
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].0, "Default");
    assert_eq!(groups[0].1[0].1.id, "ssh");
    assert_eq!(groups[1].0, "Work");
    assert_eq!(groups[1].1[0].1.id, "ec2");

    let no_folder = SavedLogins::default();
    let groups = grouped_profiles(items(), &no_folder, true);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].0, "Default");
    let ids: Vec<_> = groups[0]
        .1
        .iter()
        .map(|(_, profile)| profile.id.as_str())
        .collect();
    assert_eq!(ids, ["ssh", "ec2"]);
    Ok(())
}

#[test]
fn connections_grouping_preserves_folder_order_and_first_duplicate_label() -> gpui_kit::Result<()> {
    let saved: SavedLogins = toml::from_str(
        r#"
folders = ["Zulu", "Alpha", "Zulu"]
profiles = []
[folder_by_login]
first = "Zulu"
second = "Zulu"
"#,
    )?;
    let mut first = crate::Profiles::default().default_profile().clone();
    first.id = "first".into();
    let mut second = first.clone();
    second.id = "second".into();
    let groups = grouped_profiles([(true, &second), (true, &first)], &saved, true);
    assert_eq!(groups.len(), 3);
    assert_eq!(groups[0].0, "Zulu");
    assert_eq!(groups[1].0, "Alpha");
    assert_eq!(groups[2].0, "Zulu");
    assert!(groups[1].1.is_empty() && groups[2].1.is_empty());
    assert_eq!(groups[0].1.len(), 2);
    assert!(std::ptr::eq(groups[0].1[0].1, &second));
    assert!(std::ptr::eq(groups[0].1[1].1, &first));
    Ok(())
}

#[cfg(windows)]
pub(crate) fn restart_path() -> Option<std::path::PathBuf> {
    std::env::var_os("RELAY_TEST_RESTART_DIRECTORY")
        .map(|dir| std::path::PathBuf::from(dir).join(crate::settings::scrollback::WORKSPACE_FILE))
}

#[cfg(windows)]
pub(crate) fn close_after_check(
    workspace: &crate::Entity<crate::Workspace>,
    window: &mut crate::Window,
) {
    use gpui_kit::TaskExt as _;

    let workspace = workspace.clone();
    let directory = restart_path().unwrap();
    let root = directory.parent().unwrap().to_path_buf();
    window.on_next_frame(move |window, cx| {
        let restored = workspace.read(cx).tabs.len() == 4;
        workspace.update(cx, |view, cx| {
            assert!(view.layout_status.is_none());
            if view.tabs.len() == 1 {
                for index in 1..4 {
                    let mut profile = view.default_launch_profile();
                    let directory = root.join(format!("work {index}"));
                    std::fs::create_dir(&directory).unwrap();
                    profile.cwd = Some(directory);
                    view.open(profile, None, window, cx);
                }
                let id = view.tabs[1].id();
                view.set_tab_title(id, "Second shell", cx);
                view.select_tab(2, window, cx);
            } else {
                assert_eq!(view.tabs.len(), 4);
                assert_eq!(view.active, 2);
                assert_eq!(view.tabs[1].title(), "Second shell");
                for (index, tab) in view.tabs.iter().enumerate().skip(1) {
                    let (pane, _) = tab.terminal().unwrap().target_view(window, cx).unwrap();
                    let actual = pane
                        .read(cx)
                        .working_directory()
                        .unwrap()
                        .canonicalize()
                        .unwrap();
                    assert_eq!(
                        actual,
                        root.join(format!("work {index}")).canonicalize().unwrap()
                    );
                }
                view.close_tab(3, window, cx);
            }
        });
        let active = workspace.read(cx).tabs[2]
            .terminal()
            .unwrap()
            .target_view(window, cx)
            .unwrap()
            .0;
        window
            .spawn(cx, async move |cx| {
                let result =
                    crate::TerminalView::verify_restart_scrollback(&active, restored, cx).await;
                if let Err(error) = result {
                    eprintln!("Workspace restart check failed: {error:#}");
                    std::process::exit(1);
                }
                cx.update(|window, cx| {
                    let exported = serde_json::to_string(&workspace.read(cx).snapshot(cx)).unwrap();
                    assert!(!exported.contains("relay previous pane output"));
                    if restored {
                        crate::settings::scrollback::ScrollbackSettings::clear(cx).unwrap();
                        let saved = std::fs::read_to_string(restart_path().unwrap()).unwrap();
                        assert!(!saved.contains("relay previous pane output"));
                        cx.quit();
                    } else {
                        window.remove_window();
                    }
                })
            })
            .detach_and_log_err(cx);
    });
}

#[cfg(windows)]
#[test]
#[ignore = "requires an interactive Windows desktop"]
fn windows_restore_four_tabs_on_restart() -> anyhow::Result<()> {
    if restart_path().is_some() {
        crate::app::run_with_args(["--workspace-smoke".into()].into_iter(), None);
        return Ok(());
    }
    let directory = tempfile::tempdir()?;
    let path = directory
        .path()
        .join(crate::settings::scrollback::WORKSPACE_FILE);
    for expected in [4, 3] {
        let status = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--ignored",
                "--exact",
                "workspace_tests::windows_restore_four_tabs_on_restart",
                "--test-threads=1",
            ])
            .env("RELAY_TEST_RESTART_DIRECTORY", directory.path())
            .status()?;
        anyhow::ensure!(status.success(), "Desktop fixture failed");
        let saved_text = std::fs::read_to_string(&path)?;
        assert_eq!(
            saved_text.contains("relay previous pane output"),
            expected == 4
        );
        let saved: SavedWorkspace = serde_json::from_str(&saved_text)?;
        assert_eq!(saved.tabs.len(), expected);
        assert_eq!(saved.active, 2);
    }
    Ok(())
}

#[cfg(windows)]
#[test]
fn local_shell_reports_directory_and_restores_it_from_panel_info() -> anyhow::Result<()> {
    use crate::{
        terminal_core::{Session, Size},
        terminal_view::local_directory,
    };
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let folder = tempfile::tempdir()?;
    let start = folder.path().join("start");
    let project = folder.path().join("project with spaces; 50%");
    std::fs::create_dir(&start)?;
    std::fs::create_dir(&project)?;
    let same_directory = |left: &std::path::Path, right: &std::path::Path| {
        left.canonicalize()
            .ok()
            .zip(right.canonicalize().ok())
            .is_some_and(|(a, b)| a == b)
    };
    let wait_for_directory = |session: &Session, expected: &std::path::Path| {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let reported = session.try_shell_directory(None);
            if reported
                .as_deref()
                .and_then(local_directory::absolute_path)
                .as_deref()
                .is_some_and(|actual| same_directory(actual, expected))
            {
                return Ok(());
            }
            anyhow::ensure!(
                Instant::now() < deadline,
                "Shell did not report its working directory. Expected {expected:?}, reported {reported:?}"
            );
            thread::sleep(Duration::from_millis(10));
        }
    };
    let powershell_cd = format!(
        "Set-Location -LiteralPath '{}'\r",
        project.display().to_string().replace('\'', "''")
    );
    let mut shells = vec![
        (
            "cmd.exe".to_owned(),
            vec!["/d".into()],
            format!("cd /d \"{}\"\r", project.display()),
        ),
        (
            "powershell.exe".to_owned(),
            vec!["-NoProfile".into()],
            powershell_cd.clone(),
        ),
    ];
    if let Some(profile) = crate::quick_shells()
        .iter()
        .find(|profile| profile.id == "builtin-pwsh")
    {
        let (shell, _) = profile.command()?;
        shells.push((shell, vec!["-NoProfile".into()], powershell_cd));
    }
    for (shell, args, change) in shells {
        let open = |cwd: &std::path::Path| {
            let mut args = args.clone();
            let mut env = std::env::vars().collect();
            local_directory::configure_shell(&shell, &mut args, &mut env);
            Session::open_with_transcript(
                shell.clone(),
                args,
                cwd.to_string_lossy().into_owned(),
                Size::checked(100, 28)?,
                100,
                Some(env),
                None,
            )
        };
        let session = open(&start)?;
        wait_for_directory(&session, &start)?;
        session.input(change)?;
        wait_for_directory(&session, &project)?;

        let mut profile = crate::Profiles::default().default_profile().clone();
        profile.cwd = Some(start.clone());
        let report = session
            .shell_directory()
            .and_then(|report| local_directory::absolute_path(&report));
        let info = serde_json::json!({ "profile": profile.id, "cwd": report });
        assert_eq!(
            local_directory::panel_profile(&info),
            Some(profile.id.as_str())
        );
        assert_eq!(
            local_directory::panel_profile(&serde_json::json!(profile.id)),
            Some(profile.id.as_str())
        );
        local_directory::restore_working_directory(&mut profile, &info);
        assert!(same_directory(profile.cwd.as_deref().unwrap(), &project));
        let restored = open(profile.cwd.as_ref().unwrap())?;
        wait_for_directory(&restored, &project)?;
        local_directory::restore_working_directory(
            &mut profile,
            &serde_json::json!({ "cwd": folder.path().join("deleted") }),
        );
        assert!(same_directory(profile.cwd.as_deref().unwrap(), &project));
    }
    Ok(())
}
