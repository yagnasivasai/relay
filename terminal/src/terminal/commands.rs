use super::*;
use gpui_kit::component::Disableable;

#[derive(Default)]
pub(super) struct Commands {
    editor: Option<Entity<InputState>>,
    path: Option<std::path::PathBuf>,
    keys: Option<Subscription>,
    value: Option<Entity<InputState>>,
    pub(super) inline: Option<Inline>,
    pending: Option<Submitted>,
    pub(super) history: crate::command_history::History,
    saved: Vec<String>,
    message: Option<SharedString>,
}

pub(super) fn production(name: &str) -> bool {
    name.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|part| part.eq_ignore_ascii_case("prod") || part.eq_ignore_ascii_case("production"))
}

pub(super) fn risky(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.split([';', '|', '&']).any(|command| {
        let mut words = command.split_whitespace().map(|word| {
            word.rsplit(['/', '\\'])
                .next()
                .unwrap_or(word)
                .trim_end_matches(".exe")
        });
        while let Some(word) = words.next() {
            match word {
                "rm" | "rmdir" | "del" | "remove-item" | "shutdown" | "reboot" | "mkfs"
                | "truncate" => return true,
                "kubectl" | "k" => {
                    return words
                        .any(|arg| matches!(arg, "delete" | "drain" | "replace" | "scale"));
                }
                "terraform" | "tofu" => return words.any(|arg| matches!(arg, "destroy" | "apply")),
                "helm" => return words.any(|arg| matches!(arg, "uninstall" | "delete")),
                "drop" if matches!(words.next(), Some("database" | "table" | "schema")) => {
                    return true;
                }
                _ => {}
            }
        }
        false
    })
}

pub(super) fn single_line(text: &str) -> bool {
    !text.trim().is_empty() && !text.chars().any(char::is_control)
}

const VARIABLE: &str = "{{value}}";
const MAX_COMMAND: usize = 64 * 1024;

fn expand(template: &str, value: &str) -> Option<String> {
    if !single_line(template) || template.len() > MAX_COMMAND {
        return None;
    }
    let count = template.matches(VARIABLE).count();
    if count == 0 {
        return Some(template.to_owned());
    }
    let fixed = template.len() - count * VARIABLE.len();
    if value.len() > (MAX_COMMAND - fixed) / count || !single_line(value) {
        return None;
    }
    Some(template.replace(VARIABLE, value))
}

struct Snippets(Vec<String>);
impl Global for Snippets {}

pub(crate) fn saved_snippets(cx: &App) -> &[String] {
    cx.try_global::<Snippets>()
        .map_or(&[], |saved| saved.0.as_slice())
}

pub(crate) fn valid_snippet(command: &str) -> bool {
    command.len() <= MAX_COMMAND && single_line(command)
}

pub(crate) fn update_snippets(
    path: &std::path::Path,
    command: &str,
    remove: bool,
    cx: &mut App,
) -> gpui_kit::Result<Vec<String>> {
    let mut saved: Vec<String> = crate::read_json(path)?;
    saved.retain(|item| item != command);
    if !remove {
        saved.insert(0, command.to_owned());
    }
    write_snippets(path, &saved)?;
    cx.set_global(Snippets(saved.clone()));
    Ok(saved)
}

pub(crate) fn change_saved_snippet(
    path: &std::path::Path,
    original: &str,
    replacement: Option<&str>,
) -> gpui_kit::Result<Vec<String>> {
    let mut saved: Vec<String> = crate::read_json(path)?;
    let Some(index) = saved.iter().position(|item| item == original) else {
        anyhow::bail!("This command is no longer saved");
    };
    if let Some(replacement) = replacement {
        anyhow::ensure!(
            valid_snippet(replacement),
            "Enter a valid single-line command"
        );
        if replacement == original {
            return Ok(saved);
        }
        anyhow::ensure!(
            !saved.iter().any(|item| item == replacement),
            "That command is already in My commands"
        );
        saved[index] = replacement.to_owned();
    } else {
        saved.retain(|item| item != original);
    }
    write_snippets(path, &saved)?;
    Ok(saved)
}

