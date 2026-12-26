use crate::terminal_core::ssh::{CommandOutput, SshConnection};
use crate::*;

#[path = "../../../tests/smoke/plain_rows.rs"]
pub(crate) mod plain_rows;

const TARGET_LIMIT: usize = 16;
const PARALLEL_RUNS: usize = 4;

pub(crate) struct Target {
    pub(crate) id: EntityId,
    pub(crate) label: String,
    pub(crate) ssh: SshConnection,
}

struct Row {
    label: String,
    result: Option<(SharedString, SharedString)>,
}

pub(crate) struct Broadcast {
    command: Entity<InputState>,
    selected: HashSet<EntityId>,
    rows: Vec<Row>,
    task: Option<Task<()>>,
    run: usize,
    notice: Option<&'static str>,
}

impl Broadcast {
    pub(crate) fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.command.focus_handle(cx)
    }
}

impl Workspace {
    pub(crate) fn ssh_targets(&self, cx: &App) -> Vec<Target> {
        let mut targets = Vec::new();
        for (index, tab) in self.tabs.iter().enumerate() {
            let Some(tab) = tab.terminal() else { continue };
            let dock = tab.dock.read(cx);
            let Some(layout) = dock.layout(DockPlacement::Center) else {
                continue;
            };
            let mut pane = 0;
            layout.root().walk(&mut |node| {
                if let PaneRef::Tabs { panels, .. } = node.kind() {
                    for id in panels {
                        pane += 1;
                        if let Some(panel) = dock.panel(*id)
                            && let Ok(terminal) = panel.view().downcast::<TerminalView>()
                            && let Some((name, ssh)) = terminal.read(cx).broadcast_target()
                        {
                            targets.push(Target {
                                id: terminal.entity_id(),
                                label: format!("Tab {} / pane {pane} - {name}", index + 1),
                                ssh,
                            });
                        }
                    }
                }
            });
        }
        targets
    }

