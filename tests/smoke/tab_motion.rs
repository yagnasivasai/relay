use super::*;

pub(crate) async fn verify(
    workspace: &Entity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<()> {
    use appearance::TabAnimation;

    let directory = tempfile::tempdir()?;
    let path = directory.path().join(PREFERENCE);
    let (previous_motion, previous_effect) = cx.update(|_, cx| {
        let previous = cx.reduce_motion();
        let effect = *cx.global::<TabAnimation>();
        cx.set_reduce_motion(true);
        (previous, effect)
    })?;
    let (tab, controls) = cx.update(|window, cx| {
        workspace.update(cx, |view, cx| view.open_settings(window, cx));
        let view = workspace.read(cx);
        let WorkspaceTab::Settings(tab) = &view.tabs[view.active] else {
            anyhow::bail!("Settings did not open as a tab");
        };
        anyhow::ensure!(
            view.snapshot(cx).tabs.len() < view.tabs.len(),
            "Settings appeared in the saved workspace"
        );
        let tab = tab.clone();
        let controls = tab.read(cx).motion.clone();
        controls.update(cx, |view, _| view.path = Some(path.clone()));
        Ok::<_, anyhow::Error>((tab, controls))
    })??;
    settings::tab::smoke::verify_plain_rows(workspace, &tab, cx).await?;
    settings::tab::smoke::verify_search(&tab, cx).await?;
    for (control, apply, effect, selection_keys) in [
        (
            "cancel tab animation",
            false,
            TabAnimation::Fire,
            &["down", "down", "down", "enter"][..],
        ),
        (
            "apply tab animation",
            true,
            TabAnimation::Lightning,
            &["down", "down", "down", "down", "enter"][..],
        ),
    ] {
        crate::workspace_smoke::painted(cx).await?;
        crate::connections_smoke::click(cx, "tab animation effect").await?;
        crate::connections_smoke::press(cx, selection_keys).await?;
        cx.update(|window, cx| {
            let size = controls.read(cx).size.clone();
            let speed = controls.read(cx).speed.clone();
            size.update(cx, |state, cx| state.set_value(135., window, cx));
            speed.update(cx, |state, cx| state.set_value(75., window, cx));
        })?;
        crate::workspace_smoke::painted(cx).await?;
        let (preview, committed_effect) =
            cx.update(|_, cx| (controls.read(cx).settings(cx), *cx.global::<TabAnimation>()))?;
        anyhow::ensure!(
            preview.effect == Some(effect) && preview.size == 135 && preview.speed == 75,
            "tab animation preview did not update"
        );
        anyhow::ensure!(
            committed_effect == previous_effect,
            "preview changed the saved effect"
        );
        anyhow::ensure!(
            !path.exists(),
            "tab animation preview was saved before Apply"
        );
        crate::connections_smoke::click(cx, control).await?;
        crate::workspace_smoke::painted(cx).await?;
        let (current, committed_effect) =
            cx.update(|_, cx| (controls.read(cx).settings(cx), *cx.global::<TabAnimation>()))?;
        if apply {
            let saved: TabMotionSettings = read_json(&path)?;
            anyhow::ensure!(
                saved.effect == Some(effect)
                    && committed_effect == effect
                    && saved.size == 135
                    && saved.speed == 75
                    && current.size == 135
                    && current.speed == 75,
                "Apply did not save the effect and both slider values"
            );
        } else {
            anyhow::ensure!(
                !path.exists()
                    && committed_effect == previous_effect
                    && current.size == 100
                    && current.speed == 100,
                "Cancel did not restore the previous tab animation settings"
            );
        }
    }
    cx.update(|window, cx| {
        workspace.update(cx, |view, cx| view.close_tab(view.active, window, cx));
        cx.set_global(previous_effect);
        cx.set_global(TabMotionSettings::default());
        cx.set_reduce_motion(previous_motion);
        window.refresh();
    })?;
    println!(
        "GPUI animation settings preview the effect and sliders, Cancel restores them, and Apply saves them together"
    );
    Ok(())
}