pub(crate) fn publish_snippets(saved: Vec<String>, cx: &mut App) {
    cx.set_global(Snippets(saved));
}

fn write_snippets(path: &std::path::Path, saved: &[String]) -> gpui_kit::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    crate::write_json(path, &saved)
}

pub(crate) fn load_snippets(cx: &mut App) {
    let saved = crate::preference_path("snippets.json")
        .and_then(|path| crate::read_json(&path))
        .unwrap_or_default();
    cx.set_global(Snippets(saved));
}

// Track cursor coordinates, never an unconfirmed stream of keystrokes.
pub(super) struct Inline {
    row: usize,
    column: usize,
    suffix: Option<SharedString>,
    generation: u64,
    start: Option<usize>,
}

struct Submitted {
    row: usize,
    start: usize,
    end: usize,
    generation: u64,
    at: std::time::Instant,
}

pub(crate) fn learnable(command: &str) -> bool {
    if !single_line(command) || command.starts_with(char::is_whitespace) || risky(command) {
        return false;
    }
    let lower = command.to_ascii_lowercase();
    ![
        "password",
        "passwd",
        "passphrase",
        "secret",
        "token",
        "api-key",
        "api_key",
        "apikey",
        "access-key",
        "access_key",
        "private-key",
        "private_key",
        "credential",
        "authorization",
        "bearer ",
        "cookie",
        "://",
        "=",
        "--pass",
        "--auth",
        " -p",
        " -u ",
        " login",
        "ghp_",
        "github_pat_",
        "sk-",
        "basic ",
        "sshpass",
        "auth-key",
        "client_key",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
        && !command.split_whitespace().any(|word| {
            (word.len() >= 32 || word.starts_with("AKIA") || word.starts_with("ASIA"))
                && word
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        })
}

fn at_prompt(row: &[DisplayCell], col: usize) -> bool {
    let Some(prompt) = row.get(..col) else {
        return false;
    };
    let last = if prompt.last().is_some_and(|cell| cell.character == ' ') {
        prompt.get(prompt.len().saturating_sub(2))
    } else {
        prompt.last()
    };
    last.is_some_and(|cell| matches!(cell.character, '$' | '#' | '>' | '%' | '\u{276f}'))
        && row[col..].iter().all(|cell| cell.character == ' ')
}

fn prompt_prefix(row: &[DisplayCell], col: usize) -> Option<String> {
    if col >= row.len() || row[col..].iter().any(|cell| cell.character != ' ') {
        return None;
    }
    let prompt = row[..col]
        .iter()
        .position(|cell| matches!(cell.character, '$' | '#' | '>' | '%' | '\u{276f}'))?;
    let mut start = prompt + 1;
    if row[start].character == ' ' {
        start += 1;
    }
    let cells = row.get(start..col)?;
    if cells.is_empty()
        || cells
            .iter()
            .any(|cell| !cell.character.is_ascii() || cell.combining[0] != '\0')
    {
        return None;
    }
    Some(cells.iter().map(|cell| cell.character).collect())
}

fn completion<'a>(
    items: impl Iterator<Item = &'a String>,
    prefix: &str,
    space: usize,
) -> Option<SharedString> {
    if prefix.is_empty() {
        return None;
    }
    items
        .filter_map(|item| {
            let literal = item
                .split_once("{{")
                .map_or(item.as_str(), |(head, _)| head);
            let suffix = literal.strip_prefix(prefix)?;
            (!suffix.is_empty()
                && suffix.len() <= space
                && suffix.is_ascii()
                && !suffix.chars().any(char::is_control))
            .then(|| SharedString::from(suffix.to_owned()))
        })
        .next()
}

impl Commands {
    pub(super) fn new(profile: &Profile, cx: &mut App) -> Self {
        Self {
            history: crate::command_history::History::open(profile, cx),
            ..Self::default()
        }
    }
    pub(super) fn suggestion(&self) -> Option<SharedString> {
        let inline = self.inline.as_ref()?;
        let suffix = inline.suffix.as_ref()?;
        (inline.generation == self.history.generation()).then(|| suffix.clone())
    }

