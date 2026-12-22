use super::{terminal_key_text, word_range};
use crate::terminal_core::{CellFlags, DisplayCell};
use gpui_kit::Keystroke;

fn cells(text: &str) -> Vec<DisplayCell> {
    text.chars()
        .map(|character| DisplayCell {
            character,
            foreground: 0,
            background: 0,
            flags: CellFlags::empty(),
            combining: ['\0'; 4],
        })
        .collect()
}

#[test]
fn selects_terminal_words_and_file_names() {
    let row = cells("  build [relay.exe]");
    assert_eq!(word_range(&row, row.len(), 4), Some((2, 6)));
    assert_eq!(word_range(&row, row.len(), 12), Some((9, 17)));
    assert_eq!(word_range(&row, row.len(), 8), Some((8, 8)));
    assert_eq!(word_range(&row, row.len(), 0), None);
}

#[test]
fn selects_across_soft_wraps_and_wide_cells() {
    let mut grid = cells("  語 路 徑 ");
    for column in [3, 5, 7] {
        grid[column].flags = CellFlags::WIDE_CHAR_SPACER;
    }
    assert_eq!(word_range(&grid, 4, 3), Some((2, 3)));
    grid[3].flags.insert(CellFlags::WRAPLINE);
    assert_eq!(word_range(&grid, 4, 3), Some((2, 7)));
}

#[test]
fn translates_terminal_keys_with_and_without_application_cursor_mode() {
    for (key, normal, application) in [
        ("enter", "\r", "\r"),
        ("backspace", "\x7f", "\x7f"),
        ("tab", "\t", "\t"),
        ("shift-tab", "\x1b[Z", "\x1b[Z"),
        ("escape", "\x1b", "\x1b"),
        ("up", "\x1b[A", "\x1bOA"),
        ("down", "\x1b[B", "\x1bOB"),
        ("right", "\x1b[C", "\x1bOC"),
        ("left", "\x1b[D", "\x1bOD"),
        ("ctrl-c", "\x03", "\x03"),
        ("q->界", "界", "界"),
    ] {
        let keystroke = Keystroke::parse(key).unwrap();
        assert_eq!(
            terminal_key_text(&keystroke, || false).as_deref(),
            Some(normal),
            "{key}"
        );
        assert_eq!(
            terminal_key_text(&keystroke, || true).as_deref(),
            Some(application),
            "{key}"
        );
    }
}

#[test]
fn leaves_platform_shortcuts_and_unmapped_keys_available_to_the_app() {
    for key in ["alt-x", "super-x", "ctrl-shift-c", "ctrl-1", "f8"] {
        let keystroke = Keystroke::parse(key).unwrap();
        assert_eq!(terminal_key_text(&keystroke, || false), None, "{key}");
    }
}
