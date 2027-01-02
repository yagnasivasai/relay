use super::*;
use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};
use std::time::Instant;

#[test]
fn async_output_drains_queued_batches_in_order() -> Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (session, _input) = Session::new(Size::checked(80, 24)?, 5000.into());
    let transcript = tempfile::NamedTempFile::new()?;
    let parser = output::Output::new(
        &session,
        Some(transcript.reopen()?),
        output::DirectoryTracking::Remote,
    );
    let (send, inbound) = async_channel::bounded(128);
    let mut expected = String::new();
    // Prequeue more than one worker batch, including split VT sequences
    // and a packet larger than the parser's 8 KiB buffer.
    for packet in [
        b"\x1b[3".as_slice(),
        b"2m",
        b"\x1b]7;file://fixture/with",
        b"%20spaces\x07",
        b"\x1b[?1h",
    ] {
        send.try_send(bytes::Bytes::copy_from_slice(packet))?;
    }
    for i in 0..96 {
        let line = format!("row-{i:03}\n");
        expected.push_str(&line);
        send.try_send(bytes::Bytes::from(line))?;
    }
    let large = "x".repeat(70_000);
    expected.push_str(&large);
    send.try_send(bytes::Bytes::from(large))?;
    expected.push_str("\nready");
    send.try_send(bytes::Bytes::from_static(b"\nrea"))?;
    send.try_send(bytes::Bytes::from_static(b"dy\x1b[0m"))?;
    send.close();
    runtime.spawn(output::run_async(parser, inbound));
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(10), async {
            let updates = session.notifications();
            while updates.recv().await.is_ok() {}
        })
        .await
    })?;
    let view = session.snapshot(None, &mut Vec::new())?;
    assert!(view.ended);
    assert!(view.mode.contains(TermMode::APP_CURSOR));
    assert_eq!(
        session.try_shell_directory(None).as_deref(),
        Some("/with spaces")
    );
    assert!(session.find_latest("ready").is_some());
    assert_eq!(std::fs::read_to_string(transcript.path())?, expected);
    Ok(())
}

#[test]
fn async_session_input_preserves_backpressure_and_terminal_replies() -> Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let closed = Arc::new(AtomicBool::new(false));
    let shutdown = closed.clone();
    let (mut session, input, output) = Session::start_async(
        &runtime,
        Size::checked(80, 24)?,
        100.into(),
        None,
        Box::new(|_| Ok(())),
        Box::new(move || {
            shutdown.store(true, Ordering::Relaxed);
        }),
    );
    for i in 0..64 {
        assert!(session.input(i.to_string())?);
    }
    assert!(!session.input("overflow".into())?);
    assert!(session.input("x".repeat(MAX_INPUT_BYTES + 1)).is_err());
    for i in 0..64 {
        assert_eq!(input.try_recv()?, i.to_string());
    }
    output.try_send(bytes::Bytes::from_static(b"\x1b[6n"))?;
    let reply = runtime
        .block_on(async { tokio::time::timeout(Duration::from_secs(5), input.recv()).await })??;
    assert_eq!(reply, "\x1b[1;1R");
    session.close();
    assert!(closed.load(Ordering::Relaxed));
    assert!(session.input("closed".into()).is_err());
    output.close();
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            let updates = session.notifications();
            while updates.recv().await.is_ok() {}
        })
        .await
    })?;
    assert!(session.snapshot(None, &mut Vec::new())?.ended);
    Ok(())
}

#[test]
fn command_copy_excludes_git_bash_prompt_header() {
    let output = "ls\nbuild/  examples/  relay.exe*";
    let transcript = format!("{output}\n\nuser@host MINGW64 ~/Downloads/relay (inverse)\n");
    assert_eq!(command_transcript(&transcript, '$'), output);
    assert_eq!(command_transcript(&transcript, '>'), transcript.trim_end());
    assert_eq!(
        command_transcript("ls\nuser@host other file", '$'),
        "ls\nuser@host other file"
    );
}

fn session_from_output(output: &str, history: u32) -> Session {
    session_from_output_sized(output, history, Size::checked(16, 2).unwrap())
}

fn session_from_output_sized(output: &str, history: u32, size: Size) -> Session {
    let session = Session::start(
        size,
        history.into(),
        TransportIo {
            reader: Box::new(std::io::Cursor::new(output.as_bytes().to_vec())),
            writer: Box::new(std::io::sink()),
            master: None,
            killer: None,
            remote_resize: None,
            shutdown: None,
        },
        None,
    )
    .unwrap();
    let updates = session.notifications();
    while updates.recv_blocking().is_ok() {}
    session
}