    pub(super) fn expect_echo(&self, frame: &Frame, text: &str) -> Option<Inline> {
        if self.editor.is_some() {
            return None;
        }
        let view = frame.viewport?;
        if view.display_offset != 0 || view.ended || view.mode.contains(TermMode::ALT_SCREEN) {
            return None;
        }
        let (row, col, _) = view.cursor?;
        let previous = self.inline.as_ref().filter(|i| i.row == row);
        let current = previous.map_or(col, |i| i.column);
        let column = match text {
            "\x7f" => current.checked_sub(1)?,
            _ if text.len() == 1 && text.is_ascii() && !text.as_bytes()[0].is_ascii_control() => {
                current + 1
            }
            _ => return None,
        };
        let start = match previous {
            Some(i) => i.start,
            None => at_prompt(
                &frame.cells[row * view.columns..(row + 1) * view.columns],
                col,
            )
            .then_some(col),
        };
        (column < view.columns).then_some(Inline {
            start,
            row,
            column,
            suffix: None,
            generation: self.history.generation(),
        })
    }

    // Only learn a submitted line that the shell echoed at the original prompt.
    // The final echo can arrive after Enter, particularly over SSH.
    pub(super) fn submitted(&mut self, frame: &Frame, inline: Inline) {
        let Some(start) = inline.start else { return };
        if inline.column <= start || inline.generation != self.history.generation() {
            return;
        }
        self.pending = Some(Submitted {
            row: inline.row,
            start,
            end: inline.column,
            generation: inline.generation,
            at: std::time::Instant::now(),
        });
        self.collect_submission(frame);
    }

    fn collect_submission(&mut self, frame: &Frame) {
        let Some(item) = self.pending.take() else {
            return;
        };
        let Some(view) = frame.viewport else { return };
        if item.generation != self.history.generation()
            || item.at.elapsed() > Duration::from_secs(2)
            || view.display_offset != 0
            || view.mode.contains(TermMode::ALT_SCREEN)
            || item.row >= view.rows
            || item.end >= view.columns
        {
            return;
        }
        let row = &frame.cells[item.row * view.columns..(item.row + 1) * view.columns];
        if row[item.end - 1].character == ' ' {
            if view
                .cursor
                .is_some_and(|(r, c, _)| r == item.row && c < item.end)
            {
                self.pending = Some(item);
            }
            return;
        }
        if let Some(command) = prompt_prefix(row, item.end)
            && command.len() == item.end - item.start
        {
            self.history.remember(command, true);
        }
    }

    pub(super) fn refresh_inline(&mut self, frame: &Frame, cx: &App) {
        self.collect_submission(frame);
        let Some(inline) = &mut self.inline else {
            return;
        };
        inline.suffix = None;
        let Some(view) = frame.viewport else { return };
        let Some((row, col, _)) = view.cursor else {
            self.inline = None;
            return;
        };
        if row != inline.row
            || view.display_offset != 0
            || view.ended
            || view.mode.contains(TermMode::ALT_SCREEN)
        {
            self.inline = None;
            return;
        }
        let state = self.history.read();
        if col != inline.column
            || (state.entries.is_empty()
                && cx.try_global::<Snippets>().is_none_or(|s| s.0.is_empty()))
        {
            return;
        }
        let cells = &frame.cells[row * view.columns..(row + 1) * view.columns];
        if let Some(prefix) = prompt_prefix(cells, col) {
            let saved = cx
                .try_global::<Snippets>()
                .into_iter()
                .flat_map(|items| items.0.iter());
            inline.suffix = completion(
                state.entries.iter().chain(saved),
                &prefix,
                view.columns - col,
            );
        }
    }

    fn matches<'a>(
        &'a self,
        prefix: &'a str,
        recent: &'a [String],
    ) -> impl Iterator<Item = (&'a String, bool)> {
        self.saved
            .iter()
            .map(|s| (s, true))
            .chain(
                recent
                    .iter()
                    .filter(|s| !self.saved.contains(s))
                    .map(|s| (s, false)),
            )
            .filter(move |(s, _)| s.starts_with(prefix))
    }
}

