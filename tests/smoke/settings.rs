use super::*;

pub(crate) async fn verify_search(
    tab: &Entity<SettingsTab>,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<()> {
    for (query, category, label) in [
        ("jump host", Category::Connections, "Saved connections"),
        ("wave speed", Category::Appearance, "Active tab animation"),
    ] {
        cx.update(|window, cx| {
            let search = tab.read(cx).search.clone();
            search.update(cx, |state, cx| {
                state.set_value(query, window, cx);
                state.focus_handle(cx).focus(window, cx);
            });
        })?;
        crate::connections_smoke::press(cx, &["enter"]).await?;
        crate::workspace_smoke::painted(cx).await?;
        anyhow::ensure!(
            cx.update(|_, cx| {
                let state = tab.read(cx);
                state.category == category
                    && state.jump == Some(label)
                    && state.search.read(cx).value().is_empty()
            })?,
            "Settings search did not jump to {label}"
        );
    }
    println!("GPUI Settings search jumps to options across categories");
    Ok(())
}
