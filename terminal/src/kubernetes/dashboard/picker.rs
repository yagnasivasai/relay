//! Kubernetes context selection, command entry, and dashboard controls.

use crate::*;

impl Workspace {
    pub(crate) fn kubernetes_picker(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let border = cx.theme().border;
        let running = self
            .kubernetes_run
            .as_ref()
            .is_some_and(KubernetesRun::running);
        let max_width = (window.viewport_size().width * 0.55).min(px(520.));
        let min_width = px(150.).min(max_width);
        let width = self.kubernetes_sidebar_width.clamp(min_width, max_width);
        let (sidebar, can_run) = self.kubernetes_sidebar(running, width, cx);
        let divider = div()
            .id("kubernetes-sidebar-divider")
            .role(Role::Splitter)
            .aria_label("Kubernetes cluster sidebar width")
            .aria_numeric_value(f64::from(f32::from(width)))
            .aria_min_numeric_value(f64::from(f32::from(min_width)))
            .aria_max_numeric_value(f64::from(f32::from(max_width)))
            .tab_index(0)
            .focus_visible(|style| style.bg(cx.theme().ring))
            .on_key_down(cx.listener(move |workspace, event: &KeyDownEvent, _, cx| {
                let delta = match event.keystroke.key.as_str() {
                    "left" => -px(16.),
                    "right" => px(16.),
                    _ => return,
                };
                workspace.kubernetes_sidebar_width = (width + delta).clamp(min_width, max_width);
                cx.stop_propagation();
                cx.notify();
            }))
            .w(px(5.))
            .flex_none()
            .border_l_1()
            .border_color(border)
            .occlude()
            .cursor_col_resize()
            .hover(|style| style.bg(cx.theme().ring))
            .on_drag(
                KubernetesSidebarDrag {
                    width,
                    start_x: Cell::new(px(0.)),
                },
                |drag, _, window, cx| {
                    drag.start_x.set(window.mouse_position().x);
                    cx.new(|_| drag.clone())
                },
            );
        let toolbar = self.kubernetes_toolbar(running, can_run, cx);
        div()
            .id("kubernetes-tab")
            .on_drag_move(cx.listener(
                move |workspace, event: &DragMoveEvent<KubernetesSidebarDrag>, _, cx| {
                    let drag = event.drag(cx);
                    workspace.kubernetes_sidebar_width = (drag.width + event.event.position.x
                        - drag.start_x.get())
                    .clamp(min_width, max_width);
                    cx.notify();
                },
            ))
            .on_drag_move(cx.listener(
                |workspace, event: &DragMoveEvent<KubernetesColumnDrag>, _, cx| {
                    if workspace.kubernetes_view.layout != KubernetesResultLayout::SideBySide
                        || !workspace.kubernetes_view.resize_columns
                    {
                        return;
                    }
                    let drag = event.drag(cx);
                    let delta = event.event.position.x - drag.start_x.get();
                    let Some(run) = &workspace.kubernetes_run else {
                        return;
                    };
                    let Some(row) = run.rows.get(drag.index) else {
                        return;
                    };
                    let widths = &mut workspace.kubernetes_column_widths;
                    // Freeze the measured flex widths once so siblings never absorb the drag.
                    let initial = match drag.initial_width.get() {
                        Some(width) => width,
                        None => {
                            let bounds = workspace.kubernetes_column_bounds.borrow();
                            let Some(column) = bounds.get(drag.index) else {
                                return;
                            };
                            for (item, rect) in run.rows.iter().zip(bounds.iter()) {
                                if !workspace
                                    .kubernetes_collapsed_contexts
                                    .contains(&item.context)
                                {
                                    widths.insert(item.context.clone(), rect.size.width);
                                }
                            }
                            drag.initial_width.set(Some(column.size.width));
                            column.size.width
                        }
                    };
                    let Some(width) = widths.get_mut(&row.context) else {
                        return;
                    };
                    let next = (initial + delta).max(MIN_KUBERNETES_COLUMN_WIDTH);
                    if *width == next {
                        return;
                    }
                    *width = next;
                    cx.notify();
                },
            ))
            .track_focus(&self.kubernetes_focus)
            .key_context("KubernetesTab")
            .on_action(
                cx.listener(|workspace, _: &FocusKubernetesCommand, window, cx| {
                    if let Some(input) = &workspace.kubernetes_input {
                        input.focus_handle(cx).focus(window, cx);
                    }
                }),
            )
            .on_action(cx.listener(|workspace, _: &RunKubernetesCommand, _, cx| {
                workspace.run_kubernetes_command(cx)
            }))
            .on_action(
                cx.listener(|workspace, _: &DismissKubernetesPanel, window, cx| {
                    if workspace.kube_logs.is_some() {
                        workspace.toggle_live_logs(window, cx);
                    } else if workspace.kubernetes_explorer_open {
                        workspace.toggle_kubernetes_explorer(window, cx);
                    } else {
                        cx.propagate();
                    }
                }),
            )
            .size_full()
            .min_h_0()
            .min_w_0()
            .child(
                div()
                    .size_full()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .child(sidebar)
                            .child(divider)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_h_0()
                                    .min_w_0()
                                    .child(toolbar)
                                    .when(self.kube_logs.is_none(), |body| {
                                        body.children(self.render_kubernetes_explorer(can_run, cx))
                                            .child(self.kubernetes_results(window, cx))
                                    })
                                    .when(self.kube_logs.is_some(), |body| {
                                        body.child(self.render_live_logs(cx))
                                    }),
                            ),
                    ),
            )
    }
}
