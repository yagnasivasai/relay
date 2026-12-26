use crate::ui;
use crate::ui::RelayStyle as _;
#[path = "commands.rs"]
pub(crate) mod commands;
use crate::appearance::{TabAnimation, TerminalTheme};
use crate::profiles::{Profile, Transport};
use crate::sftp_browser::SftpBrowser;
use crate::terminal_core::ssh::{AuthChallenge, LinuxHealth, LinuxRates, SshConnection};
use crate::terminal_core::{CellFlags, DisplayCell, Session, TermMode};
use crate::terminal_element::{Frame, TerminalGrid, TerminalOverlay, grid_size};
use crate::terminal_font::{DEFAULT_FONT_SIZE, TerminalTypography, set_font_size};
use crate::{
    ClosePane, CopySelection, DecreaseTerminalFontSize, DismissSearch, DismissSftp,
    DismissTerminalOutput, Find, IncreaseTerminalFontSize, Paste, ReadTerminalOutput,
    ResetTerminalFontSize, ToggleSftp,
};
use gpui_kit::component::{
    ActiveTheme, Icon, Sizable,
    button::ButtonVariants,
    dock::{BasePanel, Panel, PanelEvent, PanelInfo, PanelState},
    input::{InputEvent, InputState, Textarea, TextareaState},
    tooltip::Tooltip,
};
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

pub(crate) const PANEL_NAME: &str = "RelayTerminal";

const CURSOR_BLINK_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Clone)]
struct SftpResize {
    terminal: EntityId,
    width: Pixels,
    start_x: Cell<Pixels>,
}

impl Render for SftpResize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

struct SshPrompt {
    challenge: AuthChallenge,
    fields: Vec<Entity<InputState>>,
    remember: bool,
}

enum ScrollRequest {
    Lines(i32),
    Offset(u32),
}

struct ScrollQueue {
    requests: async_channel::Sender<ScrollRequest>,
    _task: Task<()>,
}

impl ScrollQueue {
    fn new(session: &Arc<Session>, cx: &App) -> (Self, async_channel::Receiver<()>) {
        let (requests, pending) = async_channel::unbounded();
        let (completed, scrolled) = async_channel::bounded(1);
        let output = session.notifications();
        let session = Arc::downgrade(session);
        let task = cx.background_executor().spawn(async move {
            while let Ok(request) = pending.recv().await {
                let Some(session) = session.upgrade() else {
                    break;
                };
                match request {
                    ScrollRequest::Lines(lines) => session.scroll(lines),
                    ScrollRequest::Offset(offset) => session.scroll_to(offset),
                }
                if output.is_closed() {
                    let _ = completed.try_send(());
                }
            }
        });
        (
            Self {
                requests,
                _task: task,
            },
            scrolled,
        )
    }
}

pub struct TerminalView {
    commands: commands::Commands,
    production: bool,
    profile: Profile,
    focus: FocusHandle,
    frame: Rc<RefCell<Frame>>,
    grid: Entity<TerminalGrid>,
    snapshot_dirty: bool,
    snapshot_task: Option<Task<()>>,
    spare_cells: Vec<DisplayCell>,
    initial_size: async_channel::Sender<crate::terminal_core::Size>,
    session: Option<Arc<Session>>,
    ssh: Option<SshConnection>,
    ssh_reconnected_at: Option<Instant>,
    health_task: Option<Task<()>>,
    health: Option<Result<(LinuxHealth, LinuxRates), SharedString>>,
    sftp: Option<Entity<SftpBrowser>>,
    sftp_visible: bool,
    sftp_width: Pixels,
    selection: Option<(usize, usize)>,
    selection_anchor: Option<usize>,
    cursor_visible: bool,
    cursor_timer: Option<Task<()>>,
    search: Entity<InputState>,
    search_open: bool,
    readout: Option<Entity<TextareaState>>,
    status: Option<SharedString>,
    disconnected: bool,
    ssh_prompt: Option<SshPrompt>,
    _session_task: Task<()>,
    _prompt_task: Task<()>,
    _search_subscription: Subscription,
    _theme_subscription: Subscription,
    _font_subscription: Subscription,
    applied_theme: TerminalTheme,
    search_task: Option<Task<()>>,
    scroll_queue: Option<ScrollQueue>,
    scroll_remainder: f32,
    scrollbar_visible: bool,
    scrollbar_dragging: bool,
    scrollbar_timer: Option<Task<()>>,
}