impl TerminalView {
    pub(super) fn command_risky(&self) -> bool {
        let frame = self.frame.borrow();
        let Some(view) = frame.viewport else {
            return false;
        };
        let Some((row, _, _)) = view.cursor else {
            return false;
        };
        if view.mode.contains(TermMode::ALT_SCREEN) {
            return false;
        }
        let mut start = row * view.columns;
        while start > 0 && frame.cells[start - 1].flags.contains(CellFlags::WRAPLINE) {
            start -= view.columns;
        }
        let mut end = (row + 1) * view.columns;
        while end < frame.cells.len() && frame.cells[end - 1].flags.contains(CellFlags::WRAPLINE) {
            end += view.columns;
        }
        risky(
            &frame.cells[start..end]
                .iter()
                .map(|cell| cell.character)
                .collect::<String>(),
        )
    }

    pub(super) fn confirm_input(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session.as_ref().map(Arc::downgrade) else {
            return;
        };
        let answer = window.prompt(PromptLevel::Warning, "Production guard",
            Some("This input may run a destructive command or paste multiple lines. Continue in this pane?"),
            &["Cancel","Continue"],cx);
        cx.spawn(async move |view, cx| {
            if matches!(answer.await, Ok(1)) {
                let _ = view.update(cx, |view, cx| {
                    if view
                        .session
                        .as_ref()
                        .is_some_and(|s| session.ptr_eq(&Arc::downgrade(s)))
                    {
                        view.send(text, cx);
                    }
                });
            }
        })
        .detach();
    }

    pub(super) fn toggle_commands(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commands.inline = None;
        if self.commands.editor.take().is_some() {
            self.commands.path = None;
            self.commands.keys = None;
            self.commands.saved = Vec::new();
            self.commands.value = None;
            self.commands.message = None;
            self.focus.focus(window, cx);
        } else {
            self.open_commands(crate::preference_path("snippets.json"), window, cx);
        }
        cx.notify();
    }

