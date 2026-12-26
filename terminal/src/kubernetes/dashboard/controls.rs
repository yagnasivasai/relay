//! Dashboard settings and result visibility controls.

use crate::ui::RelayStyle as _;
use crate::*;

impl Workspace {
    pub(super) fn kubernetes_settings_controls(
        &self,
        running: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let workspace = cx.entity().downgrade();
        let timing = self
            .kubernetes_run
            .as_ref()
            .map(|run| self.kubernetes_run_timing(run));
        let muted = cx.theme().muted_foreground;
        workspace_smoke::track_kubernetes_settings(div(), timing.as_deref(), cx)
            .flex()
            .items_center()
            .gap(ui::space::XS)
            .ml_auto()
            .children(timing.map(|label| {
                div()
                    .caption_text()
                    .text_color(muted)
                    .flex_none()
                    .child(label)
            }))
            .child(
                ui::button("kube-settings")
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
                        let can_reload = !running && self.kubernetes_load.is_none();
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
                            let target = settings.clone();
                            menu.item(
                                PopupMenuItem::new("Reload contexts")
                                    .disabled(!can_reload)
                                    .on_click(move |_, _, cx| {
                                        let _ = target.update(cx, |view, cx| {
                                            view.load_kubernetes_contexts(cx)
                                        });
                                    }),
                            )
                        }
                    }),
            )
    }

    fn kubernetes_run_timing(&self, run: &KubernetesRun) -> String {
        let (finished, total) = run.check_progress();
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
        timing
    }
}
