//! Context filtering, selection, and run history in the dashboard sidebar.

use crate::*;

impl Workspace {
    pub(super) fn kubernetes_sidebar(
        &self,
        running: bool,
        width: Pixels,
        cx: &mut Context<Self>,
    ) -> (impl IntoElement + use<>, bool) {
        let (muted, panel, border) = {
            let theme = cx.theme();
            (theme.muted_foreground, theme.muted, theme.border)
        };
        let contexts = self
            .kubernetes_contexts
            .as_ref()
            .and_then(|result| result.as_ref().ok());
        let total = contexts.map_or(0, Vec::len);
        let selected_count = contexts
            .into_iter()
            .flatten()
            .filter(|context| self.kubernetes_selected.contains(*context))
            .count();
        let query = self
            .kubernetes_filter
            .as_ref()
            .map_or_else(String::new, |input| {
                input.read(cx).value().trim().to_lowercase()
            });
        let shown: Vec<_> = contexts
            .into_iter()
            .flatten()
            .enumerate()
            .filter(|(_, context)| query.is_empty() || context.to_lowercase().contains(&query))
            .collect();
        let selected_shown = shown
            .iter()
            .filter(|(_, context)| self.kubernetes_selected.contains(*context))
            .count();
        let hidden = selected_count - selected_shown;
        let clear_shown = !shown.is_empty() && selected_shown == shown.len();
        let selection_label = if hidden == 0 {
            format!("Clusters · {}/{total}", selected_count)
        } else {
            format!("{} selected · {hidden} hidden", selected_count)
        };
        let workspace = cx.entity().downgrade();
        let mut list = div()
            .id("kube-sidebar-clusters")
            .flex()
            .flex_col()
            .gap_1()
            .min_h_0()
            .flex_1()
            .overflow_y_scroll();
        match &self.kubernetes_contexts {
            None => {
                list = list.child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child("Reading kubeconfig…"),
                )
            }
            Some(Err(error)) => {
                list = list.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .child(error.to_string()),
                )
            }
            Some(Ok(contexts)) => {
                let statuses: HashMap<_, _> = self
                    .kubernetes_run
                    .iter()
                    .flat_map(|run| {
                        run.rows.iter().filter(|row| run.complete(row)).map(|row| {
                            (
                                row.context.as_str(),
                                kubernetes::Status::of(row.checks.as_deref()),
                            )
                        })
                    })
                    .collect();
                for &(index, context) in &shown {
                    let selected = self.kubernetes_selected.contains(context);
                    let status = statuses
                        .get(context.as_str())
                        .copied()
                        .unwrap_or(kubernetes::Status::Pending);
                    let target = context.clone();
                    let terminal_context = context.clone();
                    list = list.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .rounded_md()
                            .px_2()
                            .py_1()
                            .when(selected, |row| row.bg(panel))
                            .child(
                                div().flex_1().min_w_0().overflow_hidden().child(
                                    Checkbox::new(("kube-select", index))
                                        .label(context.clone())
                                        .checked(selected)
                                        .on_click(cx.listener(move |workspace, checked, _, cx| {
                                            if *checked {
                                                workspace
                                                    .kubernetes_selected
                                                    .insert(target.clone());
                                            } else {
                                                workspace.kubernetes_selected.remove(&target);
                                            }
                                            cx.notify();
                                        })),
                                ),
                            )
                            .child(
                                Button::new(("kube-terminal", index))
                                    .xsmall()
                                    .ghost()
                                    .label("Terminal")
                                    .on_click(cx.listener(move |workspace, _, window, cx| {
                                        workspace.new_tab(
                                            kubernetes::profile(
                                                &terminal_context,
                                                &workspace.kubectl_executable,
                                                workspace.kubeconfig.as_deref(),
                                            ),
                                            false,
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                div()
                                    .size(px(7.))
                                    .flex_none()
                                    .rounded_full()
                                    .bg(Self::kubernetes_status_color(status, cx)),
                            ),
                    );
                }
                if shown.is_empty() {
                    list = list.child(div().text_sm().text_color(muted).child(
                        if contexts.is_empty() {
                            "No Kubernetes contexts found."
                        } else {
                            "No matching clusters."
                        },
                    ));
                }
            }
        }
        let history: Vec<_> = self
            .kubernetes_history
            .iter()
            .map(|run| format!("{} · {} clusters", run.plan.label(), run.rows.len()))
            .collect();
        let sidebar = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(width)
            .min_h_0()
            .p_1()
            .gap_1()
            .children(self.kubernetes_filter.as_ref().map(|input| {
                Input::new(input)
                    .small()
                    .prefix(Icon::new(IconName::Search))
                    .cleanable(true)
                    .aria_label("Filter clusters")
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .child(div().text_xs().text_color(muted).child(selection_label))
                    .child(
                        Button::new("kube-select-all")
                            .xsmall()
                            .ghost()
                            .label(match (query.is_empty(), clear_shown) {
                                (true, true) => "Clear",
                                (true, false) => "All",
                                (false, true) => "Clear shown",
                                (false, false) => "All shown",
                            })
                            .disabled(shown.is_empty())
                            .on_click(cx.listener({
                                let shown: Vec<_> = shown
                                    .into_iter()
                                    .map(|(_, context)| context.clone())
                                    .collect();
                                move |workspace, _, _, cx| {
                                    if clear_shown {
                                        for context in &shown {
                                            workspace.kubernetes_selected.remove(context);
                                        }
                                    } else {
                                        workspace.kubernetes_selected.extend(shown.iter().cloned());
                                    }
                                    cx.notify();
                                }
                            })),
                    ),
            )
            .child(list)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .pt_1()
                    .border_t_1()
                    .border_color(border)
                    .child(
                        Button::new("add-kubeconfig")
                            .small()
                            .ghost()
                            .label("+ Add kubeconfig")
                            .disabled(running)
                            .on_click(cx.listener(|workspace, _, window, cx| {
                                workspace.add_kubeconfig_files(window, cx)
                            })),
                    )
                    .child(
                        Button::new("kube-history")
                            .small()
                            .ghost()
                            .label("History")
                            .disabled(running || history.is_empty())
                            .dropdown_menu({
                                let workspace = workspace.clone();
                                move |mut menu, _, _| {
                                    for (index, label) in history.iter().enumerate() {
                                        let workspace = workspace.clone();
                                        menu =
                                            menu.item(PopupMenuItem::new(label.clone()).on_click(
                                                move |_, _, cx| {
                                                    let _ =
                                                        workspace.update(cx, |workspace, cx| {
                                                            if index
                                                                < workspace.kubernetes_history.len()
                                                            {
                                                                let run = workspace
                                                                    .kubernetes_history
                                                                    .remove(index);
                                                                if let Some(previous) = workspace
                                                                    .kubernetes_run
                                                                    .replace(run)
                                                                {
                                                                    workspace
                                                                        .kubernetes_history
                                                                        .insert(0, previous);
                                                                }
                                                                cx.notify();
                                                            }
                                                        });
                                                },
                                            ));
                                    }
                                    menu
                                }
                            }),
                    ),
            );
        (sidebar, selected_count > 0 && !running)
    }
}
