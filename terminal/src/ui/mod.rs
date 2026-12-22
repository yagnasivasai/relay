//! Shared application components composed from GPUI Kit primitives.

use gpui_kit::{
    Anchor, Animation, AnimationExt, AnyElement, App, Div, ElementId, Entity, IntoElement,
    ParentElement, Styled, Window,
    component::{
        ActiveTheme, WindowExt,
        input::{Input, InputState},
        notification::{Notification, NotificationType},
    },
    div,
};

pub(crate) fn toast(window: &mut Window, cx: &mut App, kind: NotificationType, message: &str) {
    window.push_notification(
        Notification::from(message)
            .with_type(kind)
            .placement(Anchor::BottomRight),
        cx,
    );
}

pub(crate) fn fade_in(
    element: impl IntoElement + Styled + 'static,
    id: impl Into<ElementId>,
    cx: &App,
) -> AnyElement {
    if cx.reduce_motion() {
        element.into_any_element()
    } else {
        element
            .with_animation(
                id,
                Animation::new(std::time::Duration::from_millis(150)),
                |element, progress| element.opacity(1. - (1. - progress).powi(3)),
            )
            .into_any_element()
    }
}

pub(crate) fn labeled_input(label: &'static str, input: &Entity<InputState>, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(cx.theme().spacing_tokens().xs)
        .child(div().text_xs().child(label))
        .child(Input::new(input).aria_label(label))
}
