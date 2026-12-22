//! Shared application components composed from GPUI Kit primitives.

use gpui_kit::{
    App, Div, Entity, ParentElement, Styled,
    component::{
        ActiveTheme,
        input::{Input, InputState},
    },
    div,
};

pub(crate) fn labeled_input(label: &'static str, input: &Entity<InputState>, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(cx.theme().spacing_tokens().xs)
        .child(div().text_xs().child(label))
        .child(Input::new(input).aria_label(label))
}