    pub(crate) fn toggle_broadcast(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| matches!(tab, WorkspaceTab::Broadcast(_)))
        {
            if index == self.active {
                self.close_tab(index, window, cx);
            } else {
                self.select_tab(index, window, cx);
            }
            return;
        }
        {
            self.broadcast.get_or_insert_with(|| {
                let command = cx.new(|cx| {
                    InputState::new(window, cx).placeholder("SSH command, then press Enter")
                });
                cx.subscribe_in(
                    &command,
                    window,
                    |workspace, _, event, window, cx| match event {
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false,
                        } if matches!(
                            workspace.tabs.get(workspace.active),
                            Some(WorkspaceTab::Broadcast(_))
                        ) =>
                        {
                            workspace.submit_broadcast(window, cx)
                        }
                        InputEvent::Change => cx.notify(),
                        _ => {}
                    },
                )
                .detach();
                Broadcast {
                    command,
                    selected: HashSet::new(),
                    rows: Vec::new(),
                    task: None,
                    run: 0,
                    notice: None,
                }
            });
        }
        if let Some(panel) = &self.broadcast {
            let id = panel.command.entity_id();
            self.open_tool_tab(WorkspaceTab::Broadcast(id), window, cx);
        }
    }

    fn submit_broadcast(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &self.broadcast else { return };
        let command = panel.command.read(cx).value().to_string();
        let targets: Vec<_> = self
            .ssh_targets(cx)
            .into_iter()
            .filter(|t| panel.selected.contains(&t.id))
            .collect();
        if panel.task.is_some() || !valid_command(&command) || targets.len() > TARGET_LIMIT {
            return;
        }
        let panel = self.broadcast.as_mut().expect("Broadcast panel exists");
        if targets.len() != panel.selected.len() {
            panel.notice =
                Some("A selected SSH session disconnected. Review the current selection.");
            panel
                .selected
                .retain(|id| targets.iter().any(|target| &target.id == id));
            cx.notify();
            return;
        }
        if targets.is_empty() {
            panel.notice = Some("Select at least one SSH session.");
            cx.notify();
            return;
        }
        panel.notice = None;
        panel.run += 1;
        panel.rows = targets
            .iter()
            .map(|target| Row {
                label: target.label.clone(),
                result: None,
            })
            .collect();
        let (queue, jobs) = async_channel::unbounded();
        for (index, target) in targets.into_iter().enumerate() {
            let _ = queue.try_send((index, target.ssh));
        }
        queue.close();
        let (sender, results) = async_channel::unbounded();
        let workers: Vec<_> = (0..PARALLEL_RUNS.min(panel.rows.len()))
            .map(|_| {
                let jobs = jobs.clone();
                let sender = sender.clone();
                let command = command.clone();
                cx.background_executor().spawn(async move {
                    while let Ok((index, ssh)) = jobs.recv().await {
                        if sender.is_closed() {
                            break;
                        }
                        let result = format_result(ssh.command_output(
                            &command,
                            Duration::from_secs(30),
                            32 * 1024,
                        ));
                        if sender.send((index, result)).await.is_err() {
                            break;
                        }
                    }
                })
            })
            .collect();
        drop(sender);
        panel.task = Some(cx.spawn_in(window, async move |workspace, cx| {
            let _workers = workers;
            while let Ok((index, result)) = results.recv().await {
                let _ = cx.update(|_, cx| {
                    workspace.update(cx, |workspace, cx| {
                        if let Some(panel) = &mut workspace.broadcast {
                            panel.rows[index].result = Some(result);
                            cx.notify();
                        }
                    })
                });
            }
            let _ = cx.update(|window, cx| {
                workspace.update(cx, |workspace, cx| {
                    if let Some(panel) = &mut workspace.broadcast {
                        panel.task = None;
                    }
                    crate::ui::toast(
                        window,
                        cx,
                        gpui_component::notification::NotificationType::Info,
                        "SSH broadcast finished. See the panel for each result.",
                    );
                    cx.notify();
                })
            });
        }));
        cx.notify();
    }

    pub(crate) fn render_broadcast(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let panel = self
            .broadcast
            .as_ref()
            .expect("Broadcast workspace initialized on open");
        let targets = self.ssh_targets(cx);
        let selected = targets
            .iter()
            .filter(|t| panel.selected.contains(&t.id))
            .count();
        let running = panel.task.is_some();
        let muted = cx.theme().muted_foreground;
        let mut outputs = div().flex().gap_4().flex_1().min_h_0().overflow_hidden();
        for (index, row) in panel.rows.iter().enumerate() {
            let (status, text) = row
                .result
                .clone()
                .unwrap_or_else(|| ("Waiting for output".into(), SharedString::default()));
            let header = div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(row.label.clone()),
                )
                .child(div().text_xs().text_color(muted).child(status));
            let mut column = div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(300.))
                .min_h_0()
                .gap_2()
                .child(plain_rows::track(
                    header,
                    plain_rows::Part::BroadcastHeader(index),
                    cx,
                ));
            if row.result.is_some() {
                // Create the text area on completion so its initial value is the result.
                let area = window.use_keyed_state(
                    format!("broadcast-output-{}-{index}", panel.run),
                    cx,
                    |window, cx| {
                        TextareaState::new(window, cx)
                            .soft_wrap(false)
                            .default_value(text)
                    },
                );
                column = column.child(
                    div().flex_1().min_h_0().child(
                        Textarea::new(&area)
                            .readonly(true)
                            .appearance(false)
                            .h_full()
                            .font_family("Cascadia Mono"),
                    ),
                );
            }
            outputs = outputs.child(plain_rows::track(
                column,
                plain_rows::Part::BroadcastOutput(index),
                cx,
            ));
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .p_4()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("SSH broadcast"),
                    )
                    .child(
                        Button::new("refresh-broadcast-targets")
                            .small()
                            .ghost()
                            .label("Refresh sessions")
                            .on_click(cx.listener(|_, _, _, cx| cx.notify())),
                    )
                    .child(
                        Button::new("close-broadcast")
                            .small()
                            .ghost()
                            .label("Back to terminal")
                            .on_click(cx.listener(|workspace, _, window, cx| {
                                workspace.toggle_broadcast(window, cx)
                            })),
                    ),
            )
            .child(
                div()
                    .id("broadcast-targets")
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .max_h(px(108.))
                    .overflow_y_scroll()
                    .when(targets.is_empty(), |list| {
                        list.child(
                            div()
                                .text_sm()
                                .text_color(muted)
                                .child("Open an SSH session to add a target."),
                        )
                    })
                    .children(targets.into_iter().enumerate().map(|(index, target)| {
                        let checked = panel.selected.contains(&target.id);
                        Checkbox::new(("broadcast-target", index))
                            .small()
                            .label(target.label)
                            .checked(checked)
                            .disabled(running || (!checked && selected >= TARGET_LIMIT))
                            .on_click(cx.listener(move |workspace, checked, _, cx| {
                                if let Some(panel) = &mut workspace.broadcast {
                                    if *checked {
                                        panel.selected.insert(target.id);
                                    } else {
                                        panel.selected.remove(&target.id);
                                    }
                                    cx.notify();
                                }
                            }))
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&panel.command).aria_label("SSH broadcast command")),
                    )
                    .child(div().text_sm().child(format!(
                        "{selected}/{TARGET_LIMIT} selected - {}",
                        if running { "Running" } else { "Enter to run" }
                    ))),
            )
            .children(
                panel
                    .notice
                    .map(|notice| div().text_sm().text_color(cx.theme().danger).child(notice)),
            )
            .child(
                plain_rows::track(outputs, plain_rows::Part::BroadcastColumns, cx)
                    .id("broadcast-outputs")
                    .overflow_x_scrollbar(),
            )
            .into_any_element()
    }
}

fn valid_command(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= 1024 && !text.chars().any(char::is_control)
}

fn format_result(result: anyhow::Result<CommandOutput>) -> (SharedString, SharedString) {
    match result {
        Err(error) => ("SSH error".into(), error.to_string().into()),
        Ok(output) => {
            let mut status = if output.timed_out {
                "Timed out".into()
            } else if let Some(code) = output.exit_status {
                format!("Exit {code}")
            } else {
                "No exit status".into()
            };
            if output.truncated {
                status.push_str(" - output capped");
            }
            let clean = |bytes: &[u8]| {
                String::from_utf8_lossy(bytes)
                    .chars()
                    .filter(|c| !c.is_control() || matches!(*c, '\n' | '\t'))
                    .collect::<String>()
            };
            let mut text = clean(&output.stdout);
            if !output.stderr.is_empty() {
                if !text.is_empty() {
                    text.push_str("\n\n");
                }
                text.push_str("stderr\n");
                text.push_str(&clean(&output.stderr));
            }
            (status.into(), text.into())
        }
    }
}
