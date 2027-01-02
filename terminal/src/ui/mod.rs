//! Shared application components composed from GPUI Kit primitives.

mod controls;
pub(crate) mod tokens;
mod typography;

pub(crate) use controls::*;
pub(crate) use tokens::{Density, density, space};
pub(crate) use typography::RelayStyle;

use gpui_kit::{
    Anchor, Animation, AnimationExt, AnyElement, App, AppContext, Context, ElementId, Entity,
    FocusHandle, IntoElement, Keystroke, Pixels, Styled, Window,
    component::{
        WindowExt,
        input::{InputEvent, InputState},
        notification::{Notification, NotificationType},
    },
    px,
};

pub(crate) fn file_prompt(prompt: &'static str, multiple: bool) -> gpui_kit::PathPromptOptions {
    gpui_kit::PathPromptOptions {
        files: true,
        directories: false,
        multiple,
        prompt: Some(prompt.into()),
    }
}

pub(crate) fn start_horizontal_drag<T: Clone + 'static>(
    drag: &T,
    start_x: &std::cell::Cell<Pixels>,
    window: &Window,
    cx: &mut App,
) -> Entity<T> {
    start_x.set(window.mouse_position().x);
    cx.new(|_| drag.clone())
}

pub(crate) fn focus_next_frame(window: &mut Window, focus: FocusHandle) {
    window.on_next_frame(move |window, cx| focus.focus(window, cx));
}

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

/// Reuse the ASCII buffer across rows while preserving Unicode lowercasing.
pub(crate) fn matches_filter(name: &str, lowercase_query: &str, folded: &mut String) -> bool {
    if lowercase_query.is_empty() {
        return true;
    }
    if name.is_ascii() {
        folded.clear();
        folded.push_str(name);
        folded.make_ascii_lowercase();
        folded.contains(lowercase_query)
    } else {
        name.to_lowercase().contains(lowercase_query)
    }
}

pub(crate) fn notify_on_input_change<T: 'static>(input: &Entity<InputState>, cx: &mut Context<T>) {
    cx.subscribe(input, |_, _, event, cx| {
        if matches!(event, InputEvent::Change) {
            cx.notify();
        }
    })
    .detach();
}

pub(crate) fn is_tab_navigation_key(keystroke: &Keystroke) -> bool {
    let modifiers = keystroke.modifiers;
    keystroke.key == "tab" && !modifiers.control && !modifiers.alt && !modifiers.platform
}

pub(crate) fn horizontal_resize_delta(key: &str) -> Option<Pixels> {
    match key {
        "left" => Some(-px(16.)),
        "right" => Some(px(16.)),
        _ => None,
    }
}

/// Notify the view only when an event actually changes its displayed value.
pub(crate) fn update_if_changed<T: PartialEq>(current: &mut T, next: T, notify: impl FnOnce()) {
    if *current != next {
        *current = next;
        notify();
    }
}

/// Append command output in contiguous runs while filtering control characters.
pub(crate) fn append_clean_text(output: &mut String, text: &str, preserve_cr: bool) {
    let mut start = 0;
    for (index, character) in text.char_indices() {
        if !keep_output_char(character, preserve_cr) {
            output.push_str(&text[start..index]);
            start = index + character.len_utf8();
        }
    }
    output.push_str(&text[start..]);
}

pub(crate) fn clean_output_chars(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars()
        .filter(|&character| keep_output_char(character, false))
}

fn keep_output_char(character: char, preserve_cr: bool) -> bool {
    match character {
        '\n' | '\t' => true,
        '\r' => preserve_cr,
        _ => !character.is_control(),
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/redraw.rs"]
mod redraw_tests;
