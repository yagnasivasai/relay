//! Kubernetes command output cards and session log actions.

use crate::*;

const MAX_OUTPUT_ROWS: usize = 5000;

impl Workspace {
    pub(super) fn open_kubernetes_log(run: &KubernetesRun, index: usize) -> Button {
        let path = run.log_path(index);
        Button::new("open-kube-session-log")
            .small()
            .ghost()
            .label("Open session log")
            .tooltip(if path.is_some() {
                "Open this context’s transcript in Notepad"
            } else {
                "Available after this context returns results with recording enabled"
            })
            .disabled(path.is_none())
            .on_click(move |_, window, cx| {
                if let Some(path) = &path
                    && let Err(error) = std::process::Command::new("notepad.exe").arg(path).spawn()
                {
                    drop(window.prompt(
                        PromptLevel::Warning,
                        "Could not open Kubernetes session log",
                        Some(&error.to_string()),
                        &["OK"],
                        cx,
                    ));
                }
            })
    }

    pub(crate) fn kubernetes_output_toggle(
        row: &KubernetesRunRow,
        index: usize,
        compare: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        let expanded = row.output_expanded(compare);
        let label = if expanded {
            "Hide output"
        } else {
            "Show output"
        };
        Button::new("kube-raw-output")
            .ghost()
            .when(compare, |button| {
                button
                    .xsmall()
                    .icon(Icon::new(if expanded {
                        IconName::ChevronLeft
                    } else {
                        IconName::ChevronRight
                    }))
                    .tooltip(label)
                    .accessibility_label(format!("{label} for {}", row.context))
            })
            .when(!compare, |button| {
                button
                    .small()
                    .icon(Icon::default().path(if expanded {
                        "icons/eye-off.svg"
                    } else {
                        "icons/eye.svg"
                    }))
                    .tooltip(label)
                    .accessibility_label(label)
            })
            .on_click(cx.listener(move |workspace, _, _, cx| {
                if let Some(row) = workspace
                    .kubernetes_run
                    .as_mut()
                    .and_then(|run| run.rows.get_mut(index))
                {
                    let expanded = if compare {
                        &mut row.compare_output_expanded
                    } else {
                        &mut row.single_output_expanded
                    };
                    *expanded = !*expanded;
                    cx.notify();
                }
            }))
    }

    pub(super) fn kubernetes_context_result(
        &self,
        run: &KubernetesRun,
        index: usize,
        compare: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let row = &run.rows[index];
        let expanded = row.output_expanded(compare);
        let mut content = div()
            .id("kube-result-content")
            .flex()
            .flex_col()
            .min_h_0()
            .flex_1()
            .overflow_y_scroll();
        let mut footer = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .text_xs()
            .border_t_1()
            .border_color(border);
        if let Some(checks) = row.checks.as_ref().filter(|checks| !checks.is_empty()) {
            let pods = checks.iter().find_map(|check| check.pods.as_deref());
            if let Some(pods) = pods {
                let widths = [0.18, 0.32, 0.10, 0.22, 0.10, 0.08];
                let line = |cells: [String; 6], status_color: Hsla| {
                    div()
                        .flex()
                        .items_center()
                        .w_full()
                        .border_b_1()
                        .border_color(border)
                        .px_2()
                        .py_1()
                        .children(cells.into_iter().zip(widths).enumerate().map(
                            |(index, (cell, width))| {
                                div()
                                    .w(relative(width))
                                    .min_w_0()
                                    .flex_none()
                                    .pr_1()
                                    .truncate()
                                    .text_xs()
                                    .text_color(if index == 3 {
                                        status_color
                                    } else {
                                        cx.theme().foreground
                                    })
                                    .child(cell)
                            },
                        ))
                };
                content = content.child(
                    line(
                        ["NAMESPACE", "NAME", "READY", "STATUS", "RESTARTS", "AGE"]
                            .map(str::to_owned),
                        muted,
                    )
                    .bg(cx.theme().muted),
                );
                if pods.is_empty() {
                    content = content.child(
                        div()
                            .p_2()
                            .text_sm()
                            .text_color(muted)
                            .child("No pods returned."),
                    );
                }
                for pod in pods {
                    content = content.child(
                        line(
                            [
                                pod.namespace.clone(),
                                pod.name.clone(),
                                pod.ready.clone(),
                                pod.status.clone(),
                                pod.restarts.to_string(),
                                pod.age.clone(),
                            ],
                            Self::kubernetes_status_color(pod.state, cx),
                        )
                        .font_family("Cascadia Mono"),
                    );
                }
                for (state, label) in [
                    (kubernetes::Status::Ok, "ready or completed"),
                    (kubernetes::Status::Attention, "need attention"),
                    (kubernetes::Status::Failed, "failing"),
                ] {
                    let count = pods.iter().filter(|pod| pod.state == state).count();
                    footer = footer.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_color(muted)
                            .child(
                                div()
                                    .size(px(7.))
                                    .rounded_full()
                                    .bg(Self::kubernetes_status_color(state, cx)),
                            )
                            .child(format!("{count} {label}")),
                    );
                }
            }
            if run.plan.check_count() > 1 || pods.is_none() || expanded {
                for check in checks {
                    let state = if check.failed {
                        kubernetes::Status::Failed
                    } else if check.issues {
                        kubernetes::Status::Attention
                    } else {
                        kubernetes::Status::Ok
                    };
                    let mut summary = div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .px_2()
                        .py_1()
                        .text_sm()
                        .border_b_1()
                        .border_color(border)
                        .child(
                            div().flex().flex_wrap().gap_1().child(check.label).child(
                                div()
                                    .text_color(Self::kubernetes_status_color(state, cx))
                                    .child(check.summary.clone()),
                            ),
                        );
                    if expanded {
                        let fill = checks.len() == 1
                            && pods.is_none()
                            && run.complete(row)
                            && !check.output.is_empty();
                        let output = (!check.output.is_empty()).then(|| {
                            window.use_keyed_state(
                                format!(
                                    "kube-output-{:?}-{}-{}-{fill}",
                                    run.started, index, check.index
                                ),
                                cx,
                                |window, cx| {
                                    let state = TextareaState::new(window, cx);
                                    let state = if fill {
                                        state
                                    } else {
                                        state.auto_grow(1, MAX_OUTPUT_ROWS)
                                    };
                                    state.soft_wrap(false).default_value(check.output.clone())
                                },
                            )
                        });
                        summary = summary
                            .when(fill, |summary| summary.flex_1().min_h_0())
                            .child(
                                div()
                                    .bg(cx.theme().muted)
                                    .p_1()
                                    .rounded_md()
                                    .text_xs()
                                    .font_family("Cascadia Mono")
                                    .when(fill, |panel| panel.flex().flex_col().flex_1().min_h_0())
                                    .child(div().text_color(muted).child(check.command.clone()))
                                    .children(output.as_ref().map(|output| {
                                        let text = Textarea::new(output)
                                            .readonly(true)
                                            .appearance(false)
                                            .w_full()
                                            .min_w_0()
                                            .font_family("Cascadia Mono")
                                            .text_xs()
                                            .aria_label("Kubernetes command output");
                                        if fill {
                                            div().flex_1().min_h_0().child(text.h_full())
                                        } else {
                                            div().child(text)
                                        }
                                    })),
                            );
                    }
                    content = content.child(summary);
                }
            }
        }
        if !run.complete(row) {
            content = content.child(div().p_2().text_sm().text_color(muted).child(
                if run.running() {
                    "Waiting for remaining checks…"
                } else {
                    "Some checks did not finish."
                },
            ));
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(content)
            .child(footer)
    }
}