impl TerminalView {
    pub fn new(profile: Profile, smoke: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx));
        let subscription = cx.subscribe(&search, |view, input, event, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                let query = input.read(cx).value().to_string();
                view.find(query, cx);
            }
        });
        let (initial_size, geometry) = async_channel::bounded(1);
        let theme_subscription = cx.observe_global::<TerminalTheme>(|view, cx| {
            if view.profile.color_scheme.is_none() {
                view.snapshot_dirty = true;
                cx.notify();
            }
        });
        let font_subscription = cx.observe_global::<TerminalTypography>(|view, cx| {
            view.frame.borrow_mut().typography = TerminalTypography::current(cx);
            view.selection_anchor = None;
            view.scroll_remainder = 0.;
            view.set_selection(None, cx);
            App::notify(cx, view.grid.entity_id());
            cx.notify();
        });
        let (session_task, prompt_task) =
            Self::start_session(profile.clone(), smoke, false, geometry, window, cx);
        let frame = Rc::new(RefCell::new(Frame::new(TerminalTypography::current(cx))));
        let grid = cx.new(|_| TerminalGrid {
            frame: frame.clone(),
            selection: None,
            smoke,
        });
        let production = commands::production(&profile.name)
            || match &profile.transport {
                Transport::Ssh(ssh) => commands::production(&ssh.host),
                Transport::Telnet { host, .. } => commands::production(host),
                _ => false,
            };
        Self {
            commands: commands::Commands::new(&profile, cx),
            production,
            profile,
            focus: cx.focus_handle(),
            frame,
            grid,
            snapshot_dirty: false,
            snapshot_task: None,
            spare_cells: Vec::new(),
            initial_size,
            session: None,
            ssh: None,
            ssh_reconnected_at: None,
            health_task: None,
            health: None,
            sftp: None,
            sftp_visible: false,
            sftp_width: px(350.),
            selection: None,
            selection_anchor: None,
            cursor_visible: true,
            cursor_timer: None,
            search,
            search_open: false,
            readout: None,
            status: None,
            disconnected: false,
            _session_task: session_task,
            _prompt_task: prompt_task,
            ssh_prompt: None,
            _search_subscription: subscription,
            _theme_subscription: theme_subscription,
            _font_subscription: font_subscription,
            applied_theme: TerminalTheme::default(),
            search_task: None,
            scroll_queue: None,
            scroll_remainder: 0.,
            scrollbar_visible: false,
            scrollbar_dragging: false,
            scrollbar_timer: None,
        }
    }

    fn start_session(
        profile: Profile,
        smoke: bool,
        reconnecting: bool,
        geometry: async_channel::Receiver<crate::terminal_core::Size>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (Task<()>, Task<()>) {
        let (send_prompt, prompts) = async_channel::bounded::<AuthChallenge>(1);
        let prompt_task = cx.spawn_in(window, async move |view, cx| {
            while let Ok(challenge) = prompts.recv().await {
                if !matches!(
                    cx.update(|window, cx| {
                        view.update(cx, |view, cx| {
                            let fields: Vec<_> = challenge
                                .prompts
                                .iter()
                                .map(|prompt| {
                                    cx.new(|cx| InputState::new(window, cx).masked(!prompt.echo))
                                })
                                .collect();
                            if let Some(first) = fields.first().cloned() {
                                window.on_next_frame(move |window, cx| {
                                    first.focus_handle(cx).focus(window, cx)
                                });
                            }
                            view.ssh_prompt = Some(SshPrompt {
                                challenge,
                                fields,
                                remember: false,
                            });
                            cx.notify();
                        })
                    }),
                    Ok(Ok(()))
                ) {
                    break;
                }
            }
        });
        let executor = cx.background_executor().clone();
        let initial_fallback = grid_size(
            Bounds::new(point(px(0.), px(0.)), window.viewport_size()),
            TerminalTypography::current(cx),
        );
        let sizing = executor.clone();
        let launch = executor.spawn(async move {
            let palette = profile.palette()?;
            let recorded = || -> gpui_kit::Result<Option<std::fs::File>> {
                if smoke
                    || cfg!(test)
                    || std::env::args_os().any(|arg| arg == "--workspace-smoke")
                    || !crate::session_log::enabled()?
                {
                    return Ok(None);
                }
                Ok(Some(crate::session_log::create(&profile)?))
            };
            let (transcript, log_notice) = match recorded() {
                Ok(file) => (file, None),
                Err(error) => (
                    None,
                    Some(format!("Could not start session log: {error:#}")),
                ),
            };
            let size = crate::terminal_core::Size::checked(100, 32)?;
            if let Transport::Ssh(ssh) = &profile.transport {
                let connection = SshConnection::connect_with_prompts(
                    ssh.connection_options(&profile.id)?,
                    Some(send_prompt),
                )
                .await?;
                let size = if let Ok(size) = geometry.try_recv() {
                    size
                } else {
                    sizing.timer(Duration::from_millis(150)).await;
                    geometry.try_recv().unwrap_or(initial_fallback)
                };
                let session =
                    connection.terminal_with_transcript(size, profile.scrollback, transcript)?;
                session.set_palette(palette);
                return gpui_kit::Result::<_>::Ok((
                    Arc::new(session),
                    Some(connection),
                    log_notice,
                ));
            }
            if let Transport::Serial { port, baud_rate } = &profile.transport {
                let session = Session::open_serial_with_transcript(
                    port,
                    *baud_rate,
                    size,
                    profile.scrollback,
                    transcript,
                )?;
                session.set_palette(palette);
                return gpui_kit::Result::<_>::Ok((Arc::new(session), None, log_notice));
            }
            if let Transport::Telnet { host, port } = &profile.transport {
                let session = Session::open_telnet_with_transcript(
                    host,
                    *port,
                    size,
                    profile.scrollback,
                    transcript,
                )?;
                session.set_palette(palette);
                return gpui_kit::Result::<_>::Ok((Arc::new(session), None, log_notice));
            }
            let (shell, args) = profile.command()?;
            let cwd = match profile.cwd {
                Some(directory) => directory,
                None => std::env::current_dir()?,
            };
            let mut env: std::collections::HashMap<_, _> = std::env::vars_os()
                .filter_map(|(key, value)| {
                    Some((key.into_string().ok()?, value.into_string().ok()?))
                })
                .collect();
            env.extend([
                ("TERM".to_string(), "xterm-256color".to_string()),
                ("COLORTERM".to_string(), "truecolor".to_string()),
                ("TERM_PROGRAM".to_string(), "Relay".to_string()),
            ]);
            for (key, value) in profile.env {
                if cfg!(windows) {
                    env.retain(|name, _| !name.eq_ignore_ascii_case(&key));
                }
                env.insert(key, value);
            }
            let session = Session::open_with_transcript(
                shell,
                args,
                cwd.to_string_lossy().into_owned(),
                size,
                profile.scrollback,
                Some(env),
                transcript,
            )?;
            session.set_palette(palette);
            if smoke {
                session.input(format!("echo {}\r", crate::terminal_element::SMOKE_MARKER))?;
            }
            gpui_kit::Result::<_>::Ok((Arc::new(session), None, log_notice))
        });
        let window_handle = window.window_handle();
        let session_task = cx.spawn(async move |view, cx| {
            match launch.await {
                Ok((session, ssh, log_notice)) => {
                    let reconnected = reconnecting && ssh.is_some();
                    let updates = session.notifications();
                    let Ok(scrolled) = view.update(cx, |view, cx| {
                        view.ssh_prompt = None;
                        let (scroll_queue, scrolled) = ScrollQueue::new(&session, cx);
                        view.scroll_queue = Some(scroll_queue);
                        view.session = Some(session);
                        view.snapshot_dirty = true;
                        view.status = ssh
                            .as_ref()
                            .and_then(SshConnection::authentication_notice)
                            .map(str::to_owned)
                            .or(log_notice)
                            .map(Into::into);
                        view.ssh = ssh;
                        if reconnected && TabAnimation::motion_allowed(cx) {
                            view.ssh_reconnected_at = Some(Instant::now());
                        }
                        cx.notify();
                        scrolled
                    }) else {
                        return;
                    };
                    if reconnected {
                        let _ = window_handle.update(cx, |_, window, _| window.refresh());
                    }
                    while updates.recv().await.is_ok() {
                        if view
                            .update(cx, |view, cx| {
                                if let Some(browser) = &view.sftp
                                    && let Some(path) = view
                                        .session
                                        .as_ref()
                                        .and_then(|session| session.try_shell_directory())
                                {
                                    browser.update(cx, |browser, cx| {
                                        browser.shell_directory_changed(path, cx)
                                    });
                                }
                                view.snapshot_dirty = true;
                                if view.snapshot_task.is_none() {
                                    cx.notify();
                                }
                            })
                            .is_err()
                        {
                            return;
                        }
                        // A single pending notification covers any burst between frames.
                        executor.timer(Duration::from_micros(8333)).await;
                    }
                    let _ = view.update(cx, |view, cx| {
                        view.disconnected = true;
                        view.health_task = None;
                        view.health = None;
                        view.status = Some("Session ended".into());
                        view.snapshot_dirty = true;
                        cx.notify();
                    });
                    let _ = window_handle.update(cx, |_, window, _| window.refresh());
                    while scrolled.recv().await.is_ok() {
                        if view
                            .update(cx, |view, cx| {
                                view.snapshot_dirty = true;
                                if view.snapshot_task.is_none() {
                                    cx.notify();
                                }
                            })
                            .is_err()
                        {
                            return;
                        }
                    }
                }
                Err(error) => {
                    let _ = view.update(cx, |view, cx| {
                        view.disconnected = true;
                        view.ssh_prompt = None;
                        view.status = Some(format!("Could not open terminal: {error:#}").into());
                        cx.notify();
                    });
                    let _ = window_handle.update(cx, |_, window, _| window.refresh());
                }
            }
        });
        (session_task, prompt_task)
    }

    pub(crate) fn broadcast_target(&self) -> Option<(String, SshConnection)> {
        let Transport::Ssh(profile) = &self.profile.transport else {
            return None;
        };
        let ssh = self
            .ssh
            .as_ref()
            .filter(|_| !self.disconnected && self.session.is_some())?;
        Some((
            format!(
                "{} ({}@{}:{})",
                self.profile.name, profile.user, profile.host, profile.port
            ),
            ssh.clone(),
        ))
    }

    pub(crate) fn is_disconnected(&self) -> bool {
        self.disconnected
    }

    pub(crate) fn ssh_reconnected_at(&self) -> Option<Instant> {
        self.ssh_reconnected_at
    }

    fn reconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_remote();
        self.health_task = None;
        self.health = None;
        self.commands = commands::Commands::new(&self.profile, cx);
        self.sftp = None;
        self.sftp_visible = false;
        self.scroll_queue = None;
        self.scroll_remainder = 0.;
        self.session = None;
        self.frame = Rc::new(RefCell::new(Frame::new(TerminalTypography::current(cx))));
        self.snapshot_dirty = false;
        self.snapshot_task = None;
        self.applied_theme = TerminalTheme::default();
        self.spare_cells = Vec::new();
        self.selection = None;
        self.grid.update(cx, |grid, cx| {
            grid.frame = self.frame.clone();
            grid.selection = None;
            cx.notify();
        });
        self.selection_anchor = None;
        self.reset_cursor_blink();
        self.search_task = None;
        self.readout = None;
        self.disconnected = false;
        self.ssh_reconnected_at = None;
        self.status = Some("Connectingâ€¦".into());
        self.ssh_prompt = None;
        let (initial_size, geometry) = async_channel::bounded(1);
        self.initial_size = initial_size;
        (self._session_task, self._prompt_task) =
            Self::start_session(self.profile.clone(), false, true, geometry, window, cx);
        self.focus.focus(window, cx);
        window.refresh();
        cx.notify();
    }

    fn stop_remote(&mut self) {
        // The session and browser retain their own references until they close.
        // A pooled connection stays alive for other tabs.
        self.ssh = None;
    }

    fn mode(&self) -> TermMode {
        self.frame
            .borrow()
            .viewport
            .map_or(TermMode::empty(), |view| view.mode)
    }

    fn send(&mut self, text: String, cx: &mut Context<Self>) {
        self.commands.inline = None;
        if self.disconnected {
            return;
        }
        if let Some(session) = &self.session {
            self.status = match session.input(text) {
                Ok(true) => None,
                Ok(false) => Some("Terminal input queue is full".into()),
                Err(error) => Some(error.to_string().into()),
            };
            self.reset_cursor_blink();
            cx.notify();
        }
    }

    pub(crate) fn accepts_library_command(&self) -> bool {
        !self.disconnected && self.session.is_some() && !self.mode().contains(TermMode::ALT_SCREEN)
    }

    pub(crate) fn insert_library_command(
        &mut self,
        command: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.accepts_library_command() || !commands::valid_snippet(command) {
            return;
        }
        let text = if self.mode().contains(TermMode::BRACKETED_PASTE) {
            format!("\x1b[200~{command}\x1b[201~")
        } else {
            command.to_owned()
        };
        if self.production && commands::risky(command) {
            self.confirm_input(text, window, cx);
        } else {
            self.send(text, cx);
        }
    }

    fn reset_cursor_blink(&mut self) {
        self.cursor_visible = true;
        self.cursor_timer = None;
    }

    fn request_snapshot(&mut self, cx: &mut Context<Self>) {
        if !self.snapshot_dirty || self.snapshot_task.is_some() {
            return;
        }
        let Some(session) = self.session.as_ref().map(Arc::downgrade) else {
            return;
        };
        self.snapshot_dirty = false;
        let theme = cx
            .try_global::<TerminalTheme>()
            .copied()
            .unwrap_or_default();
        let palette = if self.profile.color_scheme.is_none() && theme != self.applied_theme {
            self.applied_theme = theme;
            Some(theme.palette())
        } else {
            None
        };
        let revision = self.frame.borrow().viewport.map(|view| view.revision);
        // Preserve the displayed cells for paint and selection while the worker fills the spare.
        let mut cells = std::mem::take(&mut self.spare_cells);
        let highlight = self.profile.color_scheme.is_none();
        let snapshot = cx.background_executor().spawn(async move {
            let session = session.upgrade()?;
            if let Some(palette) = palette {
                session.set_palette(palette);
            }
            let result = session.snapshot(revision, &mut cells);
            if highlight
                && let Ok(view) = &result
                && Some(view.revision) != revision
                && !view.mode.contains(TermMode::ALT_SCREEN)
            {
                let colors = theme.palette();
                for (index, row) in cells.chunks_exact_mut(view.columns).enumerate() {
                    if view.cursor.is_none_or(|cursor| cursor.0 != index) {
                        commands::highlight(row, &colors);
                    }
                }
            }
            Some((result, cells))
        });
        self.snapshot_task = Some(cx.spawn(async move |view, cx| {
            let Some((result, mut cells)) = snapshot.await else {
                return;
            };
            let _ = view.update(cx, |view, cx| {
                view.snapshot_task = None;
                let mut changed = false;
                match result {
                    Ok(viewport) if Some(viewport.revision) != revision => {
                        let mut frame = view.frame.borrow_mut();
                        frame.viewport = Some(viewport);
                        std::mem::swap(&mut frame.cells, &mut cells);
                        view.commands.refresh_inline(&frame, cx);
                        changed = true;
                        App::notify(cx, view.grid.entity_id());
                    }
                    Ok(_) => {}
                    Err(error) => eprintln!("Terminal snapshot: {error}"),
                }
                let visible_cells = view.frame.borrow().cells.len();
                if cells.capacity() <= visible_cells.saturating_mul(4) {
                    view.spare_cells = cells;
                }
                if changed || view.snapshot_dirty {
                    cx.notify();
                }
            });
        }));
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if let Some(readout) = &self.readout {
            if key.key == "escape" {
                self.dismiss_terminal_output(window, cx);
            } else {
                readout.focus_handle(cx).focus(window, cx);
            }
            cx.stop_propagation();
            return;
        }
        let modifiers = &key.modifiers;
        if key.key == "tab"
            && *modifiers == Modifiers::default()
            && let Some(suffix) = self.commands.suggestion()
            && self.focus.is_focused(window)
            && self.selection.is_none()
            && self.ssh_prompt.is_none()
        {
            self.send(suffix.to_string(), cx);
            cx.stop_propagation();
            return;
        }
        if key.key == "escape" && self.commands.suggestion().is_some() {
            self.commands.inline = None;
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if !modifiers.platform && !modifiers.alt {
            if modifiers.control && modifiers.shift && key.key == "space" {
                self.toggle_commands(window, cx);
                cx.stop_propagation();
                return;
            }
            let copy_key = modifiers.control && !modifiers.shift && key.key == "c"
                || modifiers.control && !modifiers.shift && key.key == "insert";
            let paste_key = modifiers.control && !modifiers.shift && key.key == "v"
                || modifiers.shift && !modifiers.control && key.key == "insert";
            if copy_key && self.selected_range().is_some() {
                self.copy_selection(cx);
                self.set_selection(None, cx);
                cx.stop_propagation();
                return;
            }
            if paste_key {
                self.paste_clipboard(window, cx);
                cx.stop_propagation();
                return;
            }
        }
        if let Some(text) = terminal_key_text(key, || self.mode().contains(TermMode::APP_CURSOR)) {
            let next = self.commands.expect_echo(&self.frame.borrow(), &text);
            let submission = if text == "\r" && self.ssh_prompt.is_none() {
                self.commands.inline.take()
            } else {
                None
            };
            if self.production && text == "\r" && self.command_risky() {
                self.confirm_input(text, window, cx);
            } else {
                self.send(text, cx);
                if self.status.is_none() && !self.disconnected && self.session.is_some() {
                    if let Some(inline) = submission {
                        self.commands.submitted(&self.frame.borrow(), inline);
                    }
                    self.commands.inline = next;
                }
            }
            cx.stop_propagation();
        }
    }

    fn cell_at(&self, position: Point<Pixels>) -> Option<usize> {
        let frame = self.frame.borrow();
        let viewport = frame.viewport?;
        let origin = frame.bounds?.origin;
        let cell = frame.typography.cell;
        let column = ((position.x - origin.x) / cell.width) as usize;
        let row = ((position.y - origin.y) / cell.height) as usize;
        Some(row.min(viewport.rows - 1) * viewport.columns + column.min(viewport.columns - 1))
    }

    fn word_at(&self, position: Point<Pixels>) -> Option<(usize, usize)> {
        let index = self.cell_at(position)?;
        let frame = self.frame.borrow();
        word_range(&frame.cells, frame.viewport?.columns, index)
    }

    fn selected_range(&self) -> Option<(usize, usize)> {
        self.selection
            .map(|(start, end)| (start.min(end), start.max(end)))
    }

    fn set_selection(&mut self, selection: Option<(usize, usize)>, cx: &mut Context<Self>) {
        if self.selection == selection {
            return;
        }
        self.selection = selection;
        let range = self.selected_range();
        self.grid.update(cx, |grid, cx| {
            grid.selection = range;
            cx.notify();
        });
    }

    fn copy(&mut self, _: &CopySelection, _: &mut Window, cx: &mut Context<Self>) {
        self.copy_selection(cx);
    }
    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        self.paste_clipboard(window, cx);
    }
    fn copy_selection(&mut self, cx: &mut Context<Self>) {
        let Some((start, end)) = self.selected_range() else {
            return;
        };
        let frame = self.frame.borrow();
        let Some(view) = frame.viewport else { return };
        let Some(cells) = frame.cells.get(start..=end) else {
            return;
        };
        let mut text = String::new();
        for (offset, cell) in cells.iter().enumerate() {
            if offset > 0
                && (start + offset) % view.columns == 0
                && !frame.cells[start + offset - 1]
                    .flags
                    .contains(CellFlags::WRAPLINE)
            {
                text.truncate(text.trim_end_matches(' ').len());
                text.push('\n');
            }
            cell.append_text(&mut text);
        }
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn read_terminal_output(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut text = String::new();
        {
            let frame = self.frame.borrow();
            if let Some(view) = frame.viewport {
                for row in frame.cells.chunks_exact(view.columns) {
                    for cell in row {
                        cell.append_text(&mut text);
                    }
                    if !row
                        .last()
                        .is_some_and(|cell| cell.flags.contains(CellFlags::WRAPLINE))
                    {
                        text.truncate(text.trim_end_matches(' ').len());
                        text.push('\n');
                    }
                }
            }
        }
        let text = text.trim_end_matches([' ', '\n']);
        let state = cx.new(|cx| {
            TextareaState::new(window, cx).default_value(if text.is_empty() {
                "No visible terminal output."
            } else {
                text
            })
        });
        let focus = state.focus_handle(cx);
        self.readout = Some(state);
        window.on_next_frame(move |window, cx| focus.focus(window, cx));
        cx.notify();
    }

    fn dismiss_terminal_output(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.readout = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn paste_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let normalized = text.replace("\r\n", "\r").replace('\n', "\r");
            let warn = self.production
                && (normalized.chars().any(char::is_control) || commands::risky(&normalized));
            let text = if self.mode().contains(TermMode::BRACKETED_PASTE) {
                format!("\x1b[200~{}\x1b[201~", normalized.replace('\x1b', ""))
            } else {
                normalized
            };
            if warn {
                self.confirm_input(text, window, cx);
            } else {
                self.send(text, cx);
            }
        }
    }

    fn find(&mut self, query: String, cx: &mut Context<Self>) {
        self.search_task = None;
        let Some(session) = self.session.clone() else {
            return;
        };
        if query.is_empty() {
            return;
        }
        let (result, search) = async_channel::bounded(1);
        cx.background_executor()
            .spawn(async move {
                let matched = session.find_latest_until(&query, || result.is_closed());
                let _ = result.try_send(matched);
            })
            .detach();
        self.search_task = Some(cx.spawn(async move |view, cx| {
            let Ok(result) = search.recv().await else {
                return;
            };
            let _ = view.update(cx, |view, cx| {
                view.search_task = None;
                if let Some(offset) = result {
                    view.scroll(ScrollRequest::Offset(offset), cx);
                    view.status = None;
                } else {
                    view.status = Some("No match in scrollback".into());
                }
                cx.notify();
            });
        }));
    }

    fn scroll(&mut self, request: ScrollRequest, cx: &mut Context<Self>) {
        self.set_selection(None, cx);
        self.selection_anchor = None;
        self.scrollbar_visible = true;
        let hide = cx.background_executor().timer(Duration::from_millis(1000));
        self.scrollbar_timer = Some(cx.spawn(async move |view, cx| {
            hide.await;
            let _ = view.update(cx, |view, cx| {
                view.scrollbar_visible = false;
                cx.notify();
            });
        }));
        if let Some(queue) = &self.scroll_queue {
            let _ = queue.requests.try_send(request);
        }
        cx.notify();
    }
}

