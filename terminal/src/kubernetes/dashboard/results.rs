//! Kubernetes result tabs, comparison layouts, and output cards.

use crate::*;

impl Workspace {
    pub(crate) fn kubernetes_status_color(status: kubernetes::Status, cx: &App) -> Hsla {
        let theme = cx.theme();
        match status {
            kubernetes::Status::Pending => theme.muted_foreground,
            kubernetes::Status::Failed => theme.danger,
            kubernetes::Status::Attention => theme.warning,
            kubernetes::Status::Ok => theme.success,
        }
    }

    pub(crate) fn save_kubernetes_view(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = &self.kubernetes_view_path
            && let Err(error) = write_json(path, &self.kubernetes_view)
        {
            crate::ui::toast(
                window,
                cx,
                gpui_component::notification::NotificationType::Warning,
                &format!(
                    "Kubernetes view settings apply for this session only. Save failed: {error}"
                ),
            );
        }
        cx.notify();
    }

    fn kubernetes_column_divider(
        index: usize,
        context: &str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ring = cx.theme().ring;
        // Keep the drag target out of the column's intrinsic width on narrow windows.
        div()
            .id(("kube-column-divider", index))
            .role(Role::Splitter)
            .aria_label(format!("{context} output column width"))
            .tab_index(0)
            .focus_visible(move |style| style.bg(ring))
            .on_key_down(cx.listener(move |workspace, event: &KeyDownEvent, _, cx| {
                let delta = match event.keystroke.key.as_str() {
                    "left" => -px(16.),
                    "right" => px(16.),
                    _ => return,
                };
                let Some(run) = &workspace.kubernetes_run else {
                    return;
                };
                let Some(row) = run
                    .rows
                    .get(index)
                    .filter(|row| row.compare_output_expanded)
                else {
                    return;
                };
                let bounds = workspace.kubernetes_column_bounds.borrow();
                let Some(column) = bounds.get(index) else {
                    return;
                };
                for (item, rect) in run.rows.iter().zip(bounds.iter()) {
                    if item.compare_output_expanded {
                        workspace
                            .kubernetes_column_widths
                            .insert(item.context.clone(), rect.size.width);
                    }
                }
                workspace.kubernetes_column_widths.insert(
                    row.context.clone(),
                    (column.size.width + delta).max(MIN_KUBERNETES_COLUMN_WIDTH),
                );
                cx.stop_propagation();
                cx.notify();
            }))
            .absolute()
            .right_0()
            .top_0()
            .bottom_0()
            .w(px(6.))
            .cursor_col_resize()
            .occlude()
            .hover(move |style| style.bg(ring.opacity(0.55)))
            .on_drag(
                KubernetesColumnDrag {
                    index,
                    initial_width: Cell::new(None),
                    start_x: Cell::new(px(0.)),
                },
                move |drag, _, window, cx| {
                    drag.start_x.set(window.mouse_position().x);
                    cx.new(|_| drag.clone())
                },
            )
    }

