use super::*;
use crate::{DockPlacement, Workspace, WorkspaceTab, terminal_target, workspace_smoke};
use anyhow::Context as _;
use std::collections::HashMap;

#[derive(Default)]
struct Probe {
    menus: RefCell<HashMap<EntityId, Point<Pixels>>>,
    focus: RefCell<HashMap<EntityId, bool>>,
}

impl Global for Probe {}

pub(super) fn track_menu(element: Div, terminal: EntityId, cx: &App) -> Div {
    workspace_smoke::track_control(element, 0, cx, move |probe: &Probe, button| {
        if let Some(button) = button {
            probe.menus.borrow_mut().insert(terminal, button.center());
        }
    })
}

pub(crate) fn record_focus(terminal: EntityId, focused: bool, cx: &App) {
    if let Some(probe) = cx.try_global::<Probe>() {
        probe.focus.borrow_mut().insert(terminal, focused);
    }
}

fn active_pane(
    workspace: &Workspace,
    window: &Window,
    cx: &App,
) -> anyhow::Result<Entity<TerminalView>> {
    let WorkspaceTab::Terminal(tab) = &workspace.tabs[workspace.active] else {
        anyhow::bail!("Pane actions fixture needs a terminal tab");
    };
    let dock = tab.dock.read(cx);
    let (_, id, _) =
        terminal_target(dock, window, cx, tab.last_focus.as_ref()).context("No pane has focus")?;
    dock.panel(id)
        .and_then(|panel| panel.view().downcast::<TerminalView>().ok())
        .context("Missing pane")
}

async fn click_menu(
    terminal: &Entity<TerminalView>,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<()> {
    workspace_smoke::painted(cx).await?;
    cx.update(|window, cx| {
        let position = cx
            .global::<Probe>()
            .menus
            .borrow()
            .get(&terminal.entity_id())
            .copied()
            .context("Missing pane actions button")?;
        workspace_smoke::click_at(window, cx, position, 1);
        Ok(())
    })?
}

#[derive(Debug, Clone, Copy)]
enum FocusStep {
    LeftTerminal,
    RightMenu,
    RightFind,
}

// Opening a menu and focusing Find can invalidate different panes on different frames.
// Compare the rendered markers with the intended focus target in the same UI update.
async fn wait_for_focus(
    step: FocusStep,
    workspace: &Entity<Workspace>,
    left: &Entity<TerminalView>,
    right: &Entity<TerminalView>,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<()> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let expected = match step {
        FocusStep::LeftTerminal => (Some(true), Some(false)),
        FocusStep::RightMenu | FocusStep::RightFind => (Some(false), Some(true)),
    };
    loop {
        workspace_smoke::painted(cx).await?;
        let (markers, ready) = cx.update(|window, cx| {
            let marks = cx.global::<Probe>().focus.borrow();
            let markers = (
                marks.get(&left.entity_id()).copied(),
                marks.get(&right.entity_id()).copied(),
            );
            let pane = right.read(cx);
            let ready = match step {
                FocusStep::LeftTerminal => left.focus_handle(cx).is_focused(window),
                FocusStep::RightMenu => pane.pane_menu_open,
                FocusStep::RightFind => {
                    pane.search_open
                        && pane.search.focus_handle(cx).is_focused(window)
                        && active_pane(workspace.read(cx), window, cx)?.entity_id()
                            == right.entity_id()
                }
            };
            Ok::<_, anyhow::Error>((markers, ready))
        })??;
        if ready && markers == expected {
            return Ok(());
        }
        anyhow::ensure!(
            std::time::Instant::now() < deadline,
            "Pane focus timed out at {step:?}: target ready={ready}, left/right markers={markers:?}, expected={expected:?}"
        );
    }
}

pub(crate) async fn verify(
    workspace: &Entity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<()> {
    use crate::connections_smoke::press;

    let (left, right) = cx.update(|window, cx| {
        cx.set_global(Probe::default());
        let left = active_pane(workspace.read(cx), window, cx)?;
        workspace.update(cx, |view, cx| {
            view.open_default_profile(Some(crate::Placement::Right), window, cx)
        });
        let right = active_pane(workspace.read(cx), window, cx)?;
        anyhow::ensure!(
            left.entity_id() != right.entity_id(),
            "Split did not create a distinct right pane"
        );
        Ok::<_, anyhow::Error>((left, right))
    })??;
    // Let the dock mount the new pane before moving focus back to the left.
    workspace_smoke::painted(cx).await?;
    cx.update(|window, cx| left.focus_handle(cx).focus(window, cx))?;
    wait_for_focus(FocusStep::LeftTerminal, workspace, &left, &right, cx).await?;

    click_menu(&right, cx).await?;
    wait_for_focus(FocusStep::RightMenu, workspace, &left, &right, cx).await?;
    press(cx, &["down", "enter"]).await?;
    wait_for_focus(FocusStep::RightFind, workspace, &left, &right, cx).await?;
    press(cx, &["escape"]).await?;

    click_menu(&right, cx).await?;
    press(cx, &["down", "down", "down", "down", "down", "enter"]).await?;
    workspace_smoke::painted(cx).await?;
    cx.update(|window, cx| {
        let view = workspace.read(cx);
        let count = view.tabs[view.active]
            .terminal()
            .and_then(|tab| tab.dock.read(cx).layout(DockPlacement::Center))
            .map_or(0, |layout| layout.panels().count());
        anyhow::ensure!(
            count == 1 && active_pane(view, window, cx)?.entity_id() == left.entity_id(),
            "Close pane affected a different terminal"
        );
        cx.remove_global::<Probe>();
        Ok::<_, anyhow::Error>(())
    })??;
    println!("GPUI pane actions followed the menu's pane and kept keyboard focus visible");
    Ok(())
}
