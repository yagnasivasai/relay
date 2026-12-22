//! Connections modal, editor fields, and focus handling.

use crate::*;
impl Workspace {
    #[inline(never)]
    pub(crate) fn profile_modal(&self, cx: &mut Context<Self>) -> AnyElement {
        let spacing = cx.theme().spacing_tokens();
        let radii = cx.theme().radius_tokens();
        let mut footer = None;
        let mut drawer = div()
            .id("profile-dialog-content")
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_y_scroll()
            .gap(spacing.sm)
            .p(spacing.md);
        if self.login_editor.is_none() {
            drawer = self.connection_management(drawer, cx);
        }
        if let Some(notice) = &self.import_notice {
            drawer = drawer.child(
                div()
                    .flex()
                    .items_center()
                    .gap(spacing.xs)
                    .child(div().flex_1().text_sm().child(notice.clone()))
                    .child(
                        Button::new("dismiss-import-notice")
                            .ghost()
                            .icon(Icon::default().path("icons/close.svg"))
                            .tooltip("Dismiss import message")
                            .accessibility_label("Dismiss import message")
                            .on_click(cx.listener(|workspace, _, _, cx| {
                                workspace.clear_import_notice();
                                cx.notify();
                            })),
                    ),
            );
        }
        if self.login_editor.is_none()
            && let Some(status) = &self.login_status
        {
            drawer = drawer.child(div().text_sm().child(status.clone()));
        }
        if let Some(editor) = &self.login_editor {
            let (form, actions) = self.login_form(editor, drawer, cx);
            drawer = form;
            footer = Some(actions);
        }
        if self.login_editor.is_none() {
            drawer = self.connection_directory(drawer, cx);
        }
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .flex_none()
            .px(spacing.md)
            .py(spacing.sm)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(
                match &self.login_editor {
                    Some(editor) if editor.ec2 || editor.iam => "EC2 login",
                    Some(_) => "SSH login",
                    None => "Connections",
                },
            ))
            .child(
                Button::new("close-profile-dialog")
                    .ghost()
                    .small()
                    .icon(Icon::default().path("icons/close.svg"))
                    .tooltip_with_action(
                        "Close connections",
                        &DismissProfiles,
                        Some("ProfilesDialog"),
                    )
                    .accessibility_label("Close connections")
                    .on_click(cx.listener(|workspace, _, window, cx| {
                        workspace.toggle_profiles(window, cx)
                    })),
            );
        div()
            .id("profile-modal-layer")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .child(crate::ui::fade_in(
                div()
                    .id("profile-modal-backdrop")
                    .absolute()
                    .inset_0()
                    .bg(black().opacity(0.55))
                    .on_click(cx.listener(|workspace, _, window, cx| {
                        workspace.toggle_profiles(window, cx)
                    })),
                "connections-backdrop",
                cx,
            ))
            .child(
                div()
                    .id("profile-modal")
                    .key_context("ProfilesDialog")
                    .track_focus(&self.profiles_focus)
                    .tab_group()
                    .occlude()
                    .on_action(cx.listener(|workspace, _: &DismissProfiles, window, cx| {
                        workspace.toggle_profiles(window, cx)
                    }))
                    .w(px(if self.login_editor.is_some() {
                        510.
                    } else {
                        420.
                    }))
                    .max_w(relative(0.92))
                    .max_h(relative(0.85))
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .rounded(radii.xl)
                    .shadow_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().popover)
                    .child(header)
                    .child(drawer)
                    .children(footer),
            )
            .into_any_element()
    }
}
