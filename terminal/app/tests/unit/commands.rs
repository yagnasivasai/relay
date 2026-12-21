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
fn completions_prioritize_saved_and_bound_history() {
    let mut commands = Commands::default();
    for i in 0..50 {
        commands.history.remember(format!("echo {i}"), false);
    }
    commands.history.remember("echo 45".into(), false);
    assert_eq!(commands.history.read().entries.len(), 30);
    assert_eq!(commands.history.read().entries[0], "echo 45");
    commands.saved.push("echo 46".into());
    let state = commands.history.read();
    let matches = commands
        .matches("echo 4", &state.entries)
        .collect::<Vec<_>>();
    assert_eq!(matches.len(), 10);
    assert_eq!(matches[0].0, "echo 46");
    assert!(matches[0].1);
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

#[test]
fn templates_expand_literally_and_reject_oversized_or_multiline_values() {
    assert_eq!(
        super::expand("echo {{value}} {{value}}", "a").as_deref(),
        Some("echo a a")
    );
    assert!(super::expand("echo {{value}}", "").is_none());
    assert!(super::expand("echo {{value}}", "foo\nbar").is_none());
    assert!(super::expand("{{value}}".repeat(500).as_str(), &"x".repeat(500)).is_none());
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
        let cells: Vec<_> = line
            .chars()
            .chain([' ', ' '])
            .map(|character| DisplayCell {
                character,
                foreground: 0,
                background: 0,
                flags: CellFlags::empty(),
                combining: ['\0'; 4],
            })
            .collect();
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
        "export KEY=example",
        "curl -H 'Authorization: Bearer example'",
        "docker login",
        "mysql -pexample",
        "tool --api-key example",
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
        let cells = text
            .chars()
            .chain([' '; 4])
            .map(|character| DisplayCell {
                character,
                foreground: 0,
                background: 0,
                flags: CellFlags::empty(),
                combining: ['\0'; 4],
            })
            .collect::<Vec<_>>();
        assert_eq!(super::at_prompt(&cells, text.len()), expected);
    }
}