impl TerminalView {
    fn toggle_sftp(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ssh.is_none() {
            return;
        }
        self.sftp_visible = !self.sftp_visible;
        if self.sftp_visible
            && self.sftp.is_none()
            && let Some(connection) = self.ssh.clone()
        {
            let directory = self
                .session
                .as_ref()
                .and_then(|session| session.try_shell_directory());
            self.sftp = Some(cx.new(|cx| SftpBrowser::new(connection, directory, window, cx)));
        }
        if self.sftp_visible {
            if let Some(browser) = &self.sftp {
                browser.read(cx).filter_focus(cx).focus(window, cx);
            }
        } else {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn open_fixture_sftp(
        &mut self,
        connection: SshConnection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<SftpBrowser> {
        self.ssh = Some(connection);
        self.toggle_sftp(window, cx);
        self.sftp.clone().expect("SFTP browser")
    }

    fn scroll_to_pointer(&mut self, pointer: Point<Pixels>, cx: &mut Context<Self>) {
        let offset = {
            let frame = self.frame.borrow();
            let (Some(viewport), Some(bounds)) = (frame.viewport, frame.bounds) else {
                return;
            };
            let progress = ((pointer.y - bounds.origin.y) / bounds.size.height).clamp(0., 1.);
            ((1. - progress) * viewport.history_size as f32).round() as u32
        };
        self.scroll(ScrollRequest::Offset(offset), cx);
    }

    fn scrollbar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let view = self.frame.borrow().viewport?;
        if view.history_size == 0 {
            return None;
        }
        let thumb = (view.rows as f32 / (view.rows + view.history_size) as f32).clamp(0.045, 1.);
        let top = (1.
            - view.display_offset.min(view.history_size) as f32 / view.history_size as f32)
            * (1. - thumb);
        let color = cx.theme().muted_foreground.opacity(0.48);
        Some(
            div()
                .id("terminal-scrollbar")
                .absolute()
                .top_1()
                .bottom_1()
                .right(px(2.))
                .w(px(8.))
                .occlude()
                .opacity(if self.scrollbar_visible || self.scrollbar_dragging {
                    1.
                } else {
                    0.
                })
                .hover(|style| style.opacity(1.))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|view, event: &MouseDownEvent, _, cx| {
                        view.scrollbar_dragging = true;
                        view.scroll_to_pointer(event.position, cx);
                        cx.stop_propagation();
                    }),
                )
                .on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, _, cx| {
                    if view.scrollbar_dragging && event.pressed_button == Some(MouseButton::Left) {
                        view.scroll_to_pointer(event.position, cx);
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|view, _, _, cx| {
                        view.scrollbar_dragging = false;
                        cx.notify();
                    }),
                )
                .child(
                    canvas(
                        |_, _, _| (),
                        move |track, (), window, _| {
                            let width = px(5.);
                            let bounds = Bounds::new(
                                point(
                                    track.origin.x + track.size.width - width,
                                    track.origin.y + track.size.height * top,
                                ),
                                size(width, track.size.height * thumb),
                            );
                            window.paint_quad(fill(bounds, color).corner_radii(px(2.5)));
                        },
                    )
                    .size_full(),
                )
                .into_any_element(),
        )
    }

