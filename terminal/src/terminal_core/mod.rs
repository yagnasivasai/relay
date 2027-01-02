use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, TryLockError, Weak};
use std::thread;
use std::time::Duration;
#[cfg(feature = "terminal-diagnostics")]
use std::time::Instant;

use alacritty_terminal::Term;
use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
pub use alacritty_terminal::index::Point as GridPoint;
use alacritty_terminal::index::{Column, Line, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::{Config, cell::LineLength, color::Colors};
use alacritty_terminal::vte::ansi::{Color, CursorStyle, NamedColor};
use anyhow::{Result, anyhow};
#[cfg(not(windows))]
use portable_pty::native_pty_system;
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize};

#[cfg(windows)]
mod conpty;
mod input;
mod output;
mod process_wait;
mod scrollback;
pub use scrollback::{InitialScrollback, MAX_SAVED_SCROLLBACK_BYTES};
mod shell_directory;
pub mod ssh;
mod telnet;
mod transcript;

pub use alacritty_terminal::term::TermMode;
pub use alacritty_terminal::term::cell::Flags as CellFlags;
pub use alacritty_terminal::vte::ansi::CursorShape;

pub const MAX_INPUT_BYTES: usize = 64 * 1024;
#[derive(Clone)]
struct Events(Weak<async_channel::Sender<String>>);

impl EventListener for Events {
    fn send_event(&self, event: Event) {
        if let Event::PtyWrite(text) = event
            && let Some(writer) = self.0.upgrade()
        {
            let _ = writer.try_send(text);
        }
    }
}

#[derive(Clone, Copy)]
pub struct Size {
    pub rows: u16,
    pub columns: u16,
}

impl Size {
    pub fn checked(columns: u16, rows: u16) -> Result<Self> {
        if !(2..=500).contains(&columns) || !(1..=300).contains(&rows) {
            return Err(anyhow!("Invalid terminal dimensions"));
        }
        Ok(Self { rows, columns })
    }

    fn pty(self) -> PtySize {
        PtySize {
            rows: self.rows,
            cols: self.columns,
            pixel_width: 0,
            pixel_height: 0,
        }
    }
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        usize::from(self.rows)
    }

    fn screen_lines(&self) -> usize {
        usize::from(self.rows)
    }

    fn columns(&self) -> usize {
        usize::from(self.columns)
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct SearchOptions {
    pub match_case: bool,
    pub whole_word: bool,
    pub regex: bool,
}

#[derive(Clone)]
pub(crate) struct SearchPattern {
    expression: regex::Regex,
    pub search_padding: bool,
}

impl SearchPattern {
    pub fn new(query: &str, options: SearchOptions) -> Result<Self, regex::Error> {
        let mut source = if options.regex {
            query.to_owned()
        } else {
            regex::escape(query)
        };
        if options.whole_word {
            source = format!(r"\b(?:{source})\b");
        }
        let expression = regex::RegexBuilder::new(&source)
            .case_insensitive(!options.match_case)
            .size_limit(2 << 20)
            .build()?;
        Ok(Self {
            expression,
            search_padding: !options.regex && query.ends_with(' '),
        })
    }

    pub fn matches<'a>(
        &'a self,
        line: &'a str,
    ) -> impl Iterator<Item = std::ops::Range<usize>> + 'a {
        self.expression
            .find_iter(line)
            .filter(|hit| !hit.is_empty())
            .map(|hit| hit.range())
    }
}

/// One cumulative count per matching line, even for dense queries like a space.
#[derive(Default)]
pub(crate) struct SearchResults {
    pub revision: u64,
    history: usize,
    rows: Vec<(i32, usize)>,
    pub total: usize,
    pub index: usize,
}

impl SearchResults {
    pub fn step(&mut self, older: bool) {
        if self.total > 0 {
            let delta = if older { 1 } else { self.total - 1 };
            self.index = (self.index + delta) % self.total;
        }
    }

    // Rows are scanned newest first, but the renderer paints left to right.
    pub fn current(&self) -> Option<(i32, usize)> {
        let pos = self.rows.partition_point(|&(_, start)| start <= self.index);
        let (line, _) = *self.rows.get(pos.checked_sub(1)?)?;
        let end = self.rows.get(pos).map_or(self.total, |&(_, start)| start);
        Some((line, end - self.index - 1))
    }

