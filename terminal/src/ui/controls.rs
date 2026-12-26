//! Native controls own the theme's focus, disabled, hover, selection and error states.
use super::{RelayStyle, density, space, tokens};
use gpui_kit::{
    App, Div, ElementId, Entity, ParentElement, Styled,
    component::{
        ActiveTheme, Icon, IconName, Sizable, Size,
        button::Button,
        checkbox::Checkbox,
        input::{Input, InputState},
        switch::Switch,
    },
    div,
};

// Native sizing keeps input padding, placeholder baselines and button geometry
// in sync with the installed component kit, including Windows display scaling.
const CONTROL_SIZE: Size = Size::Small;

pub(crate) fn button(id: impl Into<ElementId>) -> Button {
    Button::new(id)
        .with_size(CONTROL_SIZE)
        .rounded(tokens::CONTROL_RADIUS)
}

pub(crate) fn checkbox(id: impl Into<ElementId>) -> Checkbox {
    Checkbox::new(id).with_size(CONTROL_SIZE)
}

pub(crate) fn switch(id: impl Into<ElementId>) -> Switch {
    Switch::new(id).with_size(CONTROL_SIZE)
}

pub(crate) fn input(state: &Entity<InputState>) -> Input {
    Input::new(state).with_size(CONTROL_SIZE)
}

pub(crate) fn search(state: &Entity<InputState>, label: &'static str) -> Input {
    input(state)
        .prefix(Icon::new(IconName::Search).size(tokens::SEARCH_ICON))
        .aria_label(label)
}

pub(crate) fn field(label: &'static str, state: &Entity<InputState>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(space::XS)
        .child(div().field_label().child(label))
        .child(input(state).aria_label(label))
}

pub(crate) fn helper(cx: &App) -> Div {
    div().body_text(cx).text_color(cx.theme().muted_foreground)
}

pub(crate) fn toolbar(cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(density(cx).control_gap())
}

pub(crate) fn page(cx: &App) -> Div {
    stack(cx).flex_1().min_h_0().min_w_0().p(density(cx).page())
}

pub(crate) fn list_row(cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .min_h(density(cx).row_height())
        .gap(density(cx).control_gap())
        .py(space::XS)
}

pub(crate) fn column_heading(cx: &App) -> Div {
    list_row(cx).section_heading(cx)
}

/// Content sections are plain by default. Framing belongs to the containing pane.
pub(crate) fn stack(cx: &App) -> Div {
    div().flex().flex_col().gap(density(cx).section_gap())
}

pub(crate) fn table_row(cx: &App) -> Div {
    // Column widths are supplied by the table, so there is no extra flex gap.
    div()
        .flex()
        .items_center()
        .w_full()
        .min_h(density(cx).row_height())
        .px(space::SM)
        .py(space::XS)
}

pub(crate) fn empty_state(cx: &App) -> Div {
    helper(cx).py(space::SM)
}

pub(crate) fn error_text(cx: &App) -> Div {
    div().body_text(cx).text_color(cx.theme().danger)
}

pub(crate) fn page_header(cx: &App) -> Div {
    toolbar(cx).justify_between()
}

pub(crate) fn setting_row(cx: &App) -> Div {
    toolbar(cx)
        .justify_between()
        .min_h(density(cx).row_height())
}

pub(crate) fn code_output(cx: &App) -> Div {
    div().body_text(cx).font_family(tokens::CODE_FONT)
}
