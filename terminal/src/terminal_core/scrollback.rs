use super::{CellFlags, Session, TermMode};
use alacritty_terminal::{
    Term, event::EventListener, grid::Dimensions, index::Line, term::cell::LineLength,
    vte::ansi::Handler,
};

pub const MAX_SAVED_SCROLLBACK_BYTES: usize = 128 * 1024;
const MAX_SAVED_ROWS: i32 = 2_000;

#[derive(Clone, Copy)]
pub struct InitialScrollback<'a> {
    pub limit: u32,
    pub text: Option<&'a str>,
}

impl From<u32> for InitialScrollback<'_> {
    fn from(limit: u32) -> Self {
        Self { limit, text: None }
    }
}

impl Session {
    /// Capture the recent primary screen and history as text. Full-screen applications
    /// and invisible cells can contain data the user never saw in the terminal.
    pub fn saved_scrollback(&self, byte_limit: usize) -> Option<String> {
        let state = self.state.lock().ok()?;
        if state.term.mode().contains(TermMode::ALT_SCREEN) {
            return None;
        }
        let grid = state.term.grid();
        let end = (0..grid.screen_lines() as i32)
            .rev()
            .find(|&row| grid[Line(row)].line_length().0 != 0)
            .map_or(0, |row| row + 1);
        let first = (end - MAX_SAVED_ROWS).max(-(grid.history_size() as i32));
        let mut remaining = byte_limit.min(MAX_SAVED_SCROLLBACK_BYTES);
        let mut rows = Vec::new();
        for row in (first..end).rev() {
            let line = &grid[Line(row)];
            let cells = &line[..line.line_length()];
            let mut text = String::new();
            for cell in cells {
                if cell
                    .flags
                    .intersects(CellFlags::WIDE_CHAR_SPACER | CellFlags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                if cell.flags.contains(CellFlags::HIDDEN) || cell.c.is_control() {
                    text.push(' ');
                } else {
                    text.push(cell.c);
                    if let Some(marks) = cell.zerowidth() {
                        text.extend(marks.iter().filter(|ch| !ch.is_control()));
                    }
                }
            }
            if !cells
                .last()
                .is_some_and(|cell| cell.flags.contains(CellFlags::WRAPLINE))
            {
                text.push('\n');
            }
            if text.len() > remaining {
                break;
            }
            remaining -= text.len();
            rows.push(text);
        }
        (!rows.is_empty()).then(|| rows.into_iter().rev().collect())
    }
}

/// Seed a fresh terminal before its PTY or SSH reader can write to the grid.
pub(super) fn seed(term: &mut Term<impl EventListener>, scrollback: InitialScrollback<'_>) {
    let Some(text) = scrollback
        .text
        .filter(|text| text.len() <= MAX_SAVED_SCROLLBACK_BYTES)
    else {
        return;
    };
    if scrollback.limit == 0 {
        return;
    }
    for line in text.split_terminator('\n') {
        for ch in line.chars().filter(|ch| !ch.is_control()) {
            term.input(ch);
        }
        term.carriage_return();
        term.linefeed();
    }
    // Push the remaining archived lines above the live screen without advancing the PTY cursor.
    let grid = term.grid_mut();
    let rows = grid.cursor.point.line.0 as usize;
    if rows > 0 {
        grid.scroll_up(&(Line(0)..Line(grid.screen_lines() as i32)), rows);
    }
    grid.cursor = Default::default();
}
