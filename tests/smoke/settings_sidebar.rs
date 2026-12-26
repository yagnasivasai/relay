use anyhow::Context as _;
use gpui_kit::TaskExt;

use super::{
    App, AsyncWindowContext, Bounds, Cell, Div, Entity, Global, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, Window, Workspace, point, px,
    workspace_smoke,
};

pub(super) const PATH_ENV: &str = "RELAY_SETTINGS_SIDEBAR_SMOKE_PATH";
const EXPECTED_ENV: &str = "RELAY_SETTINGS_SIDEBAR_SMOKE_EXPECTED";
const RESIZED: &str = "GPUI Settings sidebar resized to ";
const RESTORED: &str = "GPUI Settings sidebar width restored";

#[derive(Clone, Copy, Debug)]
pub(super) struct Layout {
    pub(super) navigation: Bounds<Pixels>,
    pub(super) divider: Option<Bounds<Pixels>>,
    pub(super) content: Bounds<Pixels>,
}

#[derive(Default)]
struct Probe(Cell<Option<Layout>>);

impl Global for Probe {}

pub(super) fn track(root: Div, cx: &App) -> Div {
    if !cx.has_global::<Probe>() {
        return root;
    }
    root.on_children_prepainted(|children, _, cx| {
        // Identify the layout by the elements actually rendered, independently of the breakpoint.
        let layout = match children.as_slice() {
            [navigation, divider, content] => Some(Layout {
                navigation: *navigation,
                divider: Some(*divider),
                content: *content,
            }),
            [navigation, content] => Some(Layout {
                navigation: *navigation,
                divider: None,
                content: *content,
            }),
            _ => None,
        };
        cx.global::<Probe>().0.set(layout);
    })
}

pub(super) fn begin(cx: &mut App) {
    cx.set_global(Probe::default());
}

pub(super) fn layout(cx: &App) -> anyhow::Result<Layout> {
    cx.global::<Probe>()
        .0
        .get()
        .ok_or_else(|| anyhow::anyhow!("Settings navigation and content did not render"))
}

pub(super) fn run(workspace: Entity<Workspace>, window: &mut Window, cx: &mut App) {
    begin(cx);
    workspace.update(cx, |view, cx| view.open_settings(window, cx));
    window
        .spawn(cx, async move |cx| {
            let result = check(cx).await;
            cx.update(|_, cx| {
                if let Err(error) = result {
                    eprintln!("GPUI Settings sidebar smoke failed: {error:#}");
                }
                cx.quit();
            })
        })
        .detach_and_log_err(cx);
}

async fn check(cx: &mut AsyncWindowContext) -> anyhow::Result<()> {
    workspace_smoke::painted(cx).await?;
    let first = cx.update(|_, cx| layout(cx))??;
    let start = first
        .divider
        .context("Settings sidebar divider did not render")?
        .center();
    let initial = first.navigation.size.width;

    if let Some(expected) = std::env::var_os(EXPECTED_ENV) {
        let expected = px(expected.to_string_lossy().parse::<f32>()?);
        anyhow::ensure!(
            (initial - expected).abs() <= px(1.),
            "Reopened Settings sidebar measured {initial:?}, expected {expected:?}"
        );
        println!("{RESTORED}");
        return Ok(());
    }

    drag(cx, start)?;
    workspace_smoke::painted(cx).await?;
    let resized = cx.update(|_, cx| layout(cx))??.navigation.size.width;
    anyhow::ensure!(
        resized > initial + px(16.),
        "Dragging did not widen Settings"
    );
    println!("{RESIZED}{}", f32::from(resized));
    Ok(())
}

pub(super) fn drag(cx: &mut AsyncWindowContext, start: Point<Pixels>) -> anyhow::Result<()> {
    cx.update(|window, cx| {
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                position: start,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
        for offset in [12., 32., 64.] {
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: start + point(px(offset), px(0.)),
                    pressed_button: Some(MouseButton::Left),
                    ..Default::default()
                }),
                cx,
            );
        }
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                position: start + point(px(64.), px(0.)),
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
    })?;
    Ok(())
}

#[cfg(test)]
#[test]
#[ignore = "requires the built Windows release and an interactive desktop"]
fn windows_settings_sidebar_width_survives_restart() -> anyhow::Result<()> {
    use crate::preferences;
    use std::path::PathBuf;

    let exe = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../target/release/relay.exe")
        .canonicalize()?;
    let profile = tempfile::tempdir()?;
    let path = profile
        .path()
        .join(preferences::SETTINGS_SIDEBAR_PREFERENCE);
    let launch = || {
        let mut command = std::process::Command::new(&exe);
        command
            .arg("--workspace-smoke")
            .env(PATH_ENV, &path)
            .env_remove(EXPECTED_ENV);
        command
    };
    let first = launch().output()?;
    let stdout = String::from_utf8_lossy(&first.stdout);
    let stderr = String::from_utf8_lossy(&first.stderr);
    anyhow::ensure!(
        first.status.success(),
        "First launch failed:\n{stdout}{stderr}"
    );
    let width = stdout
        .lines()
        .find_map(|line| line.strip_prefix(RESIZED))
        .ok_or_else(|| anyhow::anyhow!("Resize did not complete:\n{stdout}{stderr}"))?;

    let second = launch().env(EXPECTED_ENV, width).output()?;
    let stdout = String::from_utf8_lossy(&second.stdout);
    let stderr = String::from_utf8_lossy(&second.stderr);
    anyhow::ensure!(
        second.status.success() && stdout.lines().any(|line| line == RESTORED),
        "Restored width check failed:\n{stdout}{stderr}"
    );
    Ok(())
}