    pub(crate) fn close_health(&mut self, cx: &mut Context<Self>) {
        if self.health_task.take().is_some() {
            self.health = None;
            cx.notify();
        }
    }

    fn toggle_health(&mut self, cx: &mut Context<Self>) {
        if self.health_task.is_some() {
            self.close_health(cx);
            return;
        }
        let Some(ssh) = self.ssh.clone().filter(|_| !self.disconnected) else {
            return;
        };
        let executor = cx.background_executor().clone();
        self.health_task = Some(cx.spawn(async move |view, cx| {
            let mut previous = None;
            loop {
                let connection = ssh.clone();
                let result = executor
                    .spawn(async move { connection.linux_health() })
                    .await;
                let delay = if result.is_ok() {
                    Duration::from_secs(3)
                } else {
                    Duration::from_secs(10)
                };
                let health = result
                    .map(|sample| {
                        let rates = previous
                            .as_ref()
                            .map_or_else(LinuxRates::default, |last| sample.rates_since(last));
                        previous = Some(sample.clone());
                        (sample, rates)
                    })
                    .map_err(|error| SharedString::from(error.to_string()));
                if view
                    .update(cx, |view, cx| {
                        view.health = Some(health);
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
                executor.timer(delay).await;
            }
        }));
        cx.notify();
    }

    fn health_text(&self) -> String {
        let rate = |bytes: f64| {
            if bytes >= 1024. * 1024. {
                format!("{:.1} MiB/s", bytes / (1024. * 1024.))
            } else {
                format!("{:.1} KiB/s", bytes / 1024.)
            }
        };
        match &self.health {
            None => "Connecting to Linux health probe...".to_owned(),
            Some(Err(error)) => format!("{error}. Retrying in 10 seconds."),
            Some(Ok((sample, rates))) => {
                let cpu = rates.cpu_percent.map_or_else(
                    || {
                        if sample.cpu_available() {
                            "sampling"
                        } else {
                            "N/A"
                        }
                        .into()
                    },
                    |cpu| format!("{cpu:.1}%"),
                );
                let network = rates.network_bytes_per_second.map_or_else(
                    || {
                        if sample.network_available() {
                            "network sampling"
                        } else {
                            "network N/A"
                        }
                        .into()
                    },
                    |(received, sent)| {
                        format!("Download {}  Upload {}", rate(received), rate(sent))
                    },
                );
                let load = sample
                    .load_one_minute
                    .map_or_else(|| "N/A".into(), |value| format!("{value:.2}"));
                let memory = sample
                    .memory_used_percent
                    .map_or_else(|| "N/A".into(), |value| format!("{value}%"));
                let disk = sample
                    .root_disk_used_percent
                    .map_or_else(|| "N/A".into(), |value| format!("{value}%"));
                format!(
                    "CPU {cpu}   Load {load}   RAM {memory}   Root disk {disk}   {network}   Uptime {}d {}h {}m",
                    sample.uptime_seconds / 86400,
                    sample.uptime_seconds / 3600 % 24,
                    sample.uptime_seconds / 60 % 60
                )
            }
        }
    }

    fn status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let connection = match &self.profile.transport {
            Transport::Ssh(ssh) => format!("SSH â€¢ {}@{}", ssh.user, ssh.host),
            Transport::Telnet { host, port } => format!("{host}:{port}"),
            _ => self.profile.name.clone(),
        };
        let size = self
            .frame
            .borrow()
            .viewport
            .map(|view| format!("{} Ã— {}", view.columns, view.rows));
        let focus = self.focus.clone();
        div()
            .id("terminal-statusbar")
            .flex()
            .items_center()
            .gap(ui::space::XS)
            .flex_none()
            .h(ui::tokens::COMPACT_HEIGHT)
            .px(ui::space::XS)
            .border_t_1()
            .border_color(cx.theme().status_bar_border)
            .bg(cx.theme().status_bar)
            .caption_text()
            .text_color(cx.theme().muted_foreground)
            .child(crate::appearance::profile_icon(&self.profile.transport).size(px(12.)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .gap(ui::space::SM)
                    .child(
                        div()
                            .id("terminal-status-connection")
                            .min_w_0()
                            .truncate()
                            .when(self.health_task.is_some(), |label| {
                                label.max_w(relative(0.45))
                            })
                            .tooltip({
                                let connection = connection.clone();
                                move |window, cx| Tooltip::new(connection.clone()).build(window, cx)
                            })
                            .child(connection),
                    )
                    .when(self.health_task.is_some(), |left| {
                        let health = self.health_text();
                        left.child(
                            div()
                                .id("terminal-status-health")
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_color(cx.theme().foreground)
                                .tooltip({
                                    let health = health.clone();
                                    move |window, cx| Tooltip::new(health.clone()).build(window, cx)
                                })
                                .child(health),
                        )
                    }),
            )
            .when(self.sftp_visible, |bar| {
                let sync = self
                    .sftp
                    .as_ref()
                    .is_some_and(|browser| browser.read(cx).following_shell());
                bar.child(
                    div()
                        .flex_none()
                        .child(if sync { "SFTP / Follow CWD" } else { "SFTP" }),
                )
            })
            .child(
                ui::button("production-guard")
                    .ghost()
                    .xsmall()
                    .label(if self.production { "PROD" } else { "Guard" })
                    .when(self.production, |button| {
                        button.text_color(cx.theme().danger)
                    })
                    .tooltip("Toggle production warnings for this pane")
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.production = !view.production;
                        view.focus.focus(window, cx);
                        cx.notify();
                    })),
            )
            .child(
                ui::button("command-tools")
                    .ghost()
                    .xsmall()
                    .icon(Icon::default().path("icons/terminal.svg"))
                    .tooltip("Snippets and recent commands (Ctrl+Shift+Space)")
                    .accessibility_label("Command snippets")
                    .on_click(cx.listener(|view, _, window, cx| view.toggle_commands(window, cx))),
            )
            .when(self.ssh.is_some() && !self.disconnected, |bar| {
                bar.child(
                    ui::button("ssh-health")
                        .ghost()
                        .xsmall()
                        .label(if self.health_task.is_some() {
                            "Hide Health"
                        } else {
                            "Health"
                        })
                        .tooltip("Toggle live Linux host metrics")
                        .on_click(cx.listener(|view, _, _, cx| view.toggle_health(cx))),
                )
            })
            .children(size)
            .child(div().flex_none().child("UTF-8"))
            .child(
                ui::button("close-pane")
                    .ghost()
                    .xsmall()
                    .flex_none()
                    .icon(Icon::default().path("icons/close.svg"))
                    .tooltip("Close pane")
                    .accessibility_label("Close pane")
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        focus.focus(window, cx);
                        window.dispatch_action(Box::new(ClosePane), cx);
                    }),
            )
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Drop for TerminalView {
    fn drop(&mut self) {
        self.stop_remote();
    }
}