    pub(crate) fn kubernetes_results(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let Some(run) = &self.kubernetes_run else {
            return div()
                .flex_1()
                .border_t_1()
                .border_color(border)
                .p_2()
                .text_sm()
                .text_color(muted)
                .child("Select clusters and run a check to see results here.")
                .into_any_element();
        };
        let finished = run
            .rows
            .iter()
            .map(|row| row.checks.as_ref().map_or(0, Vec::len))
            .sum::<usize>();
        let total = run.rows.len() * run.plan.check_count();
        let mut timing = run.elapsed.map_or_else(
            || format!("{finished}/{total} checks"),
            |duration| {
                if finished < total {
                    format!("Stopped · {finished}/{total} checks")
                } else {
                    format!(
                        "{} clusters · {:.1}s",
                        run.rows.len(),
                        duration.as_secs_f64()
                    )
                }
            },
        );
        if self.kubernetes_view.auto_refresh {
            if self.kube_refresh.is_some() {
                timing.push_str(&format!(
                    " | Auto {}s",
                    self.kubernetes_view.refresh_interval.seconds()
                ));
            } else {
                timing.push_str(" | Auto paused");
            }
        }
        let layout = if run.rows.len() > 1 {
            self.kubernetes_view.layout
        } else {
            KubernetesResultLayout::Single
        };
        let compare = layout != KubernetesResultLayout::Single;
        let body = match layout {
            KubernetesResultLayout::Single => self
                .kubernetes_context_result(run, run.active, false, window, cx)
                .into_any_element(),
            KubernetesResultLayout::SideBySide => {
                let column_bounds = self.kubernetes_column_bounds.clone();
                div()
                    .on_children_prepainted(move |bounds, _, _| {
                        column_bounds.replace(bounds);
                    })
                    .id("kube-results-compare")
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .children(run.rows.iter().enumerate().map(|(index, row)| {
                        let expanded = row.compare_output_expanded;
                        let can_resize = expanded && self.kubernetes_view.resize_columns;
                        div()
                            .relative()
                            .flex()
                            .min_h_0()
                            .when(expanded, |column| {
                                column.flex_1().min_w(MIN_KUBERNETES_COLUMN_WIDTH)
                            })
                            .when(!expanded, |column| {
                                column.flex_none().w(COLLAPSED_KUBERNETES_COLUMN_WIDTH)
                            })
                            .when_some(
                                self.kubernetes_column_widths
                                    .get(&row.context)
                                    .copied()
                                    .filter(|_| expanded && self.kubernetes_view.resize_columns),
                                |column, width| column.flex_none().w(width),
                            )
                            .border_r_1()
                            .border_color(border)
                            .child(
                                self.kubernetes_comparison_card(run, index, window, cx)
                                    .flex_1(),
                            )
                            .when(can_resize, |column| {
                                column.child(Self::kubernetes_column_divider(
                                    index,
                                    &run.rows[index].context,
                                    cx,
                                ))
                            })
                    }))
                    .overflow_x_scrollbar()
                    .into_any_element()
            }
            KubernetesResultLayout::Grid => self
                .kubernetes_results_grid(run, window, cx)
                .into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .border_t_1()
            .border_color(border)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .min_w_0()
                    .border_b_1()
                    .border_color(border)
                    .gap_1()
                    .px_2()
                    .when(!compare, |header| {
                        header.child(self.kubernetes_result_tabs(run, cx))
                    })
                    .when(compare, |header| header.child(div().flex_1()))
                    .child(div().text_xs().text_color(muted).flex_none().child(timing))
                    .when(!compare, |header| {
                        header.child(Self::open_kubernetes_log(run, run.active))
                    }),
            )
            .child(
                workspace_smoke::track_kubernetes_run_bar(div(), cx)
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .border_b_1()
                    .border_color(border)
                    .child(div().text_xs().text_color(muted).child(format!(
                        "{} · {}",
                        run.plan.label(),
                        run.plan.scope()
                    )))
                    .children(run.running().then(|| {
                        Button::new("stop-kubernetes")
                            .small()
                            .ghost()
                            .label("Stop")
                            .on_click(cx.listener(|workspace, _, _, cx| {
                                workspace.stop_kubernetes_checks(cx)
                            }))
                    }))
                    .children((!run.running()).then(|| {
                        Button::new("retry-kubernetes")
                            .disabled(!run.can_retry())
                            .small()
                            .ghost()
                            .label(if finished == total {
                                "Retry failed"
                            } else {
                                "Retry incomplete"
                            })
                            .on_click(cx.listener(|workspace, _, _, cx| {
                                workspace.retry_kubernetes_checks(cx)
                            }))
                    })),
            )
            .child(body)
            .into_any_element()
    }

