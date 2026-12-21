use super::*;

impl TerminalView {
    pub(crate) async fn verify_commands(
        terminal: &Entity<Self>,
        cx: &mut AsyncWindowContext,
    ) -> anyhow::Result<()> {
        let fixture = tempfile::tempdir()?;
        let path = fixture.path().join("snippets.json");
        let template = "echo {{value}}";
        cx.update(|window, cx| {
            terminal.update(cx, |view, cx| {
                view.open_commands(Ok(path.clone()), window, cx);
                view.edit_snippet("dir /b", false, cx);
                view.edit_snippet(template, false, cx);
                view.toggle_commands(window, cx);
                view.open_commands(Ok(path.clone()), window, cx);
                view.commands
                    .editor
                    .as_ref()
                    .unwrap()
                    .update(cx, |field, cx| field.set_value("ech", window, cx));
                cx.notify();
            })
        })?;
        crate::connections_smoke::press(cx, &["tab"]).await?;
        cx.update(|_, cx| {
            let editor = terminal.read(cx).commands.editor.as_ref().unwrap();
            anyhow::ensure!(
                editor.read(cx).value().as_str() == template,
                "Tab did not complete saved snippet"
            );
            Ok::<_, anyhow::Error>(())
        })??;
        crate::connections_smoke::press(cx, &["escape"]).await?;
        cx.update(|_, cx| {
            anyhow::ensure!(
                terminal.read(cx).commands.editor.is_none(),
                "Escape did not close command panel"
            );
            Ok::<_, anyhow::Error>(())
        })??;
        wait_for_terminal(terminal, cx, "No fixture shell prompt", |view| {
            at_end(view, ">")
        })
        .await?;
        // Dispatch Enter in the same turn to cover delayed ConPTY echo.
        type_letters(cx, "ver", true)?;
        wait_for_terminal(terminal, cx, "Unsaved command was not learned", |view| {
            view.commands
                .history
                .read()
                .entries
                .first()
                .is_some_and(|s| s == "ver")
                && at_end(view, ">")
        })
        .await?;
        let saved: Vec<String> = crate::read_json(&path)?;
        anyhow::ensure!(
            !saved.iter().any(|s| s == "ver"),
            "Learned command leaked to snippets"
        );
        type_letters(cx, "ve", false)?;
        wait_for_terminal(terminal, cx, "Missing learned suffix", |view| {
            view.commands.suggestion().as_deref() == Some("r")
        })
        .await?;
        crate::connections_smoke::press(cx, &["tab"]).await?;
        wait_for_terminal(
            terminal,
            cx,
            "Tab did not complete learned command",
            |view| at_end(view, ">ver"),
        )
        .await?;
        println!("GPUI learned unsaved command in pane memory and completed it with Tab");
        crate::connections_smoke::press(cx, &["backspace", "backspace", "backspace"]).await?;
        wait_for_terminal(terminal, cx, "Could not clear input", |view| {
            at_end(view, ">")
        })
        .await?;
        type_letters(cx, "di", false)?;
        wait_for_terminal(terminal, cx, "Missing snippet suffix", |view| {
            view.commands.suggestion().as_deref() == Some("r /b")
        })
        .await?;
        crate::connections_smoke::press(cx, &["tab"]).await?;
        wait_for_terminal(
            terminal,
            cx,
            "Tab did not insert just the missing suffix",
            |view| at_end(view, ">dir /b"),
        )
        .await?;
        println!("GPUI terminal inline completion accepted with Tab without execution");
        Ok(())
    }
}

fn at_end(view: &TerminalView, suffix: &str) -> bool {
    let frame = view.frame.borrow();
    let Some(v) = frame.viewport else {
        return false;
    };
    v.cursor.is_some_and(|(row, col, _)| {
        col >= suffix.len()
            && frame.cells[row * v.columns + col - suffix.len()..row * v.columns + col]
                .iter()
                .map(|c| c.character)
                .eq(suffix.chars())
    })
}

async fn wait_for_terminal(
    terminal: &Entity<TerminalView>,
    cx: &mut AsyncWindowContext,
    message: &str,
    check: impl Fn(&TerminalView) -> bool,
) -> anyhow::Result<()> {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        crate::workspace_smoke::painted(cx).await?;
        if cx.update(|_, cx| check(terminal.read(cx)))? {
            return Ok(());
        }
        anyhow::ensure!(std::time::Instant::now() < deadline, "{message}");
    }
}

fn type_letters(
    cx: &mut AsyncWindowContext,
    letters: &'static str,
    enter: bool,
) -> anyhow::Result<()> {
    cx.update(|window, cx| {
        for key in (0..letters.len())
            .map(|i| &letters[i..i + 1])
            .chain(enter.then_some("enter"))
        {
            let mut keystroke = Keystroke::parse(key).unwrap();
            if key != "enter" {
                keystroke.key_char = Some(key.to_owned());
            }
            window.dispatch_event(
                PlatformInput::KeyDown(KeyDownEvent {
                    keystroke,
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
        }
    })
}
