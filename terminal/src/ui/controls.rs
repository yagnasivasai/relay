//! Native controls own the theme's focus, disabled, hover, selection and error states.
use super::{RelayStyle, space, tokens};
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
    div().body_text().text_color(cx.theme().muted_foreground)
}

pub(crate) fn toolbar() -> Div {
    div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(space::CONTROL_GAP)
}

pub(crate) fn page() -> Div {
    stack().flex_1().min_h_0().min_w_0().p(space::PAGE)
}

pub(crate) fn list_row() -> Div {
    div()
        .flex()
        .items_center()
        .min_h(tokens::ROW_HEIGHT)
        .gap(space::CONTROL_GAP)
        .py(space::XS)
}

pub(crate) fn column_heading() -> Div {
    list_row().section_heading()
}

/// Content sections are plain by default. Framing belongs to the containing pane.
pub(crate) fn stack() -> Div {
    div().flex().flex_col().gap(space::SECTION)
}

pub(crate) fn table_row() -> Div {
    // Column widths are supplied by the table, so there is no extra flex gap.
    div()
        .flex()
        .items_center()
        .w_full()
        .min_h(tokens::ROW_HEIGHT)
        .px(space::SM)
        .py(space::XS)
}

pub(crate) fn empty_state(cx: &App) -> Div {
    helper(cx).py(space::SM)
}

pub(crate) fn error_text(cx: &App) -> Div {
    div().body_text().text_color(cx.theme().danger)
}

pub(crate) fn page_header() -> Div {
    toolbar().justify_between()
}

pub(crate) fn setting_row() -> Div {
    toolbar().justify_between().min_h(tokens::ROW_HEIGHT)
}

pub(crate) fn code_output() -> Div {
    div().body_text().font_family(tokens::CODE_FONT)
}
