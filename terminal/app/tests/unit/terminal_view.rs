use super::word_range;
use relay_terminal_core::{CellFlags, DisplayCell};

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