    fn kubernetes_results_grid(
        &self,
        run: &KubernetesRun,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let sidebar_max = (window.viewport_size().width * 0.55).min(px(520.));
        let sidebar = self
            .kubernetes_sidebar_width
            .clamp(px(150.).min(sidebar_max), sidebar_max);
        let available = window.viewport_size().width - sidebar - px(5.);
        let columns = if available >= MIN_KUBERNETES_COLUMN_WIDTH * 2. + px(24.) {
            2
        } else {
            1
        };
        workspace_smoke::track_kubernetes_grid_rows(div(), cx)
            .id("kube-results-grid")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap_2()
            .p_2()
            .children(run.rows.chunks(columns).enumerate().map(|(row, contexts)| {
                workspace_smoke::track_kubernetes_grid_row(div(), cx, row)
                    .flex()
                    .flex_1()
                    .min_h(px(238.))
                    .gap_2()
                    .children(contexts.iter().enumerate().map(|(column, context)| {
                        let expanded = context.compare_output_expanded;
                        div().flex().flex_1().min_w_0().child(
                            self.kubernetes_comparison_card(
                                run,
                                row * columns + column,
                                window,
                                cx,
                            )
                            .when(expanded, |card| card.flex_1().border_1())
                            .when(!expanded, |card| {
                                card.w(COLLAPSED_KUBERNETES_COLUMN_WIDTH).max_w_full()
                            })
                            .rounded_md()
                            .border_color(cx.theme().border),
                        )
                    }))
                    .when(contexts.len() < columns, |row| row.child(div().flex_1()))
            }))
            .overflow_y_scrollbar()
    }

    fn kubernetes_comparison_card(
        &self,
        run: &KubernetesRun,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let row = &run.rows[index];
        let color = Self::kubernetes_status_color(run.status(row), cx);
        let expanded = row.compare_output_expanded;
        let header = workspace_smoke::track_kubernetes_output_toggle(div(), cx, index)
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .bg(cx.theme().muted)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(Self::kubernetes_output_toggle(row, index, true, cx))
            .child(div().size(px(7.)).flex_none().rounded_full().bg(color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .truncate()
                    .child(row.context.clone()),
            )
            .when(expanded, |header| {
                header.child(Self::open_kubernetes_log(run, index))
            });
        let content = if expanded {
            self.kubernetes_context_result(run, index, true, window, cx)
        } else {
            let summary = row
                .checks
                .as_ref()
                .and_then(|checks| checks.first())
                .map_or_else(
                    || {
                        SharedString::from(if run.running() {
                            "Waiting for checks…"
                        } else {
                            "No completed checks"
                        })
                    },
                    |check| check.summary.clone().into(),
                );
            div()
                .p_2()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(div().truncate().child(summary))
                .child(Self::open_kubernetes_log(run, index).xsmall())
        };
        div()
            .id(("kube-context-column", index))
            .flex()
            .flex_col()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .child(header)
            .child(content)
    }

    fn kubernetes_result_tabs(
        &self,
        run: &KubernetesRun,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let ring = cx.theme().ring;
        let mut tabs = div()
            .id("kube-result-tabs")
            .flex()
            .flex_1()
            .min_w_0()
            .overflow_x_scroll()
            .gap_1();
        for (index, row) in run.rows.iter().enumerate() {
            let color = Self::kubernetes_status_color(run.status(row), cx);
            let active = run.active == index;
            tabs = tabs.child(
                div()
                    .id(("kube-result-tab", index))
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .flex_none()
                    .max_w(px(210.))
                    .border_b_2()
                    .border_color(if active { ring } else { border })
                    .text_color(if active { cx.theme().foreground } else { muted })
                    .hover(|style| style.bg(cx.theme().muted))
                    .cursor_pointer()
                    .on_click(cx.listener(move |workspace, _, _, cx| {
                        if let Some(run) = &mut workspace.kubernetes_run {
                            run.active = index;
                            cx.notify();
                        }
                    }))
                    .child(div().size(px(7.)).flex_none().rounded_full().bg(color))
                    .child(div().text_sm().truncate().child(row.context.clone())),
            );
        }
        tabs
    }
}
