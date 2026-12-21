//! Dashboard settings and result visibility controls.

use crate::*;

impl Workspace {
    pub(super) fn kubernetes_settings_controls(
        &self,
        running: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let workspace = cx.entity().downgrade();
        workspace_smoke::track_kubernetes_settings(div(), cx)
            .flex()
            .items_center()
            .gap_1()
            .ml_auto()
            .child(
                Button::new("kube-refresh")
                    .small()
                    .ghost()
                    .label("Refresh")
                    .disabled(running || self.kubernetes_load.is_some())
                    .on_click(
                        cx.listener(|workspace, _, _, cx| workspace.load_kubernetes_contexts(cx)),
                    ),
            )
            .when_some(self.kubernetes_run.as_ref(), |controls, run| {
                if run.rows.len() <= 1
                    || self.kubernetes_view.layout == KubernetesResultLayout::Single
                {
                    return controls.children(
                        run.rows
                            .get(run.active)
                            .filter(|row| {
                                row.checks.as_ref().is_some_and(|checks| !checks.is_empty())
                            })
                            .map(|row| Self::kubernetes_output_toggle(row, run.active, false, cx)),
                    );
                }
                let show = !run.rows.iter().any(|row| row.compare_output_expanded);
                let label = if show {
                    "Show all output"
                } else {
                    "Hide all output"
                };
                controls.child(
                    Button::new("kube-toggle-all-output")
                        .small()
                        .ghost()
                        .icon(Icon::default().path(if show {
                            "icons/eye.svg"
                        } else {
                            "icons/eye-off.svg"
                        }))
                        .tooltip(label)
                        .accessibility_label(label)
                        .on_click(cx.listener(move |workspace, _, _, cx| {
                            if let Some(run) = &mut workspace.kubernetes_run {
                                for row in &mut run.rows {
                                    row.compare_output_expanded = show;
                                }
                                cx.notify();
                            }
                        })),
                )
            })
            .child(
                Button::new("kube-settings")
                    .small()
                    .ghost()
                    .icon(Icon::new(IconName::Settings))
                    .tooltip("Kubernetes settings")
                    .dropdown_menu({
                        let settings = workspace.clone();
                        let layout = self.kubernetes_view.layout;
                        let resize = self.kubernetes_view.resize_columns;
                        let refresh_preferences = self.kubernetes_view;
                        let change = workspace.clone();
                        let reset = workspace.clone();
                        let can_reset = !self.kubeconfig_files.is_empty();
                        move |mut menu, window, cx| {
                            let change = change.clone();
                            let reset = reset.clone();
                            for (option, label) in [
                                (KubernetesResultLayout::Single, "Single context"),
                                (KubernetesResultLayout::SideBySide, "Side by side"),
                                (KubernetesResultLayout::Grid, "Grid"),
                            ] {
                                let target = settings.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(label)
                                        .checked(layout == option)
                                        .on_click(move |_, window, cx| {
                                            let _ = target.update(cx, |workspace, cx| {
                                                workspace.kubernetes_view.layout = option;
                                                workspace.save_kubernetes_view(window, cx);
                                            });
                                        }),
                                );
                            }
                            let target = settings.clone();
                            menu = menu
                                .item(
                                    PopupMenuItem::new("Resize columns")
                                        .checked(resize)
                                        .on_click(move |_, window, cx| {
                                            let _ = target.update(cx, |workspace, cx| {
                                                workspace.kubernetes_view.resize_columns =
                                                    !workspace.kubernetes_view.resize_columns;
                                                if !workspace.kubernetes_view.resize_columns {
                                                    workspace.kubernetes_column_widths.clear();
                                                }
                                                workspace.save_kubernetes_view(window, cx);
                                            });
                                        }),
                                )
                                .separator();
                            menu = kube_refresh::settings(
                                menu,
                                refresh_preferences,
                                settings.clone(),
                                window,
                                cx,
                            )
                            .separator();
                            menu = menu.item(
                                PopupMenuItem::new("Choose kubectl.exe…")
                                    .disabled(running)
                                    .on_click(move |_, window, cx| {
                                        let _ = change.update(cx, |workspace, cx| {
                                            workspace.choose_kubectl(window, cx)
                                        });
                                    }),
                            );
                            if can_reset {
                                menu = menu.item(
                                    PopupMenuItem::new("Reset kubeconfig files")
                                        .disabled(running)
                                        .on_click(move |_, window, cx| {
                                            let _ = reset.update(cx, |workspace, cx| {
                                                workspace.set_kubeconfig_files(
                                                    Vec::new(),
                                                    window,
                                                    cx,
                                                )
                                            });
                                        }),
                                );
                            }
                            menu
                        }
                    }),
            )
    }
}
