//! Inline saved connection browser and editor.

use crate::*;

impl Workspace {
    pub(crate) fn connection_panel(
        &self,
        side_by_side: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let spacing = cx.theme().spacing_tokens();
        let border = cx.theme().border;
        let editor = self.login_editor.as_ref();
        let mut panel = div()
            .id("connection-panel")
            .key_context("ProfilesDialog")
            .track_focus(&self.profiles_focus)
            .tab_group()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .on_action(cx.listener(|view, _: &DismissProfiles, window, cx| {
                if view.profiles_open {
                    view.toggle_profiles(window, cx);
                } else if view.login_editor.take().is_some() {
                    view.login_status = None;
                    view.profiles_focus.focus(window, cx);
                    cx.notify();
                }
            }));
        if let Some(notice) = &self.import_notice {
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .border_b_1()
                    .border_color(border)
                    .child(div().flex_1().text_sm().child(notice.clone()))
                    .child(
                        Button::new("dismiss-import-notice")
                            .ghost()
                            .small()
                            .label("Dismiss")
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.clear_import_notice();
                                cx.notify();
                            })),
                    ),
            );
        }
        let mut columns = div().flex().flex_1().min_w_0().min_h_0();
        if side_by_side || editor.is_none() {
            let mut list = div()
                .id("saved-connections-list")
                .min_h_0()
                .min_w_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .p(spacing.md)
                .gap(spacing.sm)
                .when(editor.is_some(), |list| {
                    list.w(px(248.))
                        .flex_none()
                        .border_r_1()
                        .border_color(border)
                })
                .when(editor.is_none(), |list| list.flex_1())
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Saved connections"),
                );
            list = self.connection_management(list, cx);
            if editor.is_none()
                && let Some(status) = &self.login_status
            {
                list = list.child(div().text_sm().child(status.clone()));
            }
            columns = columns.child(self.connection_directory(list, cx));
        }
        if let Some(editor) = editor {
            let form = div()
                .id("connection-editor-form")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .gap(spacing.sm)
                .p(spacing.md);
            let (form, actions) = self.login_form(editor, form, cx);
            columns = columns.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(
                        div()
                            .px(spacing.md)
                            .py(spacing.sm)
                            .border_b_1()
                            .border_color(border)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if editor.ec2 || editor.iam {
                                "EC2 login"
                            } else {
                                "SSH login"
                            }),
                    )
                    .child(actions)
                    .child(form),
            );
        }
        panel.child(columns)
    }

    pub(crate) fn connection_drawer(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let width = window.viewport_size().width;
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .flex_none()
            .w((width * 0.58).clamp(px(330.), px(660.)).min(width))
            .border_l_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Connections"))
                    .child(
                        Button::new("close-profile-drawer")
                            .small()
                            .ghost()
                            .label("Close")
                            .on_click(
                                cx.listener(|view, _, window, cx| view.toggle_profiles(window, cx)),
                            ),
                    ),
            )
            .child(self.connection_panel(width >= px(1040.), cx))
    }
}
