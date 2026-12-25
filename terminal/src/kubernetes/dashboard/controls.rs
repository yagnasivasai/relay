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