    pub fn visible_match(&self, view: Viewport) -> Option<(usize, usize)> {
        let (line, occurrence) = self.current()?;
        let row = (line + view.display_offset as i32 + self.history as i32
            - view.history_size as i32) as usize;
        (row < view.rows).then_some((row, occurrence))
    }
}

struct State {
    term: Term<Events>,
    palette: Palette,
    revision: u64,
    content_revision: u64,
    ended: bool,
    shell_directory: Option<String>,
    projected_view: Option<Viewport>,
    row_revisions: Vec<u64>,
    #[cfg(feature = "terminal-diagnostics")]
    diagnostics: TerminalDiagnostics,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Palette {
    pub foreground: Option<u32>,
    pub background: Option<u32>,
    pub cursor: Option<u32>,
    pub selection: Option<u32>,
    pub ansi: [Option<u32>; 16],
}

#[cfg(feature = "terminal-diagnostics")]
#[derive(Clone, Copy, Default)]
pub struct TerminalDiagnostics {
    pub bytes_read: u64,
    pub reads: u64,
    pub parse_time: Duration,
    pub read_time: Duration,
    pub lock_wait: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayCell {
    pub character: char,
    pub foreground: u32,
    pub background: u32,
    pub flags: CellFlags,
    pub combining: [char; 4],
}

impl DisplayCell {
    pub fn is_spacer(self) -> bool {
        self.flags
            .intersects(CellFlags::WIDE_CHAR_SPACER | CellFlags::LEADING_WIDE_CHAR_SPACER)
    }

