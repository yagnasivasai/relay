use super::*;

fn session_from_output(output: &str, history: u32) -> Session {
    let session = Session::start(
        Size::checked(16, 2).unwrap(),
        history,
        TransportIo {
            reader: Box::new(std::io::Cursor::new(output.as_bytes().to_vec())),
            writer: Box::new(std::io::sink()),
            master: None,
            killer: None,
            remote_resize: None,
            shutdown: None,
            track_shell_directory: false,
        },
        None,
    )
    .unwrap();
    let updates = session.notifications();
    while updates.recv_blocking().is_ok() {}
    session
}

#[test]
fn viewport_reports_cursor_mode_set_by_terminal_output() {
    for (output, expected) in [("\x1b[?1h", true), ("\x1b[?1h\x1b[?1l", false)] {
        let session = session_from_output(output, 0);
        let viewport = session.snapshot(None, &mut Vec::new()).unwrap();
        assert_eq!(viewport.mode.contains(TermMode::APP_CURSOR), expected);
    }
}

#[test]
fn history_search_preserves_combining_marks_and_space_queries() {
    let session = session_from_output("Needle\r\nCafe\u{301}\r\nfoo\r\nbar", 10);
    assert_eq!(session.find_latest("NEEDLE"), Some(2));
    assert_eq!(session.find_latest("needle "), Some(2));
    assert_eq!(session.find_latest("CAFE\u{301}"), Some(1));
    assert_eq!(session.find_latest("  "), Some(0));
    assert_eq!(session.find_latest("missing"), None);
}

#[test]
fn history_search_keeps_unicode_matches_within_each_row() {
    let session = session_from_output("Zulu\r\nÉCHO", 10);
    assert_eq!(session.find_latest("écho"), Some(0));
    assert_eq!(session.find_latest("ZULU"), Some(0));
    assert_eq!(session.find_latest("échozulu"), None);
}

#[test]
fn snapshot_releases_oversized_cell_allocation() {
    let session = session_from_output("X", 0);
    let mut cells = Vec::with_capacity(4096);
    let viewport = session.snapshot(None, &mut cells).unwrap();
    assert_eq!(cells.len(), viewport.columns * viewport.rows);
    assert!(cells.capacity() <= cells.len() * 4);
    assert_eq!(cells[0].character, 'X');
}

#[test]
fn history_search_checks_older_batches_and_respects_eviction() {
    let mut lines: Vec<_> = (0..48).map(|line| format!("line {line:02}")).collect();
    lines[0] = "evicted".into();
    lines[7] = "older needle".into();
    lines[9] = "newer needle".into();
    let session = session_from_output(&lines.join("\r\n"), 40);

    assert_eq!(session.history_size(), 40);
    assert_eq!(session.find_latest("evicted"), None);
    assert_eq!(session.find_latest("older needle"), Some(39));
    assert_eq!(session.find_latest("needle"), Some(37));
    session.scroll_to(u32::MAX);
    let mut cells = Vec::new();
    let viewport = session.snapshot(None, &mut cells).unwrap();
    assert_eq!(viewport.display_offset, 40);
    assert_eq!(viewport.cursor, None);
    assert!(viewport.ended);
}

#[test]
fn history_search_can_stop_before_copying_an_older_batch() {
    let mut lines = vec!["ordinary"; 90];
    lines[0] = "older needle";
    let session = session_from_output(&lines.join("\r\n"), 100);
    let calls = std::cell::Cell::new(0);
    assert_eq!(
        session.find_latest_until("needle", || {
            calls.set(calls.get() + 1);
            calls.get() >= 3
        }),
        None
    );
    assert!(session.find_latest("needle").is_some());
}

#[test]
fn unchanged_snapshot_skips_projection_until_palette_changes() {
    let session = session_from_output("X", 0);
    let mut cells = Vec::new();
    let original = session.snapshot(None, &mut cells).unwrap();
    cells.clear();
    assert_eq!(
        session
            .try_snapshot(Some(original.revision), &mut cells)
            .unwrap(),
        Some(original)
    );
    assert!(cells.is_empty());

    session.set_palette(Palette {
        foreground: Some(0x112233),
        background: Some(0xaabbcc),
        selection: Some(0x667788),
        ..Palette::default()
    });
    let themed = session
        .snapshot(Some(original.revision), &mut cells)
        .unwrap();
    assert_ne!(themed.revision, original.revision);
    assert_eq!(themed.background, 0xaabbcc);
    assert_eq!(themed.cursor_color, 0x112233);
    assert_eq!(themed.selection_color, Some(0x667788));
    assert_eq!(cells.len(), themed.columns * themed.rows);
    assert_eq!(
        (cells[0].character, cells[0].foreground, cells[0].background),
        ('X', 0x112233, 0xaabbcc)
    );
}

#[test]
fn snapshot_projects_ansi_truecolor_and_inverse_video() {
    let session = session_from_output(
        "\x1b[31mR\x1b[38;5;46mG\x1b[38;2;1;2;3;48;5;244;7mI\x1b[0mN",
        0,
    );
    let mut palette = Palette::default();
    palette.ansi[1] = Some(0xff4321);
    session.set_palette(palette);

    let mut cells = Vec::new();
    session.snapshot(None, &mut cells).unwrap();
    assert_eq!(cells[0].foreground, 0xff4321);
    assert_eq!(cells[1].foreground, 0x00ff00);
    assert_eq!(
        (cells[2].foreground, cells[2].background),
        (0x808080, 0x010203)
    );
    assert_eq!((cells[3].foreground, cells[3].background), (0xe5e5e5, 0));
}

#[test]
fn snapshot_text_keeps_combining_marks_and_skips_wide_spacers() {
    let session = session_from_output("\u{754c}e\u{301}!", 0);
    let mut cells = Vec::new();
    session.snapshot(None, &mut cells).unwrap();
    assert!(cells[0].flags.contains(CellFlags::WIDE_CHAR));
    assert!(cells[1].is_spacer());

    let mut copied = String::new();
    for cell in &cells[..4] {
        cell.append_text(&mut copied);
    }
    assert_eq!(copied, "\u{754c}e\u{301}!");
}