impl EventEmitter<PanelEvent> for TerminalView {}

impl BasePanel for TerminalView {
    fn panel_name(&self) -> &'static str {
        PANEL_NAME
    }

    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new(PANEL_NAME);
        state.info = PanelInfo::panel(serde_json::Value::String(self.profile.id.clone()));
        state
    }
}

impl Panel for TerminalView {
    fn title_bar(&self, _: &App) -> bool {
        false
    }

    fn inner_padding(&self, _: &App) -> bool {
        false
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.request_snapshot(cx);
        if !self.disconnected
            && self.frame.borrow().has_blinking_cursor()
            && self.focus.is_focused(window)
            && window.is_window_active()
            && !cx.reduce_motion()
        {
            if self.cursor_timer.is_none() {
                let tick = cx.background_executor().timer(CURSOR_BLINK_INTERVAL);
                self.cursor_timer = Some(cx.spawn(async move |view, cx| {
                    tick.await;
                    let _ = view.update(cx, |view, cx| {
                        view.cursor_visible = !view.cursor_visible;
                        view.cursor_timer = None;
                        cx.notify();
                    });
                }));
            }
        } else {
            self.reset_cursor_blink();
        }

        let mut terminal = div()
            .id("terminal-canvas")
            .role(Role::Terminal)
            .aria_label(format!("{} terminal", self.profile.name))
            .aria_description(
                "Press Control Shift Y to read visible output. Press F6 for workspace controls.",
            )
            .key_context("Terminal")
            .track_focus(&self.focus)
            .focus(|style| style.border_1().border_color(cx.theme().ring))
            .border_1()
            .border_color(cx.theme().background)
            .when(self.production || self.disconnected, |pane| {
                pane.border_color(cx.theme().danger)
                    .focus(|style| style.border_color(cx.theme().danger))
            })
            .size_full()
            .overflow_hidden()
            .on_key_down(cx.listener(Self::key_down))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(|view, _: &ReadTerminalOutput, window, cx| {
                view.read_terminal_output(window, cx);
            }))
            .on_action(cx.listener(|view, _: &ToggleSftp, window, cx| {
                view.toggle_sftp(window, cx);
            }))
            .on_action(|_: &IncreaseTerminalFontSize, _, cx| {
                set_font_size(TerminalTypography::current(cx).font_size + 1, cx);
            })
            .on_action(|_: &DecreaseTerminalFontSize, _, cx| {
                set_font_size(TerminalTypography::current(cx).font_size - 1, cx);
            })
            .on_action(|_: &ResetTerminalFontSize, _, cx| set_font_size(DEFAULT_FONT_SIZE, cx))
            .on_action(cx.listener(|view, _: &Find, window, cx| {
                view.search_open = true;
                cx.notify();
                let search = view.search.clone();
                window.on_next_frame(move |window, cx| search.focus_handle(cx).focus(window, cx));
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, event: &MouseDownEvent, window, cx| {
                    view.commands.inline = None;
                    view.focus.focus(window, cx);
                    view.reset_cursor_blink();
                    if event.click_count >= 2 {
                        view.selection_anchor = None;
                        view.set_selection(view.word_at(event.position), cx);
                    } else {
                        view.set_selection(None, cx);
                        view.selection_anchor = view.cell_at(event.position);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|view, _: &MouseDownEvent, window, cx| {
                    view.commands.inline = None;
                    view.focus.focus(window, cx);
                    view.reset_cursor_blink();
                    if view.selected_range().is_some() {
                        view.copy_selection(cx);
                        view.set_selection(None, cx);
                    } else {
                        view.paste_clipboard(window, cx);
                    }
                    cx.stop_propagation();
                }),
            )
            .on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button == Some(MouseButton::Left)
                    && let Some(start) = view.selection_anchor
                    && let Some(end) = view.cell_at(event.position)
                    && (start != end || view.selection.is_some())
                    && view.selection != Some((start, end))
                {
                    view.set_selection(Some((start, end)), cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, _, _, _| {
                    view.selection_anchor = None;
                    view.scrollbar_dragging = false;
                }),
            )
            .on_scroll(cx.listener(|view, event: &ScrollEvent, _, cx| {
                let delta = match event.delta {
                    ScrollDelta::Pixels(delta) => {
                        delta.y / view.frame.borrow().typography.cell.height
                    }
                    ScrollDelta::Lines(delta) => delta.y,
                };
                let total = view.scroll_remainder + delta;
                let lines = total as i32;
                view.scroll_remainder = total.fract();
                if lines != 0 {
                    view.scroll(ScrollRequest::Lines(lines), cx);
                }
            }));
        if let Some(session) = self.session.clone() {
            terminal = terminal.child(
                div()
                    .relative()
                    .size_full()
                    .child(
                        self.grid
                            .clone()
                            .cached(StyleRefinement::default().size_full()),
                    )
                    .child(div().absolute().inset_0().child(TerminalOverlay {
                        session,
                        frame: self.frame.clone(),
                        cursor_visible: self.cursor_visible,
                        suggestion: if self.focus.is_focused(window)
                            && self.selection.is_none()
                            && self.ssh_prompt.is_none()
                            && !self.disconnected
                        {
                            self.commands.suggestion()
                        } else {
                            None
                        },
                    })),
            );
        } else if matches!(self.profile.transport, Transport::Ssh(_)) {
            let initial_size = self.initial_size.clone();
            let typography = self.frame.borrow().typography;
            terminal = terminal.child(
                canvas(
                    move |bounds, _, _| {
                        if bounds.size.width > px(0.) && bounds.size.height > px(0.) {
                            let _ = initial_size.force_send(grid_size(bounds, typography));
                        }
                    },
                    |_, (), _, _| {},
                )
                .size_full(),
            );
        }
        let mut pane = div()
            .relative()
            .size_full()
            .bg(cx.theme().background)
            .child(terminal)
            .children(self.scrollbar(cx));
        if self.ssh.is_some() {
            let label = if self.sftp_visible {
                "Hide SFTP files"
            } else {
                "Show SFTP files"
            };
            let icon = if self.sftp_visible {
                "icons/folder-open.svg"
            } else {
                "icons/folder.svg"
            };
            pane = pane.child(
                div()
                    .id("floating-sftp")
                    .absolute()
                    .top(px(8.))
                    .right(px(12.))
                    .occlude()
                    .rounded(ui::tokens::CONTROL_RADIUS)
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().popover)
                    .shadow_sm()
                    .child(
                        ui::button("floating-sftp-toggle")
                            .ghost()
                            .icon(Icon::default().path(icon))
                            .tooltip_with_action(label, &ToggleSftp, Some("Terminal"))
                            .accessibility_label(label)
                            .on_click(
                                cx.listener(|view, _, window, cx| view.toggle_sftp(window, cx)),
                            ),
                    ),
            );
        }
        if let Some(readout) = &self.readout {
            pane = pane.child(
                div()
                    .id("terminal-readout")
                    .key_context("TerminalReadout")
                    .role(Role::Group)
                    .aria_label("Visible terminal output")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(cx.theme().background)
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .gap(ui::space::XS)
                    .p(ui::space::SM)
                    .on_action(cx.listener(|view, _: &DismissTerminalOutput, window, cx| {
                        view.dismiss_terminal_output(window, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child("Visible terminal output")
                            .child(
                                ui::button("close-terminal-readout")
                                    .ghost()
                                    .label("Back to terminal")
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.dismiss_terminal_output(window, cx)
                                    })),
                            ),
                    )
                    .child(
                        Textarea::new(readout)
                            .readonly(true)
                            .w_full()
                            .flex_1()
                            .min_h_0()
                            .aria_label("Visible terminal output snapshot"),
                    ),
            );
        }
        if self.search_open && self.readout.is_none() {
            pane = pane.child(
                div()
                    .id("scrollback-search")
                    .key_context("TerminalSearch")
                    .absolute()
                    .top(px(8.))
                    .left(px(8.))
                    .right(if self.ssh.is_some() { px(50.) } else { px(12.) })
                    .flex()
                    .justify_end()
                    .on_action(cx.listener(|view, _: &DismissSearch, window, cx| {
                        view.search_open = false;
                        view.search_task = None;
                        view.focus.focus(window, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(300.))
                            .max_w_full()
                            .min_w_0()
                            .occlude()
                            .rounded(ui::tokens::PANEL_RADIUS)
                            .border_1()
                            .border_color(cx.theme().sidebar_border)
                            .bg(cx.theme().sidebar)
                            .p(ui::space::XS)
                            .shadow_lg()
                            .child(ui::search(&self.search, "Find in scrollback")),
                    ),
            );
        }
        let connecting = matches!(self.profile.transport, Transport::Ssh(_))
            && self.session.is_none()
            && self.ssh_prompt.is_none()
            && !self.disconnected;
        if let Some(status) = self
            .status
            .clone()
            .or_else(|| connecting.then(|| "Connectingâ€¦".into()))
        {
            pane = pane.child(
                div()
                    .absolute()
                    .bottom(px(6.))
                    .left(px(6.))
                    .flex()
                    .items_center()
                    .gap(ui::space::XS)
                    .px(ui::space::XS)
                    .rounded(ui::tokens::CONTROL_RADIUS)
                    .bg(cx.theme().popover)
                    .text_color(cx.theme().popover_foreground)
                    .when(connecting, |status| {
                        status.child(gpui_kit::component::spinner::Spinner::new().small())
                    })
                    .child(status),
            );
        }
        if let Some(panel) = self.command_panel(cx) {
            pane = pane.child(panel);
        }
        let root = crate::workspace_smoke::track_terminal(div(), cx.entity_id(), cx);
        let mut root = root.size_full().flex().flex_col();
        if let Some(prompt) = &self.ssh_prompt {
            let mut form = div()
                .id("ssh-auth-prompt")
                .max_h(relative(1.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(ui::space::XS)
                .p(ui::density(cx).panel())
                .w_full()
                .bg(cx.theme().popover)
                .text_color(cx.theme().popover_foreground)
                .child("SSH authentication");
            if !prompt.challenge.title.is_empty() {
                form = form.child(prompt.challenge.title.clone());
            }
            if !prompt.challenge.instructions.is_empty() {
                form = form.child(prompt.challenge.instructions.clone());
            }
            for (label, field) in prompt.challenge.prompts.iter().zip(&prompt.fields) {
                form = form.child(label.prompt.clone()).child(ui::input(field));
            }
            if prompt.challenge.can_remember {
                form = form.child(
                    ui::checkbox("remember-ssh-password")
                        .label("Save in Windows Credential Manager")
                        .checked(prompt.remember)
                        .on_click(cx.listener(|view, checked, _, cx| {
                            if let Some(prompt) = &mut view.ssh_prompt {
                                prompt.remember = *checked;
                                cx.notify();
                            }
                        })),
                );
            }
            root = root.child(
                form.child(
                    div()
                        .flex()
                        .gap(ui::space::SM)
                        .child(ui::button("submit-ssh-auth").label("Continue").on_click(
                            cx.listener(|view, _, window, cx| {
                                if let Some(prompt) = view.ssh_prompt.take() {
                                    let answers = prompt
                                        .fields
                                        .iter()
                                        .map(|field| field.read(cx).value().to_string())
                                        .collect();
                                    prompt
                                        .challenge
                                        .respond_with_remember(answers, prompt.remember);
                                }
                                view.focus.focus(window, cx);
                                cx.notify();
                            }),
                        ))
                        .child(ui::button("cancel-ssh-auth").label("Cancel").on_click(
                            cx.listener(|view, _, window, cx| {
                                view.ssh_prompt = None;
                                view.focus.focus(window, cx);
                                cx.notify();
                            }),
                        )),
                ),
            );
        }
        if self.disconnected {
            root = root.child(
                div().p(ui::space::XS).child(
                    ui::button("reconnect-session")
                        .label("Reconnect")
                        .on_click(cx.listener(|view, _, window, cx| view.reconnect(window, cx))),
                ),
            );
        }
        let row = div();
        #[cfg(all(test, windows))]
        let row = crate::sftp::browser::gui_test::track_split(row, cx);
        let mut row = row
            .id("terminal-pane-body")
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(div().flex_1().min_w_0().h_full().child(pane));
        if self.sftp_visible
            && let Some(browser) = &self.sftp
        {
            let max_width = window.viewport_size().width * 0.55;
            let width = self.sftp_width.min(max_width);
            let terminal = cx.entity_id();
            row = row
                .on_drag_move(
                    cx.listener(move |view, event: &DragMoveEvent<SftpResize>, _, cx| {
                        let drag = event.drag(cx);
                        if drag.terminal == terminal {
                            view.sftp_width = (drag.width + drag.start_x.get()
                                - event.event.position.x)
                                .clamp(px(245.).min(max_width), px(640.).min(max_width));
                            cx.notify();
                        }
                    }),
                )
                .child(crate::ui::fade_in(
                    div()
                        .id("sftp-drawer")
                        .key_context("SftpDrawer")
                        .on_action(cx.listener(|view, _: &DismissSftp, window, cx| {
                            if view.sftp_visible {
                                view.toggle_sftp(window, cx);
                            }
                        }))
                        .relative()
                        .w(width)
                        .flex_none()
                        .max_w(relative(0.55))
                        .h_full()
                        .border_l_1()
                        .border_color(cx.theme().sidebar_border)
                        .bg(cx.theme().sidebar)
                        .child(browser.clone())
                        .child(
                            div()
                                .id("sftp-resize")
                                .role(Role::Splitter)
                                .aria_label("SFTP file browser width")
                                .aria_numeric_value(f64::from(f32::from(width)))
                                .tab_index(0)
                                .focus_visible(|style| style.bg(cx.theme().ring))
                                .on_key_down(cx.listener(
                                    move |view, event: &KeyDownEvent, _, cx| {
                                        let delta = match event.keystroke.key.as_str() {
                                            "left" => px(16.),
                                            "right" => -px(16.),
                                            _ => return,
                                        };
                                        view.sftp_width = (width + delta).clamp(
                                            px(245.).min(max_width),
                                            px(640.).min(max_width),
                                        );
                                        cx.stop_propagation();
                                        cx.notify();
                                    },
                                ))
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .w(px(4.))
                                .occlude()
                                .cursor_col_resize()
                                .hover(|style| style.bg(cx.theme().secondary_hover))
                                .on_drag(
                                    SftpResize {
                                        terminal,
                                        width,
                                        start_x: Cell::new(px(0.)),
                                    },
                                    |drag, _, window, cx| {
                                        drag.start_x.set(window.mouse_position().x);
                                        cx.new(|_| drag.clone())
                                    },
                                ),
                        ),
                    "sftp-drawer-enter",
                    cx,
                ));
        }
        root.child(row).child(self.status_bar(cx))
    }
}

fn terminal_key_text(key: &Keystroke, application_cursor: impl FnOnce() -> bool) -> Option<String> {
    if key.modifiers.platform || key.modifiers.alt || key.modifiers.control && key.modifiers.shift {
        return None;
    }
    if key.modifiers.control {
        let bytes = key.key.as_bytes();
        if bytes.len() == 1 && bytes[0].is_ascii_alphabetic() {
            Some(char::from(bytes[0].to_ascii_uppercase() & 0x1f).to_string())
        } else {
            None
        }
    } else {
        let cursor_mode = application_cursor();
        let special = match key.key.as_str() {
            "enter" => "\r",
            "backspace" => "\x7f",
            "tab" if key.modifiers.shift => "\x1b[Z",
            "tab" => "\t",
            "escape" => "\x1b",
            "up" if cursor_mode => "\x1bOA",
            "down" if cursor_mode => "\x1bOB",
            "right" if cursor_mode => "\x1bOC",
            "left" if cursor_mode => "\x1bOD",
            "up" => "\x1b[A",
            "down" => "\x1b[B",
            "right" => "\x1b[C",
            "left" => "\x1b[D",
            "home" => "\x1b[H",
            "end" => "\x1b[F",
            "delete" => "\x1b[3~",
            "pageup" => "\x1b[5~",
            "pagedown" => "\x1b[6~",
            _ => "",
        };
        if special.is_empty() {
            key.key_char.clone()
        } else {
            Some(special.to_owned())
        }
    }
}

fn word_range(cells: &[DisplayCell], columns: usize, index: usize) -> Option<(usize, usize)> {
    let flags = cells.get(index)?.flags;
    let index = if flags.contains(CellFlags::WIDE_CHAR_SPACER) {
        index.checked_sub(1)?
    } else if flags.contains(CellFlags::LEADING_WIDE_CHAR_SPACER) {
        index + 1
    } else {
        index
    };
    let cell = *cells.get(index)?;
    if cell.character.is_whitespace() {
        return None;
    }
    let is_word = |cell: DisplayCell| {
        cell.is_spacer()
            || (!cell.character.is_whitespace() && !"\"'()[]{}<>|;,".contains(cell.character))
    };
    if !is_word(cell) {
        return Some((index, index));
    }

    // A hard line break ends the word. A soft wrap only changes its visual row.
    let adjacent = |left: usize| {
        !(left + 1).is_multiple_of(columns) || cells[left].flags.contains(CellFlags::WRAPLINE)
    };
    let mut start = index;
    while start > 0 && adjacent(start - 1) && is_word(cells[start - 1]) {
        start -= 1;
    }
    let mut end = index;
    while end + 1 < cells.len() && adjacent(end) && is_word(cells[end + 1]) {
        end += 1;
    }
    Some((start, end))
}

#[cfg(test)]
#[path = "../../../tests/unit/terminal_view.rs"]
mod tests;