    pub fn append_text(self, output: &mut String) {
        if !self.is_spacer() {
            output.push(self.character);
            output.extend(self.combining.into_iter().take_while(|mark| *mark != '\0'));
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Viewport {
    pub revision: u64,
    pub content_revision: u64,
    pub columns: usize,
    pub rows: usize,
    pub cursor: Option<(usize, usize, CursorShape)>,
    pub cursor_blinking: bool,
    pub display_offset: usize,
    pub history_size: usize,
    pub ended: bool,
    pub mode: TermMode,
    pub background: u32,
    pub cursor_color: u32,
    pub selection_color: Option<u32>,
    pub(crate) selection: Option<(GridPoint, GridPoint)>,
}

impl Viewport {
    pub fn point_at(self, index: usize) -> GridPoint {
        let mut point = self.viewport_point(index);
        point.line.0 -= self.display_offset as i32;
        point
    }

    pub fn viewport_point(self, index: usize) -> GridPoint {
        GridPoint::new(
            Line((index / self.columns) as i32),
            Column(index % self.columns),
        )
    }

    pub fn visible_selection(self) -> Option<(usize, usize)> {
        let (start, end) = self.selection?;
        let index = |point: GridPoint| {
            (point.line.0 as isize + self.display_offset as isize) * self.columns as isize
                + point.column.0 as isize
        };
        let last = (self.rows * self.columns - 1) as isize;
        let (start, end) = (index(start), index(end));
        (end >= 0 && start <= last).then(|| (start.max(0) as usize, end.min(last) as usize))
    }
}

type Master = Arc<Mutex<Option<Box<dyn MasterPty + Send>>>>;
type RemoteResize = Box<dyn Fn(Size) -> std::io::Result<()> + Send + Sync>;

struct TransportIo {
    reader: Box<dyn Read + Send>,
    writer: Box<dyn Write + Send>,
    master: Option<Box<dyn MasterPty + Send>>,
    killer: Option<Box<dyn ChildKiller + Send + Sync>>,
    remote_resize: Option<RemoteResize>,
    shutdown: Option<Box<dyn FnOnce() + Send + Sync>>,
}

pub struct Session {
    state: Arc<Mutex<State>>,
    input: Option<Arc<async_channel::Sender<String>>>,
    master: Master,
    killer: Option<Box<dyn ChildKiller + Send + Sync>>,
    closing: Arc<AtomicBool>,
    remote_resize: Option<RemoteResize>,
    shutdown: Option<Box<dyn FnOnce() + Send + Sync>>,
    updates: async_channel::Sender<()>,
    notifications: async_channel::Receiver<()>,
}

fn native_error(error: impl std::fmt::Display) -> anyhow::Error {
    anyhow!(error.to_string())
}
impl Session {
    pub fn open_with_transcript(
        executable: String,
        args: Vec<String>,
        cwd: String,
        size: Size,
        history: u32,
        environment: Option<HashMap<String, String>>,
        transcript: Option<File>,
    ) -> Result<Self> {
        Self::open_with_scrollback(
            executable,
            args,
            cwd,
            size,
            history.into(),
            environment,
            transcript,
        )
    }

    pub fn open_with_scrollback(
        executable: String,
        args: Vec<String>,
        cwd: String,
        size: Size,
        scrollback: InitialScrollback<'_>,
        environment: Option<HashMap<String, String>>,
        transcript: Option<File>,
    ) -> Result<Self> {
        let mut command = CommandBuilder::new(executable);
        command.args(args);
        command.cwd(cwd);
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        if let Some(environment) = environment {
            command.env_clear();
            for (key, value) in environment {
                command.env(key, value);
            }
        }
        #[cfg(windows)]
        {
            conpty::open(command, size, scrollback, transcript)
        }
        #[cfg(not(windows))]
        {
            Self::open_native_pty(command, size, scrollback, transcript)
        }
    }

    #[cfg(not(windows))]
    fn open_native_pty(
        command: CommandBuilder,
        size: Size,
        scrollback: InitialScrollback<'_>,
        transcript: Option<File>,
    ) -> Result<Self> {
        let pair = native_pty_system()
            .openpty(size.pty())
            .map_err(native_error)?;
        let reader = pair.master.try_clone_reader().map_err(native_error)?;
        let writer = pair.master.take_writer().map_err(native_error)?;
        let child = pair.slave.spawn_command(command).map_err(native_error)?;
        drop(pair.slave);
        let killer = child.clone_killer();
        let terminal = Self::start(
            size,
            scrollback,
            TransportIo {
                reader,
                writer,
                master: Some(pair.master),
                killer: Some(killer),
                remote_resize: None,
                shutdown: None,
            },
            transcript,
        )?;
        process_wait::wait_for_exit(child, Arc::clone(&terminal.master)).map_err(native_error)?;
        Ok(terminal)
    }

    pub fn open_serial_with_transcript(
        port: &str,
        baud_rate: u32,
        size: Size,
        history: u32,
        transcript: Option<File>,
    ) -> Result<Self> {
        let mut reader = serial2::SerialPort::open(port, baud_rate)?;
        reader.set_read_timeout(Duration::from_millis(100))?;
        reader.set_write_timeout(Duration::from_secs(1))?;
        let writer = reader.try_clone()?;
        Self::start(
            size,
            history.into(),
            TransportIo {
                reader: Box::new(reader),
                writer: Box::new(writer),
                master: None,
                killer: None,
                remote_resize: None,
                shutdown: None,
            },
            transcript,
        )
    }

    pub fn open_telnet_with_transcript(
        host: &str,
        port: u16,
        size: Size,
        history: u32,
        transcript: Option<File>,
    ) -> Result<Self> {
        let (reader, writer) = telnet::connect(host, port, size)?;
        let shutdown = Box::new(reader.shutdown_handle()?);
        let remote_resize = Some(Box::new(writer.resize_handle()) as RemoteResize);
        Self::start(
            size,
            history.into(),
            TransportIo {
                reader: Box::new(reader),
                writer: Box::new(writer),
                master: None,
                killer: None,
                remote_resize,
                shutdown: Some(shutdown),
            },
            transcript,
        )
    }

    fn new(
        size: Size,
        scrollback: InitialScrollback<'_>,
    ) -> (Self, async_channel::Receiver<String>) {
        let (input, receiver) = async_channel::bounded(64);
        let input = Arc::new(input);
        let config = Config {
            scrolling_history: scrollback.limit.min(25_000) as usize,
            default_cursor_style: CursorStyle {
                blinking: true,
                ..CursorStyle::default()
            },
            ..Config::default()
        };
        let (updates, notifications) = async_channel::bounded(1);
        let mut term = Term::new(config, &size, Events(Arc::downgrade(&input)));
        scrollback::seed(&mut term, scrollback);
        let state = Arc::new(Mutex::new(State {
            term,
            palette: Palette::default(),
            revision: 0,
            content_revision: 0,
            ended: false,
            shell_directory: None,
            projected_view: None,
            row_revisions: Vec::new(),
            #[cfg(feature = "terminal-diagnostics")]
            diagnostics: TerminalDiagnostics::default(),
        }));
        (
            Self {
                state,
                updates,
                notifications,
                input: Some(input),
                master: Arc::new(Mutex::new(None)),
                killer: None,
                closing: Arc::new(AtomicBool::new(false)),
                remote_resize: None,
                shutdown: None,
            },
            receiver,
        )
    }

    fn start(
        size: Size,
        scrollback: InitialScrollback<'_>,
        io: TransportIo,
        transcript: Option<File>,
    ) -> Result<Self> {
        let TransportIo {
            mut reader,
            writer,
            master,
            killer,
            remote_resize,
            shutdown,
        } = io;
        let interrupted_by_timeout = master.is_none();
        let (mut terminal, receiver) = Self::new(size, scrollback);
        *terminal.master.lock().unwrap() = master;
        terminal.killer = killer;
        terminal.remote_resize = remote_resize;
        terminal.shutdown = shutdown;
        let writer_closing = Arc::clone(&terminal.closing);
        if interrupted_by_timeout {
            thread::Builder::new()
                .name("relay-pty-write".into())
                .spawn(move || {
                    let mut writer = writer;
                    while let Ok(text) = receiver.recv_blocking() {
                        if writer_closing.load(Ordering::Relaxed)
                            || writer.write_all(text.as_bytes()).is_err()
                        {
                            break;
                        }
                    }
                })
                .map_err(native_error)?;
        } else {
            input::start(receiver, writer, writer_closing).map_err(native_error)?;
        }
        let mut output =
            output::Output::new(&terminal, transcript, output::DirectoryTracking::Disabled);
        let closing = Arc::clone(&terminal.closing);
        thread::Builder::new()
            .name("relay-pty-read".into())
            .spawn(move || {
                let mut buffer = [0; 8192];
                while !interrupted_by_timeout || !closing.load(Ordering::Relaxed) {
                    #[cfg(feature = "terminal-diagnostics")]
                    let read_started = Instant::now();
                    let count = match reader.read(&mut buffer) {
                        Ok(0) => break,
                        Ok(count) => count,
                        Err(error)
                            if matches!(
                                error.kind(),
                                std::io::ErrorKind::Interrupted
                                    | std::io::ErrorKind::TimedOut
                                    | std::io::ErrorKind::WouldBlock
                            ) =>
                        {
                            continue;
                        }
                        Err(_) => break,
                    };
                    output.advance(
                        &buffer[..count],
                        #[cfg(feature = "terminal-diagnostics")]
                        read_started.elapsed(),
                    );
                }
            })
            .map_err(native_error)?;
        Ok(terminal)
    }

    /// Network transports share an asynchronous input queue and a bounded
    /// parser pool rather than starting blocking reader/writer threads.
    fn start_async(
        runtime: &tokio::runtime::Runtime,
        size: Size,
        scrollback: InitialScrollback<'_>,
        transcript: Option<File>,
        remote_resize: RemoteResize,
        shutdown: Box<dyn FnOnce() + Send + Sync>,
    ) -> (
        Self,
        async_channel::Receiver<String>,
        async_channel::Sender<bytes::Bytes>,
    ) {
        let (mut terminal, input) = Self::new(size, scrollback);
        terminal.remote_resize = Some(remote_resize);
        terminal.shutdown = Some(shutdown);
        let (outbound, inbound) = async_channel::bounded(32);
        let output = output::Output::new(&terminal, transcript, output::DirectoryTracking::Remote);
        runtime.spawn(output::run_async(output, inbound));
        (terminal, input, outbound)
    }
}

impl Session {
    pub fn input(&self, text: String) -> Result<bool> {
        if text.len() > MAX_INPUT_BYTES {
            return Err(anyhow!("Terminal input exceeds 64 KiB"));
        }
        let sender = self
            .input
            .as_ref()
            .ok_or_else(|| native_error("Terminal closed"))?;
        match sender.try_send(text) {
            Ok(()) => Ok(true),
            Err(async_channel::TrySendError::Full(_)) => Ok(false),
            Err(async_channel::TrySendError::Closed(_)) => {
                Err(native_error("Terminal input closed"))
            }
        }
    }

    pub fn resize(&self, columns: u16, rows: u16) -> Result<()> {
        let size = Size::checked(columns, rows)?;
        if let Some(master) = self.master.lock().unwrap().as_ref() {
            master.resize(size.pty()).map_err(native_error)?;
        }
        if let Some(resize) = &self.remote_resize {
            resize(size)?;
        }
        let mut state = self.state.lock().unwrap();
        if state.ended || self.closing.load(Ordering::Relaxed) {
            return Err(native_error("Terminal closed"));
        }
        state.term.resize(size);
        state.content_revision += 1;
        state.revision += 1;
        let _ = self.updates.try_send(());
        Ok(())
    }

    pub fn scroll(&self, lines: i32) {
        let mut state = self.state.lock().unwrap();
        let previous_offset = state.term.grid().display_offset();
        state.term.scroll_display(Scroll::Delta(lines));
        if state.term.grid().display_offset() != previous_offset {
            state.revision += 1;
            drop(state);
            let _ = self.updates.try_send(());
        }
    }

    pub fn select(&self, range: Option<(GridPoint, Option<GridPoint>)>) {
        let mut state = self.state.lock().unwrap();
        let clamp = |point: GridPoint| {
            GridPoint::new(
                Line(
                    point
                        .line
                        .0
                        .clamp(state.term.topmost_line().0, state.term.bottommost_line().0),
                ),
                Column(point.column.0.min(state.term.columns() - 1)),
            )
        };
        let selection = range.map(|(start, end)| {
            let mut selection = Selection::new(SelectionType::Simple, clamp(start), Side::Left);
            if let Some(end) = end {
                selection.update(clamp(end), Side::Right);
                selection.include_all();
            }
            selection
        });
        if state.term.selection != selection {
            state.term.selection = selection;
            state.revision += 1;
            let _ = self.updates.try_send(());
        }
    }

    pub fn extend_selection(&self, point: GridPoint, viewport_relative: bool) {
        let mut state = self.state.lock().unwrap();
        let offset = if viewport_relative {
            state.term.grid().display_offset() as i32
        } else {
            0
        };
        let point = GridPoint::new(
            Line(
                (point.line.0 - offset)
                    .clamp(state.term.topmost_line().0, state.term.bottommost_line().0),
            ),
            Column(point.column.0.min(state.term.columns() - 1)),
        );
        if let Some(selection) = &mut state.term.selection {
            let before = selection.clone();
            selection.update(point, Side::Right);
            selection.include_all();
            if *selection != before {
                state.revision += 1;
                let _ = self.updates.try_send(());
            }
        }
    }

    pub fn command_result(
        &self,
        line: usize,
        next: Option<usize>,
        continuation: bool,
    ) -> Option<String> {
        let state = self.state.lock().unwrap();
        let term = &state.term;
        let grid = term.grid();
        let history = grid.history_size() as i32;
        let start = Line(line as i32 - history);
        let last = Column(grid.columns() - 1);
        let end = next.map_or(grid.cursor.point.line, |row| Line(row as i32 - history));
        if start < grid.topmost_line() || end > grid.bottommost_line() || start >= end {
            return None;
        }
        if continuation {
            let text = term.bounds_to_string(
                GridPoint::new(start, Column(0)),
                GridPoint::new(Line(end.0 - 1), last),
            );
            return Some(text.trim_matches(['\r', '\n']).to_owned());
        }
        // Use the same prompt delimiters as command timestamp detection.
        let prompt = (0..grid.columns())
            .find(|&col| matches!(grid[start][Column(col)].c, '$' | '#' | '>' | '%' | '❯'))?;
        let mut column = prompt + 1;
        if column < grid.columns() && grid[start][Column(column)].c == ' ' {
            column += 1;
        }
        if column >= grid.columns() {
            return None;
        }
        let text = term.bounds_to_string(
            GridPoint::new(start, Column(column)),
            GridPoint::new(Line(end.0 - 1), last),
        );
        Some(command_transcript(&text, grid[start][Column(prompt)].c))
    }

    pub fn copy_selection(&self, clear: bool) -> Option<String> {
        let mut state = self.state.lock().unwrap();
        let text = state.term.selection_to_string();
        if clear && state.term.selection.take().is_some() {
            state.revision += 1;
            let _ = self.updates.try_send(());
        }
        text
    }

    pub fn history_size(&self) -> u32 {
        self.state.lock().unwrap().term.grid().history_size() as u32
    }

    pub fn shell_directory(&self) -> Option<String> {
        self.state.lock().ok()?.shell_directory.clone()
    }

    pub fn try_shell_directory(&self, previous: Option<&str>) -> Option<String> {
        let state = self.state.try_lock().ok()?;
        state
            .shell_directory
            .as_ref()
            .filter(|path| Some(path.as_str()) != previous)
            .cloned()
    }

    pub fn notifications(&self) -> async_channel::Receiver<()> {
        self.notifications.clone()
    }

    pub fn set_palette(&self, palette: Palette) {
        let mut state = self.state.lock().unwrap();
        state.palette = palette;
        state.projected_view = None;
        state.revision += 1;
        let _ = self.updates.try_send(());
    }

    /// Returns None while the parser owns the grid. An unchanged revision leaves
    /// the supplied cell allocation intact.
    pub fn try_snapshot(
        &self,
        previous_revision: Option<u64>,
        cells: &mut Vec<DisplayCell>,
    ) -> Result<Option<Viewport>> {
        let state = match self.state.try_lock() {
            Ok(state) => state,
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(error) => return Err(native_error(error)),
        };
        Ok(Some(Self::snapshot_grid(&state, previous_revision, cells)))
    }

    /// Project the viewport on a background worker, waiting for the parser if needed.
    pub fn snapshot(
        &self,
        previous_revision: Option<u64>,
        cells: &mut Vec<DisplayCell>,
    ) -> Result<Viewport> {
        let state = self.state.lock().map_err(native_error)?;
        Ok(Self::snapshot_grid(&state, previous_revision, cells))
    }

    /// Reuse rows in a caller-owned buffer, which can be older than the last displayed frame.
    /// The terminal damage tracker records changes until this reader consumes them.
    pub fn snapshot_cached(
        &self,
        displayed_revision: Option<u64>,
        buffer_revision: Option<u64>,
        cells: &mut Vec<DisplayCell>,
        changed_rows: &mut Vec<usize>,
    ) -> Result<Viewport> {
        use alacritty_terminal::term::TermDamage;
        let mut state = self.state.lock().map_err(native_error)?;
        let view = Self::viewport(&state);
        changed_rows.clear();
        if displayed_revision == Some(view.revision) {
            return Ok(view);
        }
        if state.projected_view != Some(view) {
            let previous = state.projected_view;
            let full = previous.is_none_or(|old| {
                old.columns != view.columns
                    || old.rows != view.rows
                    || old.display_offset != view.display_offset
                    || old.mode.contains(TermMode::ALT_SCREEN)
                        != view.mode.contains(TermMode::ALT_SCREEN)
            });
            let State {
                term,
                row_revisions,
                ..
            } = &mut *state;
            row_revisions.resize(view.rows, view.revision);
            match term.damage() {
                TermDamage::Partial(damage) if !full => {
                    for row in damage {
                        row_revisions[row.line] = view.revision;
                    }
                    // Highlighting depends on the displayed cursor row, even when hidden.
                    for cursor in [previous.and_then(|old| old.cursor), view.cursor]
                        .into_iter()
                        .flatten()
                    {
                        if let Some(revision) = row_revisions.get_mut(cursor.0) {
                            *revision = view.revision;
                        }
                    }
                }
                _ => row_revisions.fill(view.revision),
            }
            term.reset_damage();
            state.projected_view = Some(view);
        }
        let valid = buffer_revision.is_some_and(|revision| revision <= view.revision)
            && cells.len() == view.columns * view.rows;
        changed_rows.extend(state.row_revisions.iter().enumerate().filter_map(
            |(row, &revision)| {
                (!valid || buffer_revision.is_none_or(|old| old < revision)).then_some(row)
            },
        ));
        Self::project_rows(&state, view, cells, changed_rows.iter().copied());
        Ok(view)
    }

    fn snapshot_grid(
        state: &State,
        previous_revision: Option<u64>,
        cells: &mut Vec<DisplayCell>,
    ) -> Viewport {
        let view = Self::viewport(state);
        if previous_revision != Some(view.revision) {
            Self::project_rows(state, view, cells, 0..view.rows);
        }
        view
    }

    fn viewport(state: &State) -> Viewport {
        let columns = state.term.columns();
        let rows = state.term.screen_lines();
        let content = state.term.renderable_content();
        let background_color = Color::Named(NamedColor::Background);
        let default_background = rgb(content.colors, background_color, &state.palette);
        let cursor_row = content.cursor.point.line.0 + content.display_offset as i32;
        let cursor = (content.cursor.shape != CursorShape::Hidden
            && (0..rows as i32).contains(&cursor_row))
        .then_some((
            cursor_row as usize,
            content.cursor.point.column.0,
            content.cursor.shape,
        ));
        Viewport {
            revision: state.revision,
            content_revision: state.content_revision,
            columns,
            rows,
            cursor,
            cursor_blinking: state.term.cursor_style().blinking,
            display_offset: content.display_offset,
            history_size: state.term.grid().history_size(),
            ended: state.ended,
            mode: content.mode,
            background: default_background,
            selection_color: state.palette.selection,
            selection: content.selection.map(|range| (range.start, range.end)),
            cursor_color: rgb(
                content.colors,
                Color::Named(NamedColor::Cursor),
                &state.palette,
            ),
        }
    }

    fn project_rows(
        state: &State,
        view: Viewport,
        cells: &mut Vec<DisplayCell>,
        rows: impl Iterator<Item = usize>,
    ) {
        let visible_cells = view.columns * view.rows;
        cells.truncate(visible_cells);
        if cells.capacity() > visible_cells.saturating_mul(4) {
            cells.shrink_to(visible_cells);
        }
        cells.resize(
            visible_cells,
            DisplayCell {
                character: ' ',
                foreground: 0,
                background: 0,
                flags: CellFlags::empty(),
                combining: ['\0'; 4],
            },
        );
        let content = state.term.renderable_content();
        let foreground_color = Color::Named(NamedColor::Foreground);
        let background_color = Color::Named(NamedColor::Background);
        let mut foreground_cache = (
            foreground_color,
            rgb(content.colors, foreground_color, &state.palette),
        );
        let mut background_cache = (background_color, view.background);
        for row in rows {
            let line = Line(row as i32 - view.display_offset as i32);
            let start = row * view.columns;
            for (target, cell) in cells[start..start + view.columns]
                .iter_mut()
                .zip(&state.term.grid()[line][..])
            {
                if cell.fg != foreground_cache.0 {
                    foreground_cache = (cell.fg, rgb(content.colors, cell.fg, &state.palette));
                }
                if cell.bg != background_cache.0 {
                    background_cache = (cell.bg, rgb(content.colors, cell.bg, &state.palette));
                }
                let (mut foreground, mut background) = (foreground_cache.1, background_cache.1);
                if cell.flags.contains(CellFlags::INVERSE) {
                    std::mem::swap(&mut foreground, &mut background);
                }
                let mut combining = ['\0'; 4];
                for (target, source) in combining.iter_mut().zip(cell.zerowidth().unwrap_or(&[])) {
                    *target = *source;
                }
                *target = DisplayCell {
                    character: cell.c,
                    foreground,
                    background,
                    flags: cell.flags,
                    combining,
                };
            }
        }
    }

    #[cfg(test)]
    pub fn find_latest(&self, query: &str) -> Option<u32> {
        self.find_latest_until(query, || false)
    }

    #[cfg(test)]
    fn find_latest_until(&self, query: &str, cancelled: impl Fn() -> bool) -> Option<u32> {
        self.search_scrollback(
            &SearchPattern::new(query, Default::default()).ok()?,
            cancelled,
            true,
        )?
        .current()
        .map(|(line, _)| line.saturating_neg().max(0) as u32)
    }

    /// Search in small batches so typing or cancelling never holds up PTY parsing.
    pub(crate) fn search_scrollback(
        &self,
        pattern: &SearchPattern,
        cancelled: impl Fn() -> bool,
        first_only: bool,
    ) -> Option<SearchResults> {
        let (mut end, mut results) = {
            let state = self.state.lock().unwrap();
            (
                state.term.screen_lines() as i32,
                SearchResults {
                    revision: state.content_revision,
                    history: state.term.grid().history_size(),
                    ..Default::default()
                },
            )
        };
        // Reuse one buffer for the batch and search each row after releasing the grid lock.
        let mut text = String::new();
        let mut row_ends = [0; 32];
        loop {
            if cancelled() {
                return None;
            }
            let (first, count) = {
                let state = self.state.lock().unwrap();
                let grid = state.term.grid();
                end = end.min(state.term.screen_lines() as i32);
                let first = (end - row_ends.len() as i32).max(-(grid.history_size() as i32));
                if first >= end {
                    return Some(results);
                }
                text.clear();
                for (row, row_end) in (first..end).rev().zip(&mut row_ends) {
                    let row = &grid[Line(row)];
                    let cells = if pattern.search_padding {
                        &row[..]
                    } else {
                        &row[..row.line_length()]
                    };
                    text.reserve(cells.len());
                    for cell in cells {
                        if !cell.flags.intersects(
                            CellFlags::WIDE_CHAR_SPACER | CellFlags::LEADING_WIDE_CHAR_SPACER,
                        ) {
                            text.push(cell.c);
                            if let Some(marks) = cell.zerowidth() {
                                text.extend(marks);
                            }
                        }
                    }
                    *row_end = text.len();
                }
                (first, (end - first) as usize)
            };
            let mut row_start = 0;
            for (index, &row_end) in row_ends[..count].iter().enumerate() {
                let count = pattern.matches(&text[row_start..row_end]).count();
                row_start = row_end;
                if count > 0 {
                    let line = end - 1 - index as i32;
                    results.rows.push((line, results.total));
                    results.total += count;
                    if first_only {
                        return Some(results);
                    }
                }
            }
            end = first;
        }
    }

    pub fn scroll_to(&self, offset: u32) {
        let mut state = self.state.lock().unwrap();
        let delta = offset.min(state.term.grid().history_size() as u32) as i32
            - state.term.grid().display_offset() as i32;
        if delta == 0 {
            return;
        }
        state.term.scroll_display(Scroll::Delta(delta));
        state.revision += 1;
        drop(state);
        let _ = self.updates.try_send(());
    }

    #[cfg(feature = "terminal-diagnostics")]
    pub fn diagnostics(&self) -> TerminalDiagnostics {
        self.state.lock().unwrap().diagnostics
    }

    pub fn close(&mut self) {
        self.closing.store(true, Ordering::Relaxed);
        if let Some(shutdown) = self.shutdown.take() {
            shutdown();
        }
        self.input.take();
        if let Some(mut killer) = self.killer.take() {
            let master = Arc::clone(&self.master);
            thread::spawn(move || {
                let _ = killer.kill();
                process_wait::close_master(&master);
            });
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}

fn rgb(colors: &Colors, color: Color, palette: &Palette) -> u32 {
    let index = match color {
        Color::Spec(rgb) => return pack(rgb.r, rgb.g, rgb.b),
        Color::Indexed(index) => usize::from(index),
        Color::Named(name) => name as usize,
    };
    if let Some(rgb) = colors[index] {
        return pack(rgb.r, rgb.g, rgb.b);
    }
    const ANSI: [u32; 16] = [
        0x000000, 0xcd0000, 0x00cd00, 0xcdcd00, 0x0000ee, 0xcd00cd, 0x00cdcd, 0xe5e5e5, 0x7f7f7f,
        0xff0000, 0x00ff00, 0xffff00, 0x5c5cff, 0xff00ff, 0x00ffff, 0xffffff,
    ];
    match index {
        0..=15 => palette.ansi[index].unwrap_or(ANSI[index]),
        16..=231 => {
            let value = index - 16;
            let steps = [0, 95, 135, 175, 215, 255];
            pack(steps[value / 36], steps[value / 6 % 6], steps[value % 6])
        }
        232..=255 => {
            let shade = 8 + 10 * (index - 232) as u8;
            pack(shade, shade, shade)
        }
        value if value == NamedColor::Background as usize => palette.background.unwrap_or(0),
        value if value == NamedColor::Cursor as usize => {
            palette.cursor.or(palette.foreground).unwrap_or(0xe5e5e5)
        }
        _ => palette.foreground.unwrap_or(0xe5e5e5),
    }
}

fn command_transcript(text: &str, prompt: char) -> String {
    let text = text.trim_matches(['\r', '\n']);
    // Git Bash prints the user, environment and directory above the next $ prompt.
    if matches!(prompt, '$' | '#')
        && let Some((output, header)) = text.rsplit_once('\n')
    {
        let mut fields = header.split_whitespace();
        if fields.next().is_some_and(|host| host.contains('@'))
            && matches!(
                fields.next(),
                Some("MINGW64" | "MINGW32" | "MSYS" | "UCRT64" | "CLANG64" | "CLANGARM64")
            )
            && fields.next().is_some()
        {
            return output.trim_end_matches(['\r', '\n']).to_owned();
        }
    }
    text.to_owned()
}

fn pack(red: u8, green: u8, blue: u8) -> u32 {
    u32::from(red) << 16 | u32::from(green) << 8 | u32::from(blue)
}

#[cfg(test)]
#[path = "../../../tests/unit/viewport.rs"]
mod tests;

#[cfg(all(test, windows))]
#[path = "../../../tests/unit/session_scaling.rs"]
mod session_scaling;
