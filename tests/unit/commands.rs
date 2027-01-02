use super::{
    CellFlags, Commands, DisplayCell, TerminalTheme, highlight, production, risky, single_line,
};

#[test]
fn production_requires_a_name_segment() {
    for name in ["PROD", "api-prod-01", "db.production.example"] {
        assert!(production(name));
    }
    for name in ["nonprod", "productionlike", "product", "staging"] {
        assert!(!production(name));
    }
}

#[test]
fn warns_on_destructive_commands_across_shells() {
    for line in [
        "user@host:~$ sudo /bin/rm -rf /tmp/example",
        "PS C:> Remove-Item foo",
        "kubectl --context prod delete pods x",
        "terraform destroy",
        "DROP DATABASE demo",
        "echo ok && shutdown now",
    ] {
        assert!(risky(line), "{line}");
    }
    for line in ["kubectl get pods", "terraform plan", "git status", "ls -la"] {
        assert!(!risky(line));
    }
}

#[test]
fn snippet_requires_one_printable_line() {
    for input in ["", "  ", "echo ok\nexit", "a\rb", "\x1b[31m", "a\tb"] {
        assert!(!single_line(input));
    }
    assert!(single_line("echo hello"));
}

#[test]
fn inline_completion_follows_recent_history_order_and_bounds_history() {
    let commands = Commands::default();
    for i in 0..50 {
        commands.history.remember(format!("echo {i}"), false);
    }
    commands.history.remember("echo 45".into(), false);
    assert_eq!(commands.history.read().entries.len(), 30);
    assert_eq!(commands.history.read().entries[0], "echo 45");
    let state = commands.history.read();
    let saved = ["echo 46".to_owned()];
    let recent = state.entries.iter().chain(&saved);
    assert_eq!(
        super::completion(recent, "echo 4", 40).as_deref(),
        Some("5")
    );
}

#[test]
fn highlights_log_tokens_without_rewriting_text_or_custom_colors() {
    let colors = TerminalTheme::default().palette();
    let text = "ERROR 10.0.0.1 12:34:56 HTTP/1.1 503 999.0.0.1 WARN";
    let mut row = text
        .chars()
        .map(|character| DisplayCell {
            character,
            foreground: colors.foreground.unwrap(),
            background: colors.background.unwrap(),
            flags: CellFlags::empty(),
            combining: ['\0'; 4],
        })
        .collect::<Vec<_>>();
    row.last_mut().unwrap().foreground = 0x123456;
    highlight(&mut row, &colors);
    for (word, color) in [
        ("ERROR", 1),
        ("10.0.0.1", 6),
        ("12:34:56", 5),
        ("503", 1),
        ("WARN", 3),
    ] {
        assert_eq!(
            Some(row[text.find(word).unwrap()].foreground),
            colors.ansi[color]
        );
    }
    assert_eq!(row.last().unwrap().foreground, 0x123456);
    assert_eq!(
        Some(row[text.find("999").unwrap()].foreground),
        colors.foreground
    );
    assert_eq!(
        row.iter().map(|cell| cell.character).collect::<String>(),
        text
    );
}

