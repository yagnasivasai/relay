//! Kubernetes result tabs, comparison layouts, and output cards.

use crate::broadcast::plain_rows;
use crate::ui::RelayStyle as _;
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
                let Some(row) = run.rows.get(index) else {
                    return;
                };
                let bounds = workspace.kubernetes_column_bounds.borrow();
                let Some(column) = bounds.get(index) else {
                    return;
                };
                for (item, rect) in run.rows.iter().zip(bounds.iter()) {
                    if !workspace
                        .kubernetes_collapsed_contexts
                        .contains(&item.context)
                    {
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
        let muted = cx.theme().muted_foreground;
        let Some(run) = &self.kubernetes_run else {
            return div()
                .flex_1()
                .px(ui::density(cx).page())
                .py(ui::space::XS)
                .body_text(cx)
                .text_color(muted)
                .child("Select clusters and run a check to see results here.")
                .into_any_element();
        };
        let (finished, total) = run.check_progress();
        let layout = if run.rows.len() > 1 {
            self.kubernetes_view.layout
        } else {
            KubernetesResultLayout::Single
        };
        let compare = layout != KubernetesResultLayout::Single;
        let active_collapsed = self
            .kubernetes_collapsed_contexts
            .contains(&run.rows[run.active].context);
        let body = match layout {
            KubernetesResultLayout::Single if active_collapsed => div().flex_1().into_any_element(),
            KubernetesResultLayout::Single => self
                .kubernetes_context_result(run, run.active, window, cx)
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
                        let collapsed = self.kubernetes_collapsed_contexts.contains(&row.context);
                        let can_resize = !collapsed && self.kubernetes_view.resize_columns;
                        div()
                            .relative()
                            .flex()
                            .min_h_0()
                            .when(collapsed, |column| {
                                column.flex_none().w(px(180.)).items_start()
                            })
                            .when(!collapsed, |column| {
                                column.flex_1().min_w(MIN_KUBERNETES_COLUMN_WIDTH)
                            })
                            .when_some(
                                self.kubernetes_column_widths
                                    .get(&row.context)
                                    .copied()
                                    .filter(|_| can_resize),
                                |column, width| column.flex_none().w(width),
                            )
                            .when(can_resize, |column| {
                                column.border_r_1().border_color(cx.theme().border)
                            })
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
            .gap(ui::space::SM)
            .when(!compare, |results| {
                results.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .min_w_0()
                        .gap(ui::space::SM)
                        .px(ui::density(cx).page())
                        .child(self.kubernetes_result_tabs(run, cx))
                        .child(self.kubernetes_context_panel_toggle(run, run.active, cx))
                        .when(!active_collapsed, |header| {
                            header.child(Self::open_kubernetes_log(run, run.active))
                        }),
                )
            })
            .child(
                workspace_smoke::track_kubernetes_run_bar(div(), cx)
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(ui::space::SM)
                    .px(ui::density(cx).page())
                    .py(ui::space::XS)
                    .child(div().caption_text().text_color(muted).child(format!(
                        "{} · {}",
                        run.plan.label(),
                        run.plan.scope()
                    )))
                    .children(run.running().then(|| {
                        ui::button("stop-kubernetes")
                            .ghost()
                            .label("Stop")
                            .on_click(cx.listener(|workspace, _, _, cx| {
                                workspace.stop_kubernetes_checks(cx)
                            }))
                    }))
                    .children((!run.running()).then(|| {
                        ui::button("retry-kubernetes")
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
            .gap(ui::space::SM)
            .p(ui::space::SM)
            .children(run.rows.chunks(columns).enumerate().map(|(row, contexts)| {
                let any_expanded = contexts
                    .iter()
                    .any(|item| !self.kubernetes_collapsed_contexts.contains(&item.context));
                workspace_smoke::track_kubernetes_grid_row(div(), cx, row)
                    .flex()
                    .when(any_expanded, |row| row.flex_1().min_h(px(238.)))
                    .when(!any_expanded, |row| row.flex_none())
                    .gap(ui::space::SM)
                    .children(contexts.iter().enumerate().map(|(column, item)| {
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .when(
                                self.kubernetes_collapsed_contexts.contains(&item.context),
                                |cell| cell.items_start(),
                            )
                            .child(
                                self.kubernetes_comparison_card(
                                    run,
                                    row * columns + column,
                                    window,
                                    cx,
                                )
                                .flex_1(),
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
        let collapsed = self.kubernetes_collapsed_contexts.contains(&row.context);
        let color = Self::kubernetes_status_color(run.status(row), cx);
        let header = div()
            .flex()
            .items_center()
            .gap(ui::space::XS)
            .px(ui::space::SM)
            .py(ui::space::XS)
            .font_weight(FontWeight::SEMIBOLD)
            .child(div().size(px(7.)).flex_none().rounded_full().bg(color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .body_text(cx)
                    .truncate()
                    .child(row.context.clone()),
            )
            .child(self.kubernetes_context_panel_toggle(run, index, cx))
            .when(!collapsed, |header| {
                header.child(Self::open_kubernetes_log(run, index))
            });
        let card = div()
            .flex()
            .flex_col()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .child(plain_rows::track(
                header,
                plain_rows::Part::ContextHeader(index),
                cx,
            ))
            .when(!collapsed, |card| {
                card.child(self.kubernetes_context_result(run, index, window, cx))
            });
        plain_rows::track(card, plain_rows::Part::ContextCard(index), cx)
            .id(("kube-context-column", index))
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
            .gap(ui::space::XS);
        for (index, row) in run.rows.iter().enumerate() {
            let color = Self::kubernetes_status_color(run.status(row), cx);
            let active = run.active == index;
            tabs = tabs.child(
                div()
                    .id(("kube-result-tab", index))
                    .flex()
                    .items_center()
                    .gap(ui::space::XS)
                    .px(ui::space::SM)
                    .py(ui::space::XS)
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
                    .child(div().body_text(cx).truncate().child(row.context.clone())),
            );
        }
        tabs
    }
}
