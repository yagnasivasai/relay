use super::*;

#[derive(Default)]
struct CommandProbe {
    target: String,
    saved: bool,
    timestamp: std::cell::RefCell<Option<String>>,
    point: std::cell::Cell<Option<Point<Pixels>>>,
    answer: std::cell::Cell<Option<usize>>,
    prompts: std::cell::Cell<usize>,
}

impl Global for CommandProbe {}

pub(crate) fn track_suggestion(
    row: Div,
    command: &str,
    saved: bool,
    timestamp: Option<&String>,
    cx: &App,
) -> Div {
    let Some(probe) = cx.try_global::<CommandProbe>() else {
        return row;
    };
    if probe.target != command || probe.saved != saved {
        return row;
    }
    let timestamp = timestamp.cloned();
    row.on_children_prepainted(move |children, _, cx| {
        if let Some(probe) = cx.try_global::<CommandProbe>() {
            probe.point.set(children.first().map(Bounds::center));
            let aligned = matches!(children.as_slice(), [label, stamp]
                if label.right() <= stamp.left() && stamp.size.width > px(0.)
                    && (label.center().y - stamp.center().y).abs() <= px(1.));
            probe
                .timestamp
                .replace(timestamp.clone().filter(|_| aligned));
        }
    })
}

pub(super) fn prompt_response(text: &str, cx: &App) -> Option<usize> {
    if text != "echo relayguard shutdown\r" {
        return None;
    }
    let probe = cx.try_global::<CommandProbe>()?;
    probe.prompts.set(probe.prompts.get() + 1);
    Some(probe.answer.take().unwrap_or(0))
}

#[derive(Default)]
struct ClipboardProbe(RefCell<Option<String>>);

impl Global for ClipboardProbe {}

