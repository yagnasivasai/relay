use gpui_kit::TaskExt;

use super::{
    App, AsyncWindowContext, Cell, Div, Entity, Global, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, Window, Workspace, point, px,
    workspace_smoke,
};

pub(super) const PATH_ENV: &str = "RELAY_SETTINGS_SIDEBAR_SMOKE_PATH";
const EXPECTED_ENV: &str = "RELAY_SETTINGS_SIDEBAR_SMOKE_EXPECTED";
const RESIZED: &str = "GPUI Settings sidebar resized to ";
const RESTORED: &str = "GPUI Settings sidebar width restored";

#[derive(Default)]
struct Probe(Cell<Option<(Point<Pixels>, Pixels)>>);

impl Global for Probe {}

pub(super) fn track(root: Div, cx: &App) -> Div {
    if !cx.has_global::<Probe>() {
        return root;
    }
    root.on_children_prepainted(|children, window, cx| {
        let divider = children
            .get(1)
            .filter(|_| window.viewport_size().width >= px(720.));
        cx.global::<Probe>().0.set(
            children
                .first()
                .zip(divider)
                .map(|(sidebar, divider)| (divider.center(), sidebar.size.width)),
        );
    })
}

pub(super) fn run(workspace: Entity<Workspace>, window: &mut Window, cx: &mut App) {
    cx.set_global(Probe::default());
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
    let (start, initial) = cx
        .update(|_, cx| cx.global::<Probe>().0.get())?
        .ok_or_else(|| anyhow::anyhow!("Settings sidebar divider did not render"))?;

    if let Some(expected) = std::env::var_os(EXPECTED_ENV) {
        let expected = px(expected.to_string_lossy().parse::<f32>()?);
        anyhow::ensure!(
            (initial - expected).abs() <= px(1.),
            "Reopened Settings sidebar measured {initial:?}, expected {expected:?}"
        );
        println!("{RESTORED}");
        return Ok(());
    }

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
    workspace_smoke::painted(cx).await?;
    let resized = cx
        .update(|_, cx| cx.global::<Probe>().0.get())?
        .map(|(_, width)| width)
        .ok_or_else(|| anyhow::anyhow!("Settings sidebar did not render after resizing"))?;
    anyhow::ensure!(
        resized > initial + px(16.),
        "Dragging did not widen Settings"
    );
    println!("{RESIZED}{}", f32::from(resized));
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