#[test]
fn synchronized_updates_render_atomically_and_flush_on_session_close() {
    let (session, _input) = Session::new(Size::checked(16, 2).unwrap(), 0.into());
    let mut parser = Processor::<StdSyncHandler>::new();
    {
        let mut state = session.state.lock().unwrap();
        parser.advance(&mut state.term, b"old\x1b[?2026h\rnew");
    }
    assert!(session.find_latest("old").is_some());
    assert!(session.find_latest("new").is_none());
    {
        let mut state = session.state.lock().unwrap();
        parser.advance(&mut state.term, b"\x1b[?2026l");
    }
    assert!(session.find_latest("old").is_none());
    assert!(session.find_latest("new").is_some());

    // EOF must publish pending synchronized output even without an ESU.
    let ended = session_from_output("old\x1b[?2026h\rnew", 0);
    assert!(ended.snapshot(None, &mut Vec::new()).unwrap().ended);
    assert!(ended.find_latest("new").is_some());
    assert!(ended.find_latest("old").is_none());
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
fn scrollback_navigation_counts_each_occurrence_and_wraps_in_both_directions() {
    let session = session_from_output("hit hit\r\nother\r\nHIT\r\nhit", 20);
    let mut results = session
        .search_scrollback(
            &crate::terminal_core::SearchPattern::new("Hit", Default::default()).unwrap(),
            || false,
            false,
        )
        .unwrap();
    assert_eq!(results.total, 4);
    for expected in [(1, 0), (0, 0), (-2, 1), (-2, 0), (1, 0)] {
        assert_eq!(results.current(), Some(expected));
        results.step(true);
    }
    results.step(false);
    results.step(false);
    assert_eq!(results.current(), Some((-2, 0)));
    let mut empty = session
        .search_scrollback(
            &crate::terminal_core::SearchPattern::new("missing", Default::default()).unwrap(),
            || false,
            false,
        )
        .unwrap();
    empty.step(true);
    assert_eq!(empty.current(), None);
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

#[test]
#[ignore = "requires a disposable serial loopback pair configured by RELAY_SERIAL_PORT and RELAY_SERIAL_PEER"]
fn serial_session_exchanges_bytes_over_loopback() -> anyhow::Result<()> {
    let port = std::env::var("RELAY_SERIAL_PORT")?;
    let peer_port = std::env::var("RELAY_SERIAL_PEER")?;
    anyhow::ensure!(
        !port.eq_ignore_ascii_case(&peer_port),
        "Use two ends of a loopback pair"
    );
    let mut peer = serial2::SerialPort::open(peer_port, 115_200)?;
    peer.set_read_timeout(Duration::from_secs(2))?;
    peer.set_write_timeout(Duration::from_secs(2))?;
    let mut session =
        Session::open_serial_with_transcript(&port, 115_200, Size::checked(80, 24)?, 200, None)?;
    anyhow::ensure!(
        session.input("relay serial input".into())?,
        "Serial input queue was full"
    );
    let mut received = [0; b"relay serial input".len()];
    peer.read_exact(&mut received)?;
    assert_eq!(&received, b"relay serial input");
    peer.write_all(b"relay serial output\r\n")?;
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut cells = Vec::new();
    loop {
        if let Some(view) = session.try_snapshot(None, &mut cells)?
            && cells.chunks_exact(view.columns).any(|row| {
                row.iter()
                    .map(|cell| cell.character)
                    .take(19)
                    .eq("relay serial output".chars())
            })
        {
            break;
        }
        anyhow::ensure!(
            Instant::now() < deadline,
            "Serial output did not reach the grid"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    session.close();
    Ok(())
}

#[test]
fn snapshot_color_runs_keep_inversion_and_reset_between_cells() {
    let session = session_from_output("\x1b[38;5;46;48;5;244mAB\x1b[7mC\x1b[27mD\x1b[0mE", 0);
    let mut cells = Vec::new();
    session.snapshot(None, &mut cells).unwrap();
    let colors: Vec<_> = cells[..5]
        .iter()
        .map(|cell| (cell.foreground, cell.background))
        .collect();
    assert_eq!(
        colors,
        [
            (0x00ff00, 0x808080),
            (0x00ff00, 0x808080),
            (0x808080, 0x00ff00),
            (0x00ff00, 0x808080),
            (0xe5e5e5, 0),
        ]
    );
}

#[test]
fn cached_snapshot_matches_full_projection_across_alternating_buffers() {
    let session = session_from_output("first\r\nsecond", 20);
    let mut buffers = [Vec::new(), Vec::new()];
    let mut revisions = [None, None];
    let mut displayed = None;
    let mut changed = Vec::new();
    let mut expected = Vec::new();
    let mut parser = Processor::<StdSyncHandler>::new();
    for (index, input) in [
        "",
        "\x1b[1;1HX",
        "\x1b[2;1HY",
        "\x1b[1;2HZ",
        "\x1b[?25l",
        "\x1b[?25h",
        "\x1b[2;1H\r\nnew",
        "\x1b[?1049hALT",
        "\x1b[?1049l",
        "\x1b]4;1;rgb:12/34/56\x07",
        "\x1b[31mR",
    ]
    .into_iter()
    .enumerate()
    {
        {
            let mut state = session.state.lock().unwrap();
            parser.advance(&mut state.term, input.as_bytes());
            state.revision += 1;
        }
        let slot = index % 2;
        let view = session
            .snapshot_cached(displayed, revisions[slot], &mut buffers[slot], &mut changed)
            .unwrap();
        let baseline = session.snapshot(None, &mut expected).unwrap();
        assert_eq!(view, baseline, "step {index}");
        assert_eq!(buffers[slot], expected, "step {index}");
        revisions[slot] = Some(view.revision);
        displayed = Some(view.revision);
    }
    session.set_palette(Palette {
        foreground: Some(0xabcdef),
        ..Palette::default()
    });
    let view = session
        .snapshot_cached(displayed, revisions[0], &mut buffers[0], &mut changed)
        .unwrap();
    assert_eq!(changed.len(), view.rows);
    session.snapshot(None, &mut expected).unwrap();
    assert_eq!(buffers[0], expected);
}

#[test]
fn cached_snapshot_projects_only_the_changed_row_and_invalidates_on_resize() {
    let session = session_from_output("abc", 20);
    let mut cells = Vec::new();
    let mut rows = Vec::new();
    let initial = session
        .snapshot_cached(None, None, &mut cells, &mut rows)
        .unwrap();
    assert_eq!(rows.len(), initial.rows);
    {
        let mut state = session.state.lock().unwrap();
        Processor::<StdSyncHandler>::new().advance(&mut state.term, b"d");
        state.revision += 1;
    }
    let next = session
        .snapshot_cached(
            Some(initial.revision),
            Some(initial.revision),
            &mut cells,
            &mut rows,
        )
        .unwrap();
    assert_eq!(rows, vec![0]);
    assert_eq!(cells[3].character, 'd');
    {
        let mut state = session.state.lock().unwrap();
        state.term.resize(Size::checked(8, 4).unwrap());
        state.revision += 1;
    }
    let resized = session
        .snapshot_cached(
            Some(next.revision),
            Some(next.revision),
            &mut cells,
            &mut rows,
        )
        .unwrap();
    assert_eq!(rows.len(), resized.rows);
    let mut expected = Vec::new();
    session.snapshot(None, &mut expected).unwrap();
    assert_eq!(cells, expected);
}

#[test]
#[ignore = "Run explicitly to measure viewport projection on this machine"]
fn terminal_projection_benchmark() {
    const FRAMES: usize = 2_000;
    let session = session_from_output_sized("init", 100, Size::checked(160, 48).unwrap());
    let mut full = Vec::new();
    let mut buffers = [Vec::new(), Vec::new()];
    let mut revisions = [None, None];
    let mut displayed = None;
    let mut rows = Vec::new();
    let mut parser = Processor::<StdSyncHandler>::new();
    let (mut full_time, mut cached_time) = (Duration::ZERO, Duration::ZERO);
    let mut projected = 0;
    for index in 0..FRAMES {
        {
            let mut state = session.state.lock().unwrap();
            let text = format!("\x1b[12;1HFrame {index:05}");
            parser.advance(&mut state.term, text.as_bytes());
            state.revision += 1;
        }
        let slot = index % 2;
        let started = Instant::now();
        let expected = session.snapshot(None, &mut full).unwrap();
        full_time += started.elapsed();
        let started = Instant::now();
        let actual = session
            .snapshot_cached(displayed, revisions[slot], &mut buffers[slot], &mut rows)
            .unwrap();
        cached_time += started.elapsed();
        assert_eq!(actual, expected);
        assert_eq!(buffers[slot], full);
        projected += rows.len();
        displayed = Some(actual.revision);
        revisions[slot] = displayed;
    }
    println!(
        "{FRAMES} sparse frames at 160x48: full projection {:.2} ms, cached projection {:.2} ms; projected rows {projected} / {}",
        full_time.as_secs_f64() * 1000.,
        cached_time.as_secs_f64() * 1000.,
        FRAMES * 48
    );
    assert!(
        projected < FRAMES * 2 + 96,
        "Sparse updates must reuse unchanged rows"
    );
}

#[test]
fn search_options_combine_and_ignore_empty_matches() {
    use crate::terminal_core::{SearchOptions, SearchPattern};
    let session = session_from_output_sized(
        "cat Cat cats cat_1 cat.\r\nCat42 cat3",
        10,
        Size::checked(40, 2).unwrap(),
    );
    let count = |query, options| {
        let pattern = SearchPattern::new(query, options).unwrap();
        session
            .search_scrollback(&pattern, || false, false)
            .unwrap()
            .total
    };
    let word = SearchOptions {
        whole_word: true,
        ..Default::default()
    };
    assert_eq!(count("cat", word), 3);
    assert_eq!(
        count(
            "cat",
            SearchOptions {
                match_case: true,
                ..word
            }
        ),
        2
    );
    assert_eq!(count("cat.", Default::default()), 1);
    let regex = SearchOptions {
        regex: true,
        ..word
    };
    assert_eq!(count(r"cat\d+", regex), 2);
    assert_eq!(
        count(
            r"cat\d+",
            SearchOptions {
                match_case: true,
                ..regex
            }
        ),
        1
    );
    assert_eq!(count("^", regex), 0);
    assert!(SearchPattern::new("[", regex).is_err());
}

#[test]
fn pasted_commands_copy_individually_without_stripping_shell_variables() {
    let session = session_from_output_sized(
        "$ echo a\r\necho $HOME\r\na\r\n/home/test\r\n$ ",
        0,
        Size::checked(40, 6).unwrap(),
    );
    assert_eq!(
        session.command_result(0, Some(1), false).as_deref(),
        Some("echo a")
    );
    assert_eq!(
        session.command_result(1, None, true).as_deref(),
        Some("echo $HOME\na\n/home/test")
    );
}

#[test]
fn archived_scrollback_is_text_above_the_fresh_grid() -> Result<()> {
    let size = Size::checked(24, 3)?;
    let (previous, _) = Session::new(size, 100.into());
    let mut output = output::Output::new(&previous, None, output::DirectoryTracking::Disabled);
    output.advance(
        "old wide 界\r\n\x1b[8mhidden content\x1b[28m\r\nlast result".as_bytes(),
        #[cfg(feature = "terminal-diagnostics")]
        Duration::ZERO,
    );
    let archive = previous.saved_scrollback(10_000).unwrap();
    assert!(archive.contains("old wide 界"));
    assert!(archive.contains("last result"));
    assert!(!archive.contains("hidden content"));
    assert_eq!(
        previous.saved_scrollback(12).as_deref(),
        Some("last result\n")
    );

    // A modified workspace must not be able to replay control sequences into the new shell.
    let text = archive + "\x1b[?1049h\n";
    let (restored, input) = Session::new(
        size,
        InitialScrollback {
            limit: 100,
            text: Some(&text),
        },
    );
    let mut visible = Vec::new();
    let view = restored.snapshot(None, &mut visible)?;
    assert!(!view.mode.contains(TermMode::ALT_SCREEN));
    assert!(view.history_size >= 3);
    assert!(visible.iter().all(|cell| cell.character == ' '));
    assert!(input.is_empty());
    assert!(
        restored
            .find_latest("old wide 界")
            .is_some_and(|row| row > 0)
    );
    assert!(
        restored
            .find_latest("last result")
            .is_some_and(|row| row > 0)
    );

    let mut output = output::Output::new(&restored, None, output::DirectoryTracking::Disabled);
    output.advance(
        b"new shell prompt",
        #[cfg(feature = "terminal-diagnostics")]
        Duration::ZERO,
    );
    assert_eq!(restored.find_latest("new shell prompt"), Some(0));
    assert!(
        restored
            .find_latest("last result")
            .is_some_and(|row| row > 0)
    );
    let (disabled, _) = Session::new(
        size,
        InitialScrollback {
            limit: 0,
            text: Some(&text),
        },
    );
    assert_eq!(disabled.history_size(), 0);
    Ok(())
}