pub(in super::super) fn write_selection_to_clipboard(text: String, cx: &mut App) {
    if let Some(probe) = cx.try_global::<ClipboardProbe>() {
        probe.0.replace(Some(text));
    } else {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
}

fn output_lines(view: &TerminalView, expected: &str) -> usize {
    let frame = view.frame.borrow();
    let Some(viewport) = frame.viewport else {
        return 0;
    };
    frame
        .cells
        .chunks_exact(viewport.columns)
        .filter(|row| {
            let line: String = row.iter().map(|cell| cell.character).collect();
            line.trim_end() == expected
        })
        .count()
}

async fn show_suggestion(
    terminal: &Entity<TerminalView>,
    command: &str,
    saved: bool,
    answer: Option<usize>,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<()> {
    cx.update(|window, cx| {
        cx.set_global(CommandProbe {
            target: command.to_owned(),
            saved,
            answer: std::cell::Cell::new(answer),
            ..Default::default()
        });
        terminal.update(cx, |view, cx| {
            view.focus.focus(window, cx);
            view.toggle_commands(window, cx);
        });
    })?;
    crate::workspace_smoke::painted(cx).await?;
    cx.update(|window, cx| {
        let library = terminal
            .read(cx)
            .library
            .clone()
            .ok_or_else(|| anyhow::anyhow!("Command Library did not open"))?;
        library.update(cx, |library, cx| {
            library.smoke_search(saved, command, window, cx)
        });
        Ok::<_, anyhow::Error>(())
    })??;
    crate::workspace_smoke::painted(cx).await
}

async fn click_suggestion(
    terminal: &Entity<TerminalView>,
    command: &str,
    saved: bool,
    answer: Option<usize>,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<()> {
    show_suggestion(terminal, command, saved, answer, cx).await?;
    click_library_row(1, cx).await?;
    click_library_row(2, cx).await
}

async fn click_library_row(count: usize, cx: &mut AsyncWindowContext) -> anyhow::Result<()> {
    cx.update(|window, cx| {
        let position = cx
            .global::<CommandProbe>()
            .point
            .get()
            .ok_or_else(|| anyhow::anyhow!("Missing command library row"))?;
        crate::workspace_smoke::click_at(window, cx, position, count);
        Ok::<_, anyhow::Error>(())
    })??;
    crate::workspace_smoke::painted(cx).await
}

async fn recent_timestamp(
    terminal: &Entity<TerminalView>,
    command: &str,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<String> {
    show_suggestion(terminal, command, false, None, cx).await?;
    cx.update(|window, cx| {
        let stamp = cx
            .global::<CommandProbe>()
            .timestamp
            .take()
            .ok_or_else(|| {
                anyhow::anyhow!("Missing or misaligned Recent timestamp for {command}")
            })?;
        anyhow::ensure!(
            stamp.len() == 19
                && stamp.bytes().enumerate().all(|(i, b)| match i {
                    4 | 7 => b == b'-',
                    10 => b == b' ',
                    13 | 16 => b == b':',
                    _ => b.is_ascii_digit(),
                }),
            "Invalid Recent timestamp: {stamp:?}"
        );
        terminal.update(cx, |view, cx| view.toggle_commands(window, cx));
        Ok::<_, anyhow::Error>(stamp)
    })?
}

async fn verify_command_clicks(
    terminal: &Entity<TerminalView>,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<()> {
    const SAVED: &str = "echo relaysaved";
    const RECENT: &str = "echo relayrecent";
    const TEMPLATE: &str = "echo {{value}}";
    // The guard recognizes the word shutdown, but cmd only echoes the word.
    const GUARDED: &str = "echo relayguard shutdown";
    let saved = [
        SAVED,
        TEMPLATE,
        GUARDED,
        "echo relaybarrier",
        "echo {{Name}}",
    ]
    .map(String::from);
    let previous = cx.update(|_, cx| {
        publish_snippets(saved.into(), cx);
        let view = terminal.read(cx);
        view.commands.history.remember(RECENT.to_owned(), false);
        view.production
    })?;
    for (command, saved, output) in [(SAVED, true, "relaysaved"), (RECENT, false, "relayrecent")] {
        click_suggestion(terminal, command, saved, None, cx).await?;
        wait_for_terminal(terminal, cx, "Click did not submit the command", |view| {
            view.library.is_none() && at_end(view, ">") && output_lines(view, output) == 1
        })
        .await?;
    }
    let first = recent_timestamp(terminal, RECENT, cx).await?;
    // The displayed clock has one-second resolution.
    cx.background_executor()
        .timer(std::time::Duration::from_millis(1100))
        .await;
    click_suggestion(terminal, RECENT, false, None, cx).await?;
    wait_for_terminal(
        terminal,
        cx,
        "Repeated Recent command did not run",
        |view| {
            view.library.is_none() && at_end(view, ">") && output_lines(view, "relayrecent") == 2
        },
    )
    .await?;
    let second = recent_timestamp(terminal, RECENT, cx).await?;
    anyhow::ensure!(
        second > first,
        "Recent timestamp did not advance: {first} -> {second}"
    );
    println!("GPUI Recent command timestamp rendered and advanced after rerun");
    click_suggestion(terminal, "echo {{Name}}", true, None, cx).await?;
    cx.update(|window, cx| {
        terminal.update(cx, |view, cx| {
            anyhow::ensure!(
                view.library.is_some() && at_end(view, ">"),
                "Named template was submitted without its parameters"
            );
            view.toggle_commands(window, cx);
            Ok::<_, anyhow::Error>(())
        })
    })??;
    click_suggestion(terminal, TEMPLATE, true, None, cx).await?;
    cx.update(|window, cx| {
        let view = terminal.read(cx);
        let value = view
            .library
            .as_ref()
            .and_then(|library| library.read(cx).smoke_parameter())
            .ok_or_else(|| anyhow::anyhow!("Template ran before a value was supplied"))?;
        anyhow::ensure!(
            value.focus_handle(cx).is_focused(window) && value.read(cx).value().is_empty(),
            "Expected an empty focused template value"
        );
        anyhow::ensure!(
            at_end(view, ">"),
            "Template changed the prompt before submission"
        );
        Ok::<_, anyhow::Error>(())
    })??;
    // Synthetic keydowns do not reliably generate Windows text input for GPUI fields.
    cx.update(|window, cx| {
        let value = terminal
            .read(cx)
            .library
            .as_ref()
            .unwrap()
            .read(cx)
            .smoke_parameter()
            .unwrap();
        value.update(cx, |field, cx| field.set_value("relaytemplate", window, cx));
    })?;
    crate::workspace_smoke::painted(cx).await?;
    click_library_row(2, cx).await?;
    wait_for_terminal(terminal, cx, "Expanded template did not execute", |view| {
        view.library.is_none() && at_end(view, ">") && output_lines(view, "relaytemplate") == 1
    })
    .await?;
    cx.update(|_, cx| terminal.update(cx, |view, _| view.production = true))?;
    for answer in [0, 1] {
        click_suggestion(terminal, GUARDED, true, Some(answer), cx).await?;
        cx.update(|_, cx| {
            let probe = cx.global::<CommandProbe>();
            anyhow::ensure!(
                probe.prompts.get() == 1 && probe.answer.get().is_none(),
                "Expected exactly one production confirmation"
            );
            Ok::<_, anyhow::Error>(())
        })??;
        if answer == 0 {
            // A subsequent command is a FIFO barrier for the cancelled input.
            click_suggestion(terminal, "echo relaybarrier", true, None, cx).await?;
            wait_for_terminal(
                terminal,
                cx,
                "Shell did not resume after cancellation",
                |view| at_end(view, ">") && output_lines(view, "relaybarrier") == 1,
            )
            .await?;
            cx.update(|_, cx| {
                anyhow::ensure!(
                    output_lines(terminal.read(cx), "relayguard shutdown") == 0,
                    "Cancelled command ran"
                );
                Ok::<_, anyhow::Error>(())
            })??;
        } else {
            wait_for_terminal(terminal, cx, "Confirmed command did not run", |view| {
                at_end(view, ">") && output_lines(view, "relayguard shutdown") == 1
            })
            .await?;
        }
    }
    cx.update(|_, cx| {
        terminal.update(cx, |view, _| view.production = previous);
        cx.remove_global::<CommandProbe>();
    })?;
    println!(
        "GPUI Saved and Recent command clicks, template entry and production Cancel/Continue passed"
    );
    Ok(())
}

async fn verify_wrapped_sso(
    terminal: &Entity<TerminalView>,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<()> {
    use crate::workspace_smoke::BrowserProbe;
    let columns = cx
        .update(|_, cx| terminal.read(cx).frame.borrow().viewport.map(|v| v.columns))?
        .ok_or_else(|| anyhow::anyhow!("Missing terminal viewport for AWS smoke"))?;
    let url = format!(
        "https://oidc.us-east-1.amazonaws.com/authorize?client_id={}&state=fixture",
        "x".repeat(columns)
    );
    cx.update(|_, cx| {
        cx.set_global(BrowserProbe::default());
        terminal.update(cx, |view, cx| {
            // Use cmd.exe to emit the URL through ConPTY, including a real soft wrap.
            view.send(format!("echo If the browser does not open, open the following URL:&echo {}&echo relayawsdone\r", url.replace('&', "^&")), cx);
        });
    })?;
    wait_for_terminal(terminal, cx, "AWS fixture did not finish", |view| {
        at_end(view, ">") && output_lines(view, "relayawsdone") == 1
    })
    .await?;
    // Go straight to ConPTY so another Enter cannot reset the browser guard.
    cx.update(|_, cx| {
        let session = terminal
            .read(cx)
            .session
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Missing AWS smoke shell"))?;
        anyhow::ensure!(
            session.input("echo relayawsagain\r".into())?,
            "AWS smoke input queue full"
        );
        Ok::<_, anyhow::Error>(())
    })??;
    wait_for_terminal(terminal, cx, "AWS repaint fixture did not finish", |view| {
        at_end(view, ">") && output_lines(view, "relayawsagain") == 1
    })
    .await?;
    cx.update(|_, cx| {
        let requests = cx.remove_global::<BrowserProbe>().0.into_inner();
        anyhow::ensure!(
            requests == [url],
            "Expected exactly one complete wrapped AWS browser request, got {} requests",
            requests.len()
        );
        Ok::<_, anyhow::Error>(())
    })??;
    println!("GPUI wrapped AWS SSO link opened exactly once");
    Ok(())
}

async fn verify_scrollback_and_link(
    terminal: &Entity<TerminalView>,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<()> {
    const URL: &str = "https://example.test/relay-scroll-marker";
    cx.update(|window, cx| {
        cx.set_global(crate::workspace_smoke::BrowserProbe::default());
        terminal.update(cx, |view, cx| {
            view.focus.focus(window, cx);
            view.send(format!("echo {URL}\r"), cx);
        });
    })?;
    wait_for_terminal(terminal, cx, "Link fixture did not print", |view| {
        output_lines(view, URL) == 1
    })
    .await?;
    cx.update(|window, cx| {
        let target = {
            let frame = terminal.read(cx).frame.borrow();
            let view = frame.viewport.unwrap();
            let row = frame
                .cells
                .chunks_exact(view.columns)
                .position(|row| {
                    row.iter()
                        .map(|cell| cell.character)
                        .take(URL.len())
                        .eq(URL.chars())
                })
                .ok_or_else(|| anyhow::anyhow!("Missing link row"))?;
            let origin = frame.bounds.unwrap().origin;
            let cell = frame.typography.cell;
            point(
                origin.x + cell.width * 2.5,
                origin.y + cell.height * (row as f32 + 0.5),
            )
        };
        crate::workspace_smoke::click_kubernetes_control(target, window, cx);
        let requests = cx
            .remove_global::<crate::workspace_smoke::BrowserProbe>()
            .0
            .into_inner();
        anyhow::ensure!(
            requests == [URL],
            "Terminal link did not request the expected browser URL"
        );
        terminal.update(cx, |view, cx| {
            view.send(
                "for /L %i in (1,1,150) do @echo relay filler %i\recho relayscrollend\r".into(),
                cx,
            );
        });
        Ok::<_, anyhow::Error>(())
    })??;
    wait_for_terminal(terminal, cx, "Scrollback fixture did not finish", |view| {
        at_end(view, ">")
            && output_lines(view, "relayscrollend") == 1
            && output_lines(view, URL) == 0
    })
    .await?;
    crate::connections_smoke::press(cx, &["ctrl-f"]).await?;
    cx.update(|window, cx| {
        let view = terminal.read(cx);
        anyhow::ensure!(view.search_open, "Terminal search did not open");
        let search = view.search.clone();
        search.update(cx, |field, cx| {
            field.set_value("relay filler ", window, cx);
            cx.emit(InputEvent::Change);
        });
        Ok::<_, anyhow::Error>(())
    })??;
    wait_for_terminal(
        terminal,
        cx,
        "Find did not count scrollback matches",
        |view| view.search_results.total >= 150 && view.search_results.index == 0,
    )
    .await?;
    for (key, expected) in [("up", 1), ("down", 0), ("down", -1), ("up", 0)] {
        crate::connections_smoke::press(cx, &[key]).await?;
        wait_for_terminal(
            terminal,
            cx,
            "Search arrow did not select the expected occurrence",
            |view| {
                let results = &view.search_results;
                results.total >= 150
                    && results.index
                        == if expected == -1 {
                            results.total - 1
                        } else {
                            expected as usize
                        }
                    && view.frame.borrow().search_hits.contains(&2)
            },
        )
        .await?;
    }
    cx.update(|window, cx| {
        let search = terminal.read(cx).search.clone();
        search.update(cx, |field, cx| field.set_value(URL, window, cx));
        Ok::<_, anyhow::Error>(())
    })??;
    crate::connections_smoke::press(cx, &["enter"]).await?;
    wait_for_terminal(
        terminal,
        cx,
        "Search did not reveal the link in scrollback",
        |view| {
            view.frame
                .borrow()
                .viewport
                .is_some_and(|view| view.display_offset > 0)
                && output_lines(view, URL) == 1
                && view
                    .frame
                    .borrow()
                    .search_hits
                    .iter()
                    .filter(|&&hit| hit == 2)
                    .count()
                    >= URL.len()
        },
    )
    .await?;
    // Find leaves space for its controls. Align the output row with the first
    // cell before the selection fixture starts its drag from the top left.
    let history_offset = cx.update(|_, cx| {
        let frame = terminal.read(cx).frame.borrow();
        let viewport = frame.viewport.expect("terminal viewport");
        let row = frame
            .cells
            .chunks_exact(viewport.columns)
            .position(|row| {
                row.iter()
                    .map(|cell| cell.character)
                    .take(URL.len())
                    .eq(URL.chars())
            })
            .ok_or_else(|| anyhow::anyhow!("Search did not show the link output"))?;
        Ok::<_, anyhow::Error>(viewport.display_offset - row)
    })??;
    crate::connections_smoke::press(cx, &["escape"]).await?;
    cx.update(|_, cx| {
        anyhow::ensure!(
            terminal.read(cx).frame.borrow().search_hits.is_empty(),
            "Esc left scrollback highlights visible"
        );
        terminal.update(cx, |view, cx| {
            view.scroll(
                super::super::ScrollRequest::Offset(history_offset as u32),
                cx,
            );
        });
        Ok::<_, anyhow::Error>(())
    })??;
    wait_for_terminal(
        terminal,
        cx,
        "Selection fixture did not reach the link row",
        |view| {
            view.frame
                .borrow()
                .viewport
                .is_some_and(|grid| grid.display_offset == history_offset)
        },
    )
    .await?;
    verify_selection_scroll(terminal, URL, true, cx).await?;
    cx.update(|_, cx| {
        terminal.update(cx, |view, cx| {
            view.scroll(
                super::super::ScrollRequest::Offset(history_offset as u32),
                cx,
            );
        });
    })?;
    wait_for_terminal(
        terminal,
        cx,
        "Scrollback did not return to the selection start",
        |view| {
            view.frame
                .borrow()
                .viewport
                .is_some_and(|grid| grid.display_offset == history_offset)
        },
    )
    .await?;
    verify_selection_scroll(terminal, URL, false, cx).await?;
    println!("GPUI terminal link opened once and scrollback search revealed its row");

    for (letters, enter, suffix, message) in [
        ("", true, ">", "Enter did not reveal the live prompt"),
        ("x", false, ">x", "Typing did not reveal the live prompt"),
    ] {
        cx.update(|window, cx| {
            terminal.update(cx, |view, cx| {
                view.focus.focus(window, cx);
                view.scroll(super::super::ScrollRequest::Offset(u32::MAX), cx);
            });
        })?;
        wait_for_terminal(terminal, cx, "Terminal did not scroll to the top", |view| {
            view.frame.borrow().viewport.is_some_and(|grid| {
                grid.history_size > 0 && grid.display_offset == grid.history_size
            })
        })
        .await?;
        type_letters(cx, letters, enter)?;
        wait_for_terminal(terminal, cx, message, |view| {
            view.frame
                .borrow()
                .viewport
                .is_some_and(|grid| grid.display_offset == 0)
                && at_end(view, suffix)
        })
        .await?;
    }
    crate::connections_smoke::press(cx, &["backspace"]).await?;
    wait_for_terminal(
        terminal,
        cx,
        "Could not clear the typed test character",
        |view| at_end(view, ">"),
    )
    .await?;
    println!("GPUI Enter and typing returned from the top of scrollback to the live prompt");
    Ok(())
}

async fn verify_selection_scroll(
    terminal: &Entity<TerminalView>,
    first_line: &str,
    wheel: bool,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<()> {
    crate::workspace_smoke::painted(cx).await?;
    let (offset, rows, pointer) = cx.update(|window, cx| {
        let (offset, rows, start, pointer) = {
            let frame = terminal.read(cx).frame.borrow();
            let grid = frame.viewport.unwrap();
            let bounds = frame.bounds.unwrap();
            let cell = frame.typography.cell;
            (
                grid.display_offset,
                grid.rows,
                point(
                    bounds.left() + cell.width * 0.5,
                    bounds.top() + cell.height * 0.5,
                ),
                point(
                    bounds.left() + cell.width * 24.,
                    if wheel {
                        bounds.center().y
                    } else {
                        bounds.bottom() - px(2.)
                    },
                ),
            )
        };
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                position: start,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: pointer,
                pressed_button: Some(MouseButton::Left),
                ..Default::default()
            }),
            cx,
        );
        (offset, rows, pointer)
    })?;
    let distance = rows + 3;
    anyhow::ensure!(
        offset >= distance,
        "The selection fixture needs more than one page of scrollback"
    );
    if wheel {
        cx.update(|window, cx| {
            anyhow::ensure!(
                terminal.read(cx).selection_scroll.is_none(),
                "The wheel fixture activated edge scrolling"
            );
            for lines in std::iter::repeat_n(3, distance / 3)
                .chain([distance % 3])
                .filter(|lines| *lines > 0)
            {
                window.dispatch_event(
                    PlatformInput::Scroll(ScrollEvent {
                        position: pointer,
                        delta: ScrollDelta::Lines(point(0., -(lines as f32))),
                        ..Default::default()
                    }),
                    cx,
                );
            }
            Ok::<_, anyhow::Error>(())
        })??;
    }
    wait_for_terminal(
        terminal,
        cx,
        "Selection did not scroll down a full page",
        |view| {
            let frame = view.frame.borrow();
            let Some(grid) = frame.viewport else {
                return false;
            };
            (if wheel {
                grid.display_offset == offset - distance
            } else {
                grid.display_offset + rows < offset
            }) && grid.selection.is_some_and(|(_, end)| {
                view.cell_at(pointer)
                    .is_some_and(|index| end == grid.point_at(index))
            })
        },
    )
    .await?;
    let final_index = cx.update(|window, cx| {
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                position: pointer,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
        let view = terminal.read(cx);
        anyhow::ensure!(
            view.selection_drag.is_none(),
            "Releasing the mouse did not finish selection"
        );
        let number = if wheel {
            let index = view.cell_at(pointer).unwrap();
            let frame = view.frame.borrow();
            let columns = frame.viewport.unwrap().columns;
            let row_start = index / columns * columns;
            let line: String = frame.cells[row_start..=index]
                .iter()
                .map(|cell| cell.character)
                .collect();
            Some(
                line.trim_end()
                    .strip_prefix("relay filler ")
                    .ok_or_else(|| {
                        anyhow::anyhow!("Selection ended outside the numbered fixture: {line:?}")
                    })?
                    .parse::<usize>()?,
            )
        } else {
            None
        };
        cx.set_global(ClipboardProbe::default());
        Ok::<_, anyhow::Error>(number)
    })??;
    crate::connections_smoke::press(cx, &["ctrl-c"]).await?;
    let deadline = Instant::now() + Duration::from_secs(5);
    let copied = loop {
        crate::workspace_smoke::painted(cx).await?;
        if let Some(text) = cx.update(|_, cx| cx.global::<ClipboardProbe>().0.take())? {
            break Some(text);
        }
        if Instant::now() >= deadline {
            break None;
        }
    };
    cx.update(|_, cx| cx.remove_global::<ClipboardProbe>())?;
    let copied = copied.ok_or_else(|| anyhow::anyhow!("Ctrl+C did not produce clipboard text"))?;
    let line_number = |line: &str| line.strip_prefix("relay filler ")?.parse::<usize>().ok();
    let numbered = copied.lines().filter_map(line_number);
    anyhow::ensure!(
        copied.lines().next() == Some(first_line),
        "Ctrl+C lost the selection start"
    );
    if let Some(final_index) = final_index {
        anyhow::ensure!(
            final_index > rows
                && numbered.eq(1..=final_index)
                && copied.lines().last().and_then(line_number) == Some(final_index),
            "Ctrl+C did not copy the full wheel selection through numbered line {final_index}"
        );
    } else {
        anyhow::ensure!(
            numbered.count() > rows,
            "The bottom-edge selection did not span multiple pages"
        );
    }
    let input = if wheel {
        "mouse wheel"
    } else {
        "bottom-edge drag"
    };
    println!("GPUI {input} selection scrolled down and Ctrl+C copied across multiple pages");
    Ok(())
}

impl TerminalView {
    pub(crate) async fn verify_working_directory(
        terminal: &Entity<Self>,
        expected: &str,
        cx: &mut AsyncWindowContext,
    ) -> anyhow::Result<()> {
        wait_for_terminal(
            terminal,
            cx,
            "Explorer folder shell did not start",
            |view| at_end(view, ">"),
        )
        .await?;
        cx.update(|_, cx| {
            terminal.update(cx, |view, cx| {
                view.send("for %d in (.) do @echo %~nxd\r".into(), cx);
            })
        })?;
        wait_for_terminal(
            terminal,
            cx,
            "Shell opened outside the requested folder",
            |view| output_lines(view, expected) == 1,
        )
        .await
    }

    #[cfg(all(test, windows))]
    pub(crate) async fn verify_restart_scrollback(
        terminal: &Entity<Self>,
        restored: bool,
        cx: &mut AsyncWindowContext,
    ) -> anyhow::Result<()> {
        const MARKER: &str = "relay previous pane output";
        if restored {
            return wait_for_terminal(
                terminal,
                cx,
                "Previous output was missing from scrollback",
                |view| {
                    view.session
                        .as_ref()
                        .and_then(|session| session.find_latest(MARKER))
                        .is_some_and(|row| row > 0)
                },
            )
            .await;
        }
        wait_for_terminal(terminal, cx, "Fixture shell did not start", |view| {
            at_end(view, ">")
        })
        .await?;
        cx.update(|_, cx| {
            terminal.update(cx, |view, cx| view.send(format!("echo {MARKER}\r"), cx))
        })?;
        wait_for_terminal(
            terminal,
            cx,
            "Fixture shell did not print old output",
            |view| output_lines(view, MARKER) == 1,
        )
        .await
    }

    #[cfg(all(test, windows))]
    pub(crate) async fn verify_ssh_lifecycle(
        terminal: &Entity<Self>,
        cx: &mut AsyncWindowContext,
    ) -> anyhow::Result<Entity<crate::sftp_browser::SftpBrowser>> {
        wait_for_terminal(terminal, cx, "Loopback SSH pane did not connect", |view| {
            view.ssh.is_some()
        })
        .await?;
        cx.update(|_, cx| {
            terminal.update(cx, |view, cx| view.send("fixture-drop".into(), cx));
        })?;
        wait_for_terminal(
            terminal,
            cx,
            "SSH transport loss did not schedule a retry",
            |view| view.disconnected && view.ssh_retry.is_some(),
        )
        .await?;
        wait_for_terminal(
            terminal,
            cx,
            "SSH transport did not recover automatically",
            |view| {
                view.ssh_retry.is_none()
                    && view.broadcast_target().is_some()
                    && output_lines(view, "relay SSH fixture>") == 1
            },
        )
        .await?;
        println!("GPUI SSH transport loss automatically opened a fresh shell");
        for disconnect in [false, true] {
            cx.update(|_, cx| terminal.update(cx, |view, cx| view.toggle_health(cx)))?;
            wait_for_terminal(
                terminal,
                cx,
                "SSH health probe did not return metrics",
                |view| view.health.as_ref().is_some_and(Result::is_ok),
            )
            .await?;
            if disconnect {
                cx.update(|_, cx| terminal.read(cx).ssh.clone().unwrap().disconnect())?;
                wait_for_terminal(
                    terminal,
                    cx,
                    "SSH disconnect did not stop health sampling",
                    |view| {
                        view.disconnected
                            && view.health_task.is_none()
                            && view.health.is_none()
                            && view.ssh_retry.is_none()
                    },
                )
                .await?;
            } else {
                cx.update(|_, cx| terminal.update(cx, |view, cx| view.close_health(cx)))?;
                cx.update(|_, cx| {
                    let view = terminal.read(cx);
                    anyhow::ensure!(
                        view.health_task.is_none() && view.health.is_none(),
                        "Closing Health left polling enabled"
                    );
                    Ok::<_, anyhow::Error>(())
                })??;
            }
        }
        cx.update(|window, cx| {
            cx.set_reduce_motion(true);
            terminal.update(cx, |view, cx| view.reconnect(window, cx));
        })?;
        wait_for_terminal(
            terminal,
            cx,
            "Loopback SSH pane did not reconnect",
            |view| {
                view.broadcast_target().is_some() && output_lines(view, "relay SSH fixture>") == 1
            },
        )
        .await?;
        println!("GPUI SSH health stopped on close and disconnect, and the pane reconnected");
        cx.update(|window, cx| {
            terminal.update(cx, |view, cx| {
                view.toggle_sftp(window, cx);
                view.sftp
                    .clone()
                    .ok_or_else(|| anyhow::anyhow!("SFTP did not open after reconnect"))
            })
        })?
    }

    pub(crate) async fn prepare_split_text(
        terminal: &Entity<Self>,
        cx: &mut AsyncWindowContext,
    ) -> anyhow::Result<(usize, String)> {
        use crate::terminal_element::terminal_smoke::{SharedTextPaint, verify_shared_text};
        wait_for_terminal(
            terminal,
            cx,
            "Split shell did not reach its sized prompt",
            |view| at_end(view, ">") && sized_columns(view).is_some(),
        )
        .await?;
        cx.update(|window, cx| {
            cx.set_global(SharedTextPaint::default());
            terminal.update(cx, |view, cx| {
                view.focus.focus(window, cx);
                view.send("echo relaysplit\r".into(), cx);
                view.commands
                    .history
                    .remember("echo relaysplit".into(), false);
            });
        })?;
        wait_for_terminal(
            terminal,
            cx,
            "Split did not print the fixture output",
            |view| at_end(view, ">") && output_lines(view, "relaysplit") == 1,
        )
        .await?;
        type_letters(cx, "ec", false)?;
        wait_for_terminal(
            terminal,
            cx,
            "Split did not offer inline completion",
            |view| view.commands.suggestion().as_deref() == Some("ho relaysplit"),
        )
        .await?;
        crate::workspace_smoke::painted(cx).await?;
        cx.update(|_, cx| {
            let columns = sized_columns(terminal.read(cx))
                .ok_or_else(|| anyhow::anyhow!("Missing split shell grid size"))?;
            Ok((columns, verify_shared_text(cx)?))
        })?
    }

    pub(crate) async fn verify_timestamp_visibility(
        terminal: &Entity<Self>,
        columns: usize,
        timestamp: &str,
        cx: &mut AsyncWindowContext,
    ) -> anyhow::Result<()> {
        use crate::terminal_element::terminal_smoke::{SharedTextPaint, verify_hidden_timestamp};
        let original = cx.update(|window, cx| {
            let typography = TerminalTypography::current(cx);
            cx.set_global(
                typography.with_layout(crate::terminal_font::TerminalLayout {
                    hide_command_times: true,
                    ..typography.layout
                }),
            );
            cx.set_global(SharedTextPaint::default());
            window.refresh();
            typography
        })?;
        let hidden = async {
            crate::workspace_smoke::painted(cx).await?;
            cx.update(|_, cx| verify_hidden_timestamp(cx))?
        }
        .await;
        cx.update(|window, cx| {
            cx.set_global(original);
            window.refresh();
        })?;
        hidden?;
        Self::verify_split_text(terminal, |width| width == columns, timestamp, cx).await?;
        Ok(())
    }

    pub(crate) async fn verify_split_text(
        terminal: &Entity<Self>,
        check_columns: impl Fn(usize) -> bool,
        timestamp: &str,
        cx: &mut AsyncWindowContext,
    ) -> anyhow::Result<()> {
        use crate::terminal_element::terminal_smoke::{SharedTextPaint, verify_shared_text};

        wait_for_terminal(
            terminal,
            cx,
            "Resized split did not recover its prompt and inline suggestion",
            |view| {
                sized_columns(view).is_some_and(&check_columns)
                    && view.commands.suggestion().as_deref() == Some("ho relaysplit")
            },
        )
        .await?;
        // Start recording only after ConPTY has acknowledged the new grid size.
        cx.update(|window, cx| {
            cx.set_global(SharedTextPaint::default());
            window.refresh();
        })?;
        crate::workspace_smoke::painted(cx).await?;
        let repainted_timestamp = cx.update(|window, cx| {
            verify_shared_text(cx).map_err(|error| {
                let view = terminal.read(cx);
                let cursor = view.frame.borrow().viewport.and_then(|grid| grid.cursor);
                error.context(format!(
                    "Resized terminal cursor={cursor:?}, focused={}, selection={}, completion={:?}",
                    view.focus.is_focused(window),
                    view.has_selection(),
                    view.commands.suggestion()
                ))
            })
        })??;
        anyhow::ensure!(
            repainted_timestamp == timestamp,
            "The resized split painted a different command timestamp"
        );
        Ok(())
    }

    pub(crate) async fn verify_commands(
        terminal: &Entity<Self>,
        cx: &mut AsyncWindowContext,
    ) -> anyhow::Result<()> {
        wait_for_terminal_with_timeout(
            terminal,
            cx,
            "No fixture shell prompt",
            Duration::from_secs(15),
            |view| at_end(view, ">") && sized_columns(view).is_some(),
        )
        .await?;
        let fixture = tempfile::tempdir()?;
        let path = fixture.path().join("snippets.json");
        let saved_before = cx.update(|_, cx| saved_snippets(cx).to_vec())?;
        let saved = save_snippets(&path, SnippetChange::Add("dir /b"))?;
        anyhow::ensure!(saved == ["dir /b"]);
        let template = "echo {{value}}";
        let saved = save_snippets(&path, SnippetChange::Add(template))?;
        cx.update(|_, cx| publish_snippets(saved, cx))?;
        use crate::settings::command_library::TabSmoke;
        cx.update(|_, cx| {
            cx.set_global(TabSmoke {
                path: fixture.path().join("command-tabs.json"),
                docker: Default::default(),
            });
        })?;
        show_suggestion(terminal, template, true, None, cx).await?;
        cx.update(|_, cx| {
            anyhow::ensure!(
                cx.global::<CommandProbe>().point.get().is_some(),
                "Saved template missing from library search"
            );
            Ok::<_, anyhow::Error>(())
        })??;
        crate::connections_smoke::press(cx, &["escape"]).await?;
        cx.update(|_, cx| {
            anyhow::ensure!(
                terminal.read(cx).library.is_none(),
                "Escape did not close the library"
            );
            Ok::<_, anyhow::Error>(())
        })??;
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
        crate::connections_smoke::press(cx, &["escape"]).await?;
        wait_for_terminal(
            terminal,
            cx,
            "Could not clear the completed command",
            |view| at_end(view, ">"),
        )
        .await?;
        cx.update(|window, cx| {
            terminal.update(cx, |view, cx| {
                view.focus.focus(window, cx);
                view.toggle_commands(window, cx);
            });
        })?;
        crate::workspace_smoke::painted(cx).await?;
        cx.update(|window, cx| {
            let view = terminal.read(cx);
            anyhow::ensure!(
                view.library.is_some(),
                "Command library did not open over the terminal"
            );
            anyhow::ensure!(
                !view.focus.contains_focused(window, cx),
                "Library search did not take focus"
            );
            let position = cx
                .global::<TabSmoke>()
                .docker
                .get()
                .ok_or_else(|| anyhow::anyhow!("Docker tab not painted"))?;
            crate::workspace_smoke::click_at(window, cx, position, 1);
            Ok::<_, anyhow::Error>(())
        })??;
        crate::workspace_smoke::painted(cx).await?;
        cx.update(|window, cx| {
            anyhow::ensure!(
                terminal
                    .read(cx)
                    .library
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .docker_selected(),
                "Docker tab click failed"
            );
            crate::workspace_smoke::key_down(window, cx, Keystroke::parse("escape").unwrap());
            Ok::<_, anyhow::Error>(())
        })??;
        crate::workspace_smoke::painted(cx).await?;
        cx.update(|window, cx| {
            anyhow::ensure!(
                terminal.read(cx).library.is_none(),
                "Library did not close after Docker selection"
            );
            terminal.update(cx, |view, cx| view.toggle_commands(window, cx));
            Ok::<_, anyhow::Error>(())
        })??;
        crate::workspace_smoke::painted(cx).await?;
        cx.update(|window, cx| {
            anyhow::ensure!(
                terminal
                    .read(cx)
                    .library
                    .as_ref()
                    .is_some_and(|library| library.read(cx).docker_selected()),
                "Library did not reopen on Docker"
            );
            println!("GPUI Docker tab selection survived closing and reopening the library");
            window.dispatch_event(
                PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: Keystroke::parse("escape").unwrap(),
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
            Ok::<_, anyhow::Error>(())
        })??;
        crate::workspace_smoke::painted(cx).await?;
        cx.update(|window, cx| {
            let view = terminal.read(cx);
            anyhow::ensure!(
                view.library.is_none() && view.focus.is_focused(window),
                "Escape did not return to the originating terminal"
            );
            Ok::<_, anyhow::Error>(())
        })??;
        println!("GPUI floating command library opened and restored terminal focus on Escape");
        verify_command_clicks(terminal, cx).await?;
        cx.update(|_, cx| {
            publish_snippets(saved_before, cx);
            cx.remove_global::<TabSmoke>();
        })?;
        verify_wrapped_sso(terminal, cx).await?;
        verify_scrollback_and_link(terminal, cx).await?;
        Ok(())
    }
}

fn sized_columns(view: &TerminalView) -> Option<usize> {
    let frame = view.frame.borrow();
    let viewport = frame.viewport?;
    let bounds = frame.bounds?.size;
    let cell = frame.typography.cell;
    let columns = ((bounds.width / cell.width) as usize).clamp(2, 500);
    let rows = ((bounds.height / cell.height) as usize).clamp(1, 300);
    (viewport.columns == columns && viewport.rows == rows).then_some(columns)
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
    wait_for_terminal_with_timeout(terminal, cx, message, Duration::from_secs(5), check).await
}

async fn wait_for_terminal_with_timeout(
    terminal: &Entity<TerminalView>,
    cx: &mut AsyncWindowContext,
    message: &str,
    timeout: Duration,
    check: impl Fn(&TerminalView) -> bool,
) -> anyhow::Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
        crate::workspace_smoke::painted(cx).await?;
        if cx.update(|_, cx| check(terminal.read(cx)))? {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return cx.update(|_, cx| {
                let terminal = terminal.read(cx);
                let viewport = terminal.frame.borrow().viewport;
                anyhow::bail!(
                    "{message} after {timeout:?} (session open: {}, disconnected: {}, status: {:?}, grid: {:?}, cursor: {:?})",
                    terminal.session.is_some(),
                    terminal.disconnected,
                    terminal.status.as_deref(),
                    viewport.map(|grid| (grid.columns, grid.rows)),
                    viewport.and_then(|grid| grid.cursor)
                )
            })?;
        }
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
            crate::workspace_smoke::key_down(window, cx, keystroke);
        }
    })
}