fn prompt_cells(text: &str, padding: usize) -> Vec<DisplayCell> {
    text.chars()
        .chain(std::iter::repeat_n(' ', padding))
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
fn inline_prefix_requires_prompt_and_empty_tail() {
    for (line, expected) in [
        ("PS C:\\work> kub", Some("kub")),
        ("C:\\work>kub", Some("kub")),
        ("user@host:~$ kub", Some("kub")),
        ("# kub", Some("kub")),
        ("Password: kub", None),
        ("$ ", None),
    ] {
        let cells = prompt_cells(line, 2);
        assert_eq!(
            super::prompt_prefix(&cells, line.len()).as_deref(),
            expected
        );
        assert_eq!(super::prompt_prefix(&cells, line.len() - 1), None);
    }
}

#[test]
fn inline_completes_only_visible_literal_text() {
    let saved = [
        "kubectl get pods -n {{value}}".to_string(),
        "echo hello\r".into(),
        "ls".into(),
    ];
    let suggest = |prefix, space| super::completion(saved.iter(), prefix, space);
    assert_eq!(suggest("kub", 40).as_deref(), Some("ectl get pods -n "));
    for prefix in ["", "kubectl get pods -n ", "ls", "echo", "no-match"] {
        assert!(suggest(prefix, 40).is_none());
    }
    assert!(suggest("kub", 3).is_none());
}

#[test]
fn learns_routine_commands_and_skips_private_or_risky_input() {
    for cmd in [
        "kubectl get pods -A",
        "dir /b",
        "df -h",
        "git status",
        "Get-Process",
    ] {
        assert!(super::learnable(cmd), "{cmd}");
    }
    for cmd in [
        " echo private",
        "export KEY=",
        "curl -H 'Authorization: Bearer '",
        "docker login",
        "mysql -p",
        "tool --api-key",
        "kubectl delete pod example",
        "echo ok\nexit",
    ] {
        assert!(!super::learnable(cmd), "{cmd}");
    }
}

#[test]
fn learning_only_starts_at_empty_shell_prompts() {
    for (text, expected) in [
        ("C:> ", true),
        ("PS C:> ", true),
        ("$ ", true),
        ("user@host:~# ", true),
        ("Password: ", false),
        ("login: ", false),
        ("$ echo ", false),
    ] {
        let cells = prompt_cells(text, 4);
        assert_eq!(super::at_prompt(&cells, text.len()), expected);
    }
}

#[test]
fn completion_reanchors_only_after_the_same_prompt_is_echoed_after_resize() {
    use super::{Frame, Inline, TermMode, Viewport};
    use crate::terminal_core::CursorShape;

    let mut frame = Frame::default();
    let before = Viewport {
        revision: 0,
        content_revision: 0,
        columns: 10,
        rows: 2,
        cursor: Some((0, 3, CursorShape::Block)),
        cursor_blinking: false,
        display_offset: 0,
        history_size: 0,
        ended: false,
        mode: TermMode::empty(),
        background: 0,
        cursor_color: 0,
        selection_color: None,
        selection: None,
    };
    let cell = |character| DisplayCell {
        character,
        foreground: 0,
        background: 0,
        flags: CellFlags::empty(),
        combining: ['\0'; 4],
    };
    frame.viewport = Some(before);
    frame.cells = vec![cell(' '); before.columns * before.rows];
    for (cell, character) in frame.cells.iter_mut().zip(">ec".chars()) {
        cell.character = character;
    }

    let mut commands = Commands::default();
    commands.inline = Some(Inline {
        row: 0,
        column: 3,
        start: Some(1),
        generation: commands.history.generation(),
        suffix: Some("ho relaysplit".into()),
        resize_echo: None,
    });

    let redraw = Viewport {
        columns: 8,
        cursor: None,
        ..before
    };
    let mut cells = vec![cell(' '); redraw.columns * redraw.rows];
    commands.reanchor_inline_on_resize(&frame, redraw, &cells);
    assert!(commands.inline.as_ref().unwrap().waiting_for_resize_echo());

    frame.viewport = Some(redraw);
    frame.cells = cells.clone();
    let repaint = Viewport {
        cursor: Some((1, 3, CursorShape::Block)),
        ..redraw
    };
    for (cell, character) in cells[redraw.columns..].iter_mut().zip(">ex".chars()) {
        cell.character = character;
    }
    commands.reanchor_inline_on_resize(&frame, repaint, &cells);
    assert!(commands.inline.as_ref().unwrap().waiting_for_resize_echo());

    cells[redraw.columns + 2].character = 'c';
    commands.reanchor_inline_on_resize(&frame, repaint, &cells);
    let inline = commands.inline.unwrap();
    assert!(!inline.waiting_for_resize_echo());
    assert_eq!((inline.row, inline.column), (1, 3));
}