    fn open_commands(
        &mut self,
        path: gpui_kit::Result<std::path::PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Command or template with {{value}}")
        });
        let value = cx.new(|cx| InputState::new(window, cx).placeholder("Value"));
        for field in [&editor, &value] {
            cx.subscribe(field, |view, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    view.commands.message = None;
                    cx.notify();
                }
            })
            .detach();
        }
        self.commands.message = None;
        match path.and_then(|p| {
            let saved = crate::read_json(&p)?;
            self.commands.path = Some(p);
            Ok(saved)
        }) {
            Ok(saved) => self.commands.saved = saved,
            Err(error) => self.commands.message = Some(error.to_string().into()),
        }
        let target = window.window_handle();
        let owner = cx.weak_entity();
        let primary = editor.focus_handle(cx);
        let secondary = value.focus_handle(cx);
        self.commands.keys = Some(cx.intercept_keystrokes(move |event, window, cx| {
            let key = &event.keystroke;
            if window.window_handle() != target
                || key.modifiers != Modifiers::default()
                || !matches!(key.key.as_str(), "tab" | "escape")
                || !(primary.is_focused(window) || secondary.is_focused(window))
            {
                return;
            }
            let _ = owner.update(cx, |view, cx| {
                if key.key == "escape" {
                    view.toggle_commands(window, cx);
                    cx.stop_propagation();
                } else if primary.is_focused(window)
                    && let Some(editor) = &view.commands.editor
                {
                    let prefix = editor.read(cx).value();
                    if !prefix.is_empty()
                        && let Some((item, _)) = view
                            .commands
                            .matches(&prefix, &view.commands.history.read().entries)
                            .next()
                        && item.as_str() != prefix.as_ref()
                    {
                        editor.update(cx, |input, cx| input.set_value(item.clone(), window, cx));
                        cx.stop_propagation();
                    }
                }
            });
        }));
        editor.focus_handle(cx).focus(window, cx);
        self.commands.editor = Some(editor);
        self.commands.value = Some(value);
    }

    fn edit_snippet(&mut self, command: &str, remove: bool, cx: &mut Context<Self>) {
        let Some(p) = self.commands.path.as_ref() else {
            return;
        };
        let result = update_snippets(p, command, remove, cx).map(|saved| {
            self.commands.saved = saved;
        });
        self.commands.message = Some(match result {
            Ok(()) if remove => {
                self.commands
                    .history
                    .read()
                    .entries
                    .retain(|s| s != command);
                "Snippet removed".into()
            }
            Ok(()) => "Saved locally in plain text".into(),
            Err(error) => error.to_string().into(),
        });
        cx.notify();
    }

    pub(super) fn command_panel(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let editor = self.commands.editor.as_ref()?;
        let value = self.commands.value.as_ref()?;
        let template = editor.read(cx).value().to_string();
        let variable = template.contains(VARIABLE);
        let named_parameters = template.split(VARIABLE).any(|part| part.contains("{{"));
        let replacement = value.read(cx).value();
        let command = (!named_parameters)
            .then(|| expand(&template, &replacement))
            .flatten();
        let warning = self.production && command.as_deref().is_some_and(risky);
        let saved = self.commands.saved.contains(&template);
        let save = template.clone();
        let state = self.commands.history.read();
        let mut panel = div()
            .id("command-panel")
            .occlude()
            .absolute()
            .top(ui::space::SM)
            .left(ui::space::SM)
            .right(ui::space::SM)
            .max_h(relative(0.9))
            .overflow_y_scroll()
            .p(ui::space::SM)
            .rounded(ui::tokens::PANEL_RADIUS)
            .bg(cx.theme().popover)
            .text_color(cx.theme().popover_foreground)
            .body_text(cx)
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .gap(ui::space::XS)
                    .items_center()
                    .child(div().flex_1().min_w_0().child(ui::input(editor)))
                    .child(
                        ui::button("save-snippet")
                            .ghost()
                            .label(if saved { "Remove" } else { "Save" })
                            .tooltip("Snippets are saved in plain text. Never save secrets.")
                            .disabled(
                                self.commands.path.is_none()
                                    || (!saved
                                        && (!single_line(&save) || save.len() > MAX_COMMAND)),
                            )
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.edit_snippet(&save, saved, cx)
                            })),
                    )
                    .child(
                        ui::button("insert-command")
                            .primary()
                            .label("Insert")
                            .disabled(
                                command.is_none() || self.disconnected || self.session.is_none(),
                            )
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if let Some(command) = &command {
                                    view.send(command.clone(), cx);
                                    if view.status.is_none() {
                                        view.commands.history.remember(template.clone(), false);
                                        view.toggle_commands(window, cx);
                                    }
                                }
                            })),
                    )
                    .child(
                        ui::button("close-commands")
                            .xsmall()
                            .ghost()
                            .icon(Icon::default().path("icons/close.svg"))
                            .on_click(
                                cx.listener(|view, _, window, cx| view.toggle_commands(window, cx)),
                            ),
                    ),
            )
            .when(variable && !named_parameters, |panel| {
                panel.child(ui::input(value))
            })
            .when(named_parameters, |panel| {
                panel.child("Fill in named parameters in Settings → Command library.")
            })
            .when(warning, |panel| {
                panel.child(
                    div()
                        .text_color(cx.theme().danger)
                        .child("PROD - Check this destructive command before pressing Enter"),
                )
            })
            .child(
                div()
                    .caption_text()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.commands.message.clone().unwrap_or_else(|| {
                        "Tab completes / Esc closes · Plain text only, no secrets".into()
                    })),
            );
        let prefix = editor.read(cx).value();
        panel = panel.child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .when(state.failed, |row| {
                    row.child(
                        div()
                            .caption_text()
                            .text_color(cx.theme().danger)
                            .child("History storage unavailable"),
                    )
                })
                .child(
                    ui::button("clear-command-history")
                        .xsmall()
                        .ghost()
                        .label("Clear history")
                        .tooltip("Clear recent commands for this connection only")
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.commands.history.clear();
                            view.commands.pending = None;
                            view.commands.inline = None;
                            cx.notify();
                        })),
                ),
        );
        for (index, (item, is_saved)) in self
            .commands
            .matches(&prefix, &state.entries)
            .take(8)
            .enumerate()
        {
            let item = item.clone();
            let field = editor.clone();
            panel = panel.child(
                div()
                    .id(("suggestion", index))
                    .flex()
                    .gap(ui::space::SM)
                    .px(ui::space::XS)
                    .py(ui::space::XS)
                    .cursor_pointer()
                    .hover(|style| style.bg(cx.theme().muted))
                    .child(
                        div()
                            .caption_text()
                            .text_color(cx.theme().muted_foreground)
                            .child(if is_saved { "Saved" } else { "Recent" }),
                    )
                    .child(div().truncate().child(item.clone()))
                    .on_click(move |_, window, cx| {
                        field.update(cx, |input, cx| input.set_value(item.clone(), window, cx));
                        field.focus_handle(cx).focus(window, cx);
                    }),
            );
        }
        Some(panel)
    }
}

