//! Kubernetes command input, preset launcher, and dashboard shortcuts.

use crate::*;

impl Workspace {
    pub(super) fn kubernetes_toolbar(
        &self,
        running: bool,
        can_run: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let muted = cx.theme().muted_foreground;
        let workspace = cx.entity().downgrade();
        let custom_presets = self.kubernetes_custom_presets.clone();
        let presets = Button::new("kube-presets")
            .small()
            .outline()
            .label("Presets")
            .dropdown_menu(move |mut menu, window, cx| {
                let run_item = |label, plan: kubernetes::RunPlan| {
                    let workspace = workspace.clone();
                    PopupMenuItem::new(label)
                        .disabled(!can_run)
                        .on_click(move |_, _, cx| {
                            let _ = workspace.update(cx, |workspace, cx| {
                                workspace.run_kubernetes(
                                    plan.clone(),
                                    workspace.kubernetes_targets(),
                                    cx,
                                );
                            });
                        })
                };
                menu = Self::custom_kubernetes_menu(
                    menu,
                    window,
                    cx,
                    workspace.clone(),
                    custom_presets.clone(),
                    can_run,
                )
                .separator()
                .item(run_item("Quick health", kubernetes::RunPlan::Health))
                .separator();
                for preset in kubernetes::Preset::ALL {
                    menu = menu.item(run_item(
                        preset.label(),
                        kubernetes::RunPlan::Preset(preset),
                    ));
                }
                menu
            });
        let toolbar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_4()
            .py_2()
            .child(presets)
            .child(
                Button::new("kube-explorer")
                    .small()
                    .ghost()
                    .label("Resources")
                    .when(self.kubernetes_explorer_open, |button| button.primary())
                    .on_click(cx.listener(|workspace, _, window, cx| {
                        workspace.toggle_kubernetes_explorer(window, cx)
                    })),
            )
            .child(
                Button::new("kube-live-logs")
                    .small()
                    .ghost()
                    .label("Live logs")
                    .when(self.kube_logs.is_some(), |button| button.primary())
                    .on_click(cx.listener(|view, _, window, cx| view.toggle_live_logs(window, cx))),
            )
            .children(self.kubernetes_input.as_ref().map(|input| {
                let invalid = self.kubernetes_invalid;
                let suggestion = self.kubernetes_suggestion.clone();
                let command_input = input.clone();
                let field = div().flex_1().min_w_0().relative().child(
                    Input::new(input)
                        .small()
                        .bordered(!invalid)
                        .prefix(div().text_color(muted).child("kubectl"))
                        .aria_label(if invalid {
                            "Invalid kubectl command"
                        } else {
                            "Read-only kubectl command"
                        }),
                );
                let field = if invalid {
                    field
                        .border_1()
                        .border_color(cx.theme().danger)
                        .rounded_md()
                        .with_animation(
                            "invalid-kubectl-command",
                            Animation::new(Duration::from_millis(280)),
                            |field, phase| {
                                let shake = (phase * std::f32::consts::TAU * 3.).sin();
                                field.left(px(4. * (1. - phase) * shake))
                            },
                        )
                        .into_any_element()
                } else {
                    field.into_any_element()
                };
                div()
                    .flex()
                    .items_center()
                    .flex_1()
                    .min_w(px(180.))
                    .gap_1()
                    .child(field)
                    .flex_wrap()
                    .children(suggestion.map(|suggestion| {
                        div().w_full().child(
                            Button::new("apply-kubernetes-command-suggestion")
                                .xsmall()
                                .ghost()
                                .label(format!("Did you mean {suggestion}? Press Tab to accept"))
                                .on_click(move |_, window, cx| {
                                    command_input.update(cx, |input, cx| {
                                        input.set_value(suggestion.clone(), window, cx);
                                    });
                                }),
                        )
                    }))
            }))
            .child(self.kubernetes_settings_controls(running, cx));
        broadcast::plain_rows::track(toolbar, broadcast::plain_rows::Part::Toolbar, cx)
    }
}
