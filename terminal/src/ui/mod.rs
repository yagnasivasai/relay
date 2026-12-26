//! Shared application components composed from GPUI Kit primitives.

mod controls;
pub(crate) mod tokens;
mod typography;

pub(crate) use controls::*;
pub(crate) use tokens::{Density, density, space};
pub(crate) use typography::RelayStyle;

use gpui_kit::{
    Anchor, Animation, AnimationExt, AnyElement, App, ElementId, IntoElement, Styled, Window,
    component::{
        WindowExt,
        notification::{Notification, NotificationType},
    },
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