pub(super) fn highlight(row: &mut [DisplayCell], colors: &crate::terminal_core::Palette) {
    let Some(default) = colors.foreground else {
        return;
    };
    let mut start = 0;
    while start < row.len() {
        if !row[start].character.is_ascii_alphanumeric() {
            start += 1;
            continue;
        }
        let mut end = start + 1;
        while end < row.len()
            && matches!(row[end].character,'a'..='z'|'A'..='Z'|'0'..='9'|'.'|':'|'_'|'-')
        {
            end += 1;
        }
        let offset = start;
        let token = &row[start..end];
        start = end;
        if !(3..=19).contains(&token.len()) || token[0].foreground != default {
            continue;
        }
        let mut bytes = [0u8; 19];
        for (byte, cell) in bytes.iter_mut().zip(token.iter()) {
            *byte = (cell.character as u8).to_ascii_lowercase();
        }
        let word = &bytes[..token.len()];
        let word = word.strip_suffix(b":").unwrap_or(word);
        let color = match word {
            b"error" | b"failed" | b"fatal" | b"panic" | b"critical" => 1,
            b"warn" | b"warning" => 3,
            b"success" | b"healthy" => 2,
            b"info" => 6,
            [h1, h2, b':', m1, m2, b':', s1, s2]
                if [h1, h2, m1, m2, s1, s2].iter().all(|c| c.is_ascii_digit()) =>
            {
                5
            }
            [code @ b'1'..=b'5', b'0'..=b'9', b'0'..=b'9'] if row_prefix_http(&row[..offset]) => {
                match code {
                    b'5' => 1,
                    b'4' => 3,
                    b'2' => 2,
                    _ => 6,
                }
            }
            _ if word.contains(&b'.')
                && std::str::from_utf8(word).is_ok_and(|s| {
                    s.split(':')
                        .next()
                        .unwrap_or_default()
                        .parse::<std::net::Ipv4Addr>()
                        .is_ok()
                }) =>
            {
                6
            }
            _ => continue,
        };
        if let Some(fg) = colors.ansi[color] {
            for cell in &mut row[offset..end] {
                if cell.foreground == default && Some(cell.background) == colors.background {
                    cell.foreground = fg;
                }
            }
        }
    }
}

fn row_prefix_http(prefix: &[DisplayCell]) -> bool {
    prefix
        .iter()
        .rev()
        .take(16)
        .any(|cell| cell.character == '/')
        && prefix[prefix.len().saturating_sub(16)..]
            .windows(5)
            .any(|w| {
                w.iter()
                    .map(|cell| cell.character.to_ascii_lowercase())
                    .eq("http/".chars())
            })
}

#[cfg(test)]
#[path = "../../../tests/unit/commands.rs"]
mod tests;

#[path = "../../../tests/smoke/commands.rs"]
mod smoke;
