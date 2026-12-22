use super::*;

pub(crate) async fn verify(cx: &mut AsyncWindowContext) -> anyhow::Result<()> {
    use appearance::TabAnimation;

    let directory = tempfile::tempdir()?;
    let path = directory.path().join(PREFERENCE);
    let (previous_motion, previous_effect) = cx.update(|_, cx| {
        let previous = cx.reduce_motion();
        let effect = *cx.global::<TabAnimation>();
        cx.set_reduce_motion(true);
        (previous, effect)
    })?;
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
        let controls = cx.update(|window, cx| open_dialog(path.clone(), window, cx))?;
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
            cx.update(|_, cx| (TabMotionSettings::current(cx), *cx.global::<TabAnimation>()))?;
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
        anyhow::ensure!(
            cx.update(|window, cx| !window.has_active_dialog(cx))?,
            "tab animation settings dialog stayed open after {control}"
        );
        let (current, committed_effect) =
            cx.update(|_, cx| (TabMotionSettings::current(cx), *cx.global::<TabAnimation>()))?;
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
