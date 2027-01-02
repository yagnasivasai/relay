use crate::settings::tab::SshPreferences;
use crate::ui;
use crate::ui::RelayStyle as _;
#[path = "commands.rs"]
pub(crate) mod commands;
#[path = "links.rs"]
mod links;
#[path = "local_directory.rs"]
pub(crate) mod local_directory;
#[path = "pane_menu.rs"]
mod pane_menu;
use crate::appearance::{TabAnimation, TerminalTheme};
use crate::profiles::{Profile, Transport};
use crate::sftp_browser::SftpBrowser;
use crate::terminal_core::ssh::{
    AuthChallenge, HostKeyDecision, LinuxHealth, LinuxRates, SshConnection,
};
use crate::terminal_core::{
    CellFlags, DisplayCell, GridPoint, InitialScrollback, Session, TermMode,
};
use crate::terminal_core::{SearchOptions, SearchPattern};
use crate::terminal_element::{Frame, TerminalGrid, TerminalOverlay, grid_size};
use crate::terminal_font::{DEFAULT_FONT_SIZE, TerminalTypography, set_font_size};
use crate::{
    CopySelection, DecreaseTerminalFontSize, DismissSearch, DismissSftp, DismissTerminalOutput,
    Find, IncreaseTerminalFontSize, Paste, ReadTerminalOutput, ResetTerminalFontSize, ToggleSftp,
};
use gpui_kit::base::Selectable as _;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, IconName, Sizable,
    button::ButtonVariants,
    dock::{BasePanel, Panel, PanelEvent, PanelInfo, PanelState},
    input::{InputEvent, InputState, MoveDown, MoveUp, Textarea, TextareaState},
    tooltip::Tooltip,
};
use gpui_kit::prelude::*;
use gpui_kit::*;
use links::{BrowserRequest, web_link_at};
pub(crate) use pane_menu::pane_smoke;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub(crate) const PANEL_NAME: &str = "RelayTerminal";

const CURSOR_BLINK_INTERVAL: Duration = Duration::from_millis(500);

const LIBRARY_LAYOUT: &str = "command-library-layout.json";

#[derive(Clone, Copy)]
enum LibraryHandle {
    Move,
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone)]
struct LibraryDrag {
    terminal: EntityId,
    handle: LibraryHandle,
    initial: Bounds<Pixels>,
    start: Cell<Point<Pixels>>,
    pending: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl LibraryDrag {
    fn new(terminal: EntityId, handle: LibraryHandle, initial: Bounds<Pixels>) -> Self {
        Self {
            terminal,
            handle,
            initial,
            start: Cell::default(),
            pending: Rc::default(),
        }
    }

    fn begin(&self, _: Point<Pixels>, window: &mut Window, cx: &mut App) -> Entity<Self> {
        self.start.set(window.mouse_position());
        cx.new(|cx| {
            // The drag preview is released when the gesture ends. Save once per gesture.
            cx.on_release(|drag: &mut Self, _| {
                if let Some(bounds) = drag.pending.take() {
                    let layout = [
                        bounds.origin.x,
                        bounds.origin.y,
                        bounds.size.width,
                        bounds.size.height,
                    ]
                    .map(f32::from);
                    if let Err(error) = crate::preference_path(LIBRARY_LAYOUT)
                        .and_then(|path| crate::write_json(&path, &layout))
                    {
                        eprintln!("Could not save command library layout: {error}");
                    }
                }
            })
            .detach();
            self.clone()
        })
    }

    fn adjusted(&self, pointer: Point<Pixels>, available: Size<Pixels>) -> Bounds<Pixels> {
        let delta = pointer - self.start.get();
        let margin = ui::space::SM;
        let mut bounds = self.initial;
        let right = (available.width - margin).max(bounds.right());
        let bottom = (available.height - margin).max(bounds.bottom());
        let min_width = px(420.).min(bounds.size.width);
        let min_height = px(280.).min(bounds.size.height);
        match self.handle {
            LibraryHandle::Move => {
                bounds.origin.x = (bounds.origin.x + delta.x)
                    .clamp(margin, (right - bounds.size.width).max(margin));
                bounds.origin.y = (bounds.origin.y + delta.y)
                    .clamp(margin, (bottom - bounds.size.height).max(margin));
            }
            LibraryHandle::Left => {
                let fixed = bounds.right();
                bounds.origin.x =
                    (bounds.origin.x + delta.x).clamp(margin, (fixed - min_width).max(margin));
                bounds.size.width = fixed - bounds.origin.x;
            }
            LibraryHandle::Right => {
                bounds.size.width = (bounds.size.width + delta.x)
                    .clamp(min_width, (right - bounds.origin.x).max(min_width))
            }
            LibraryHandle::Top => {
                let fixed = bounds.bottom();
                bounds.origin.y =
                    (bounds.origin.y + delta.y).clamp(margin, (fixed - min_height).max(margin));
                bounds.size.height = fixed - bounds.origin.y;
            }
            LibraryHandle::Bottom => {
                bounds.size.height = (bounds.size.height + delta.y)
                    .clamp(min_height, (bottom - bounds.origin.y).max(min_height))
            }
        }
        bounds
    }
}

impl Render for LibraryDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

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

enum TerminalRequest {
    Scroll(ScrollRequest, Option<GridPoint>),
    Select(Option<(GridPoint, Option<GridPoint>)>),
    Extend(GridPoint),
    Output(
        usize,
        Option<usize>,
        bool,
        async_channel::Sender<Option<String>>,
    ),
    Copy(bool, async_channel::Sender<Option<String>>),
}

struct SelectionDrag {
    anchor: GridPoint,
    pointer: Point<Pixels>,
    extended: bool,
}

fn retryable_ssh_error(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause.downcast_ref::<std::io::Error>().is_some_and(|io| {
            matches!(
                io.kind(),
                std::io::ErrorKind::ConnectionRefused
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::NetworkUnreachable
                    | std::io::ErrorKind::HostUnreachable
                    | std::io::ErrorKind::TimedOut
                    | std::io::ErrorKind::NotConnected
                    | std::io::ErrorKind::BrokenPipe
            )
        }) || cause.is::<tokio::time::error::Elapsed>()
    })
}

// Only merge adjacent operations that have no intervening observable result.
// Copy, selection initialization, output reads and drag-scrolling are ordering barriers.
fn enqueue_request(pending: &mut VecDeque<TerminalRequest>, request: TerminalRequest) {
    match (pending.back_mut(), &request) {
        (Some(TerminalRequest::Extend(previous)), TerminalRequest::Extend(next)) => {
            *previous = *next;
        }
        (
            Some(TerminalRequest::Scroll(ScrollRequest::Offset(previous), None)),
            TerminalRequest::Scroll(ScrollRequest::Offset(next), None),
        ) => {
            *previous = *next;
        }
        (
            Some(TerminalRequest::Scroll(ScrollRequest::Lines(previous), None)),
            TerminalRequest::Scroll(ScrollRequest::Lines(next), None),
        ) if previous.signum() == next.signum() => {
            // Scrollback is capped at 25,000 rows; more cannot move further.
            *previous = previous.saturating_add(*next).clamp(-25_000, 25_000);
        }
        _ => pending.push_back(request),
    }
}

struct TerminalQueue {
    requests: Arc<Mutex<VecDeque<TerminalRequest>>>,
    wake: async_channel::Sender<()>,
    _task: Task<()>,
}

impl TerminalQueue {
    fn submit(&self, request: TerminalRequest) {
        enqueue_request(&mut self.requests.lock().unwrap(), request);
        let _ = self.wake.try_send(());
    }

    fn new(session: &Arc<Session>, cx: &App) -> (Self, async_channel::Receiver<()>) {
        let requests = Arc::new(Mutex::new(VecDeque::new()));
        let pending = requests.clone();
        let (wake, ready) = async_channel::bounded(1);
        let (completed, scrolled) = async_channel::bounded(1);
        let output = session.notifications();
        let session = Arc::downgrade(session);
        let task = cx.background_executor().spawn(async move {
            while ready.recv().await.is_ok() {
                loop {
                    let request = pending.lock().unwrap().pop_front();
                    let Some(request) = request else { break };
                    let Some(session) = session.upgrade() else {
                        return;
                    };
                    match request {
                        TerminalRequest::Scroll(request, end) => {
                            match request {
                                ScrollRequest::Lines(lines) => session.scroll(lines),
                                ScrollRequest::Offset(offset) => session.scroll_to(offset),
                            }
                            if let Some(end) = end {
                                session.extend_selection(end, true);
                            }
                        }
                        TerminalRequest::Select(range) => session.select(range),
                        TerminalRequest::Extend(end) => session.extend_selection(end, false),
                        TerminalRequest::Output(line, next, continuation, copied) => {
                            let _ =
                                copied.try_send(session.command_result(line, next, continuation));
                        }
                        TerminalRequest::Copy(clear, copied) => {
                            let _ = copied.try_send(session.copy_selection(clear));
                        }
                    }
                    if output.is_closed() {
                        let _ = completed.try_send(());
                    }
                }
            }
        });
        (
            Self {
                requests,
                wake,
                _task: task,
            },
            scrolled,
        )
    }
}

pub struct TerminalView {
    library_bounds: Option<Bounds<Pixels>>,
    library_pane_size: Option<Size<Pixels>>,
    library: Option<Entity<crate::settings::command_library::CommandLibrary>>,
    commands: commands::Commands,
    production: bool,
    profile: Profile,
    restored_remote_directory: Option<String>,
    pending_scrollback: Option<Arc<str>>,
    focus: FocusHandle,
    pane_focus: FocusHandle,
    pane_menu_open: bool,
    _pane_focus_subscriptions: [Subscription; 2],
    frame: Rc<RefCell<Frame>>,
    grid: Entity<TerminalGrid>,
    snapshot_dirty: bool,
    snapshot_task: Option<Task<()>>,
    spare_cells: Vec<DisplayCell>,
    spare_revision: Option<u64>,
    spare_rows: Vec<usize>,
    initial_size: async_channel::Sender<crate::terminal_core::Size>,
    session: Option<Arc<Session>>,
    ssh: Option<SshConnection>,
    ssh_reconnecting: bool,
    ssh_reconnected_at: Option<Instant>,
    health_task: Option<Task<()>>,
    health: Option<Result<(LinuxHealth, LinuxRates), SharedString>>,
    sftp: Option<Entity<SftpBrowser>>,
    sftp_visible: bool,
    sftp_width: Pixels,
    selection_drag: Option<SelectionDrag>,
    selection_scroll: Option<Task<()>>,
    cursor_visible: bool,
    cursor_timer: Option<Task<()>>,
    search: Entity<InputState>,
    search_open: bool,
    readout: Option<Entity<TextareaState>>,
    status: Option<SharedString>,
    disconnected: bool,
    ssh_prompt: Option<SshPrompt>,
    ssh_retry: Option<Task<()>>,
    _session_task: Task<()>,
    _prompt_task: Task<()>,
    _search_subscription: Subscription,
    _theme_subscription: Subscription,
    _font_subscription: Subscription,
    applied_theme: TerminalTheme,
    search_task: Option<Task<()>>,
    search_results: crate::terminal_core::SearchResults,
    search_query: String,
    search_options: SearchOptions,
    search_pattern: Option<SearchPattern>,
    search_steps: i64,
    terminal_queue: Option<TerminalQueue>,
    browser_request: Option<BrowserRequest>,
    scroll_remainder: f32,
    scrollbar_visible: bool,
    scrollbar_dragging: bool,
    scrollbar_timer: Option<Task<()>>,
}

const CONNECTING_LABEL: &str = "Connecting…";

// For a split tab, the highest state is the one shown in the tab strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SshTabState {
    Connected,
    Connecting,
    Reconnecting,
    Disconnected,
    AwaitingAction,
}

impl SshTabState {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Connected => "SSH connected",
            Self::Connecting => "SSH connecting",
            Self::Reconnecting => "SSH reconnecting",
            Self::Disconnected => "SSH disconnected",
            Self::AwaitingAction => "SSH needs your input",
        }
    }
}

fn ssh_status(user: &str, host: &str) -> String {
    format!("SSH • {user}@{host}")
}

fn grid_dimensions(columns: usize, rows: usize) -> String {
    format!("{columns} × {rows}")
}

fn terminal_canvas(production: bool, disconnected: bool, danger: Hsla) -> Div {
    div().when(production || disconnected, |pane| {
        pane.border_1().border_color(danger)
    })
}

#[derive(Clone, Default)]
pub(crate) struct RestoredPane {
    pub(crate) remote_directory: Option<String>,
    pub(crate) scrollback: Option<Arc<str>>,
}

/// Present only while saving the automatic workspace. Exported layouts omit terminal output.
pub(crate) struct ScrollbackCapture(pub(crate) Cell<usize>);
impl Global for ScrollbackCapture {}

enum SessionStart {
    Open { smoke: bool, restored: RestoredPane },
    Reconnect { attempt: Option<usize> },
}

impl TerminalView {
    pub fn new(profile: Profile, smoke: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new_with_state(profile, smoke, RestoredPane::default(), window, cx)
    }

    pub(crate) fn new_with_state(
        profile: Profile,
        smoke: bool,
        restored: RestoredPane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let pane_focus = cx.focus_handle();
        let pane_focus_subscriptions = [
            cx.on_focus_in(&pane_focus, window, |_, _, cx| cx.notify()),
            cx.on_focus_out(&pane_focus, window, |_, _, _, cx| cx.notify()),
        ];
        let search = cx.new(|cx| InputState::new(window, cx));
        let subscription = cx.subscribe(&search, |view, input, event, cx| match event {
            InputEvent::Change if view.search_open => {
                view.start_search(input.read(cx).value().to_string(), true, cx);
            }
            InputEvent::PressEnter { shift, .. } if view.search_open => {
                view.move_match(!shift, cx);
            }
            _ => {}
        });
        cx.observe_global::<SshPreferences>(|view, cx| {
            if !cx.global::<SshPreferences>().auto_reconnect && view.ssh_retry.take().is_some() {
                view.status = Some("SSH auto-reconnect disabled".into());
                cx.refresh_windows();
                cx.notify();
            }
        })
        .detach();
        let (initial_size, geometry) = async_channel::bounded(1);
        let theme_subscription = cx.observe_global::<TerminalTheme>(|view, cx| {
            if view.profile.color_scheme.is_none() {
                view.snapshot_dirty = true;
                cx.notify();
            }
        });
        let font_subscription = cx.observe_global::<TerminalTypography>(|view, cx| {
            view.frame.borrow_mut().typography = TerminalTypography::current(cx);
            view.stop_selection_drag();
            view.scroll_remainder = 0.;
            view.terminal_request(TerminalRequest::Select(None));
            App::notify(cx, view.grid.entity_id());
            cx.notify();
        });
        let (session_task, prompt_task) = Self::start_session(
            profile.clone(),
            SessionStart::Open {
                smoke,
                restored: restored.clone(),
            },
            geometry,
            window,
            cx,
        );
        let frame = Rc::new(RefCell::new(Frame::new(TerminalTypography::current(cx))));
        let grid = cx.new(|_| TerminalGrid {
            frame: frame.clone(),
            smoke,
        });
        let production = commands::production(&profile.name)
            || match &profile.transport {
                Transport::Ssh(ssh) => commands::production(&ssh.host),
                Transport::Telnet { host, .. } => commands::production(host),
                _ => false,
            };
        Self {
            library_bounds: None,
            library_pane_size: None,
            library: None,
            commands: commands::Commands::new(&profile, cx),
            production,
            profile,
            restored_remote_directory: restored.remote_directory,
            pending_scrollback: restored.scrollback,
            focus: cx.focus_handle(),
            pane_focus,
            pane_menu_open: false,
            _pane_focus_subscriptions: pane_focus_subscriptions,
            frame,
            grid,
            snapshot_dirty: false,
            snapshot_task: None,
            spare_cells: Vec::new(),
            spare_revision: None,
            spare_rows: Vec::new(),
            initial_size,
            session: None,
            ssh: None,
            ssh_reconnecting: false,
            ssh_reconnected_at: None,
            health_task: None,
            health: None,
            sftp: None,
            sftp_visible: false,
            sftp_width: px(350.),
            selection_drag: None,
            selection_scroll: None,
            cursor_visible: true,
            cursor_timer: None,
            search,
            search_open: false,
            readout: None,
            status: None,
            disconnected: false,
            ssh_retry: None,
            _session_task: session_task,
            _prompt_task: prompt_task,
            ssh_prompt: None,
            _search_subscription: subscription,
            _theme_subscription: theme_subscription,
            _font_subscription: font_subscription,
            applied_theme: TerminalTheme::default(),
            search_task: None,
            search_results: Default::default(),
            search_query: String::new(),
            search_options: Default::default(),
            search_pattern: None,
            search_steps: 0,
            terminal_queue: None,
            browser_request: None,
            scroll_remainder: 0.,
            scrollbar_visible: false,
            scrollbar_dragging: false,
            scrollbar_timer: None,
        }
    }

    fn start_session(
        profile: Profile,
        start: SessionStart,
        geometry: async_channel::Receiver<crate::terminal_core::Size>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (Task<()>, Task<()>) {
        let (smoke, reconnecting, attempt, restored) = match start {
            SessionStart::Open { smoke, restored } => (smoke, false, None, restored),
            SessionStart::Reconnect { attempt } => (false, true, attempt, RestoredPane::default()),
        };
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
                            window.refresh();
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
        let keepalive = SshPreferences::current(cx).keepalive;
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
            let scrollback = InitialScrollback {
                limit: profile.scrollback,
                text: restored.scrollback.as_deref(),
            };
            if let Transport::Ssh(ssh) = &profile.transport {
                let connection = SshConnection::connect_with_keepalive(
                    ssh.connection_options(&profile.id)?,
                    Some(send_prompt),
                    keepalive,
                )
                .await?;
                let size = if let Ok(size) = geometry.try_recv() {
                    size
                } else {
                    sizing.timer(Duration::from_millis(150)).await;
                    geometry.try_recv().unwrap_or(initial_fallback)
                };
                let (session, shell_ended) = connection.open_shell_at(
                    size,
                    scrollback,
                    transcript,
                    attempt.is_some(),
                    restored.remote_directory.as_deref(),
                )?;
                session.set_palette(palette);
                return gpui_kit::Result::<_>::Ok((
                    Arc::new(session),
                    Some(connection),
                    Some(shell_ended),
                    log_notice,
                ));
            }
            let (session, emit_smoke_marker) = match &profile.transport {
                Transport::Serial { port, baud_rate } => (
                    Session::open_serial_with_transcript(
                        port,
                        *baud_rate,
                        size,
                        profile.scrollback,
                        transcript,
                    )?,
                    false,
                ),
                Transport::Telnet { host, port } => (
                    Session::open_telnet_with_transcript(
                        host,
                        *port,
                        size,
                        profile.scrollback,
                        transcript,
                    )?,
                    false,
                ),
                _ => {
                    let (shell, mut args) = profile.command()?;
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
                    local_directory::configure_shell(&shell, &mut args, &mut env);
                    let session = Session::open_with_scrollback(
                        shell,
                        args,
                        cwd.to_string_lossy().into_owned(),
                        size,
                        scrollback,
                        Some(env),
                        transcript,
                    )?;
                    (session, smoke)
                }
            };
            session.set_palette(palette);
            if emit_smoke_marker {
                session.input(format!("echo {}\r", crate::terminal_element::SMOKE_MARKER))?;
            }
            gpui_kit::Result::<_>::Ok((Arc::new(session), None, None, log_notice))
        });
        let window_handle = window.window_handle();
        let session_task = cx.spawn(async move |view, cx| {
            match launch.await {
                Ok((session, ssh, shell_ended, log_notice)) => {
                    let connected_at = Instant::now();
                    let ssh_connected = ssh.is_some();
                    let reconnected = reconnecting && ssh_connected;
                    let updates = session.notifications();
                    let Ok(scrolled) = view.update(cx, |view, cx| {
                        view.ssh_prompt = None;
                        let (terminal_queue, scrolled) = TerminalQueue::new(&session, cx);
                        view.terminal_queue = Some(terminal_queue);
                        view.pending_scrollback = None;
                        view.session = Some(session);
                        view.snapshot_dirty = true;
                        view.status = ssh
                            .as_ref()
                            .and_then(SshConnection::authentication_notice)
                            .map(str::to_owned)
                            .or(log_notice)
                            .map(Into::into);
                        view.ssh = ssh;
                        view.ssh_reconnecting = false;
                        if reconnected && TabAnimation::motion_allowed(cx) {
                            view.ssh_reconnected_at = Some(Instant::now());
                        }
                        cx.notify();
                        scrolled
                    }) else {
                        return;
                    };
                    if ssh_connected {
                        let _ = window_handle.update(cx, |_, window, _| window.refresh());
                    }
                    while updates.recv().await.is_ok() {
                        if view
                            .update(cx, |view, cx| {
                                if let Some(browser) = &view.sftp
                                    && let Some(path) = view.session.as_ref().and_then(|session| {
                                        session
                                            .try_shell_directory(browser.read(cx).shell_directory())
                                    })
                                {
                                    browser.update(cx, |browser, cx| {
                                        browser.shell_directory_changed(path, cx)
                                    });
                                }
                                view.mark_snapshot_dirty(cx);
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
                        if shell_ended
                            .is_some_and(|ended| !ended.load(std::sync::atomic::Ordering::Acquire))
                            && view.ssh.as_ref().is_some_and(SshConnection::transport_lost)
                        {
                            // Bound rapid connect/drop cycles as well as failed dials.
                            let next = if connected_at.elapsed() >= Duration::from_secs(60) {
                                0
                            } else {
                                attempt.map_or(0, |index| index + 1)
                            };
                            view.schedule_ssh_retry(next, window_handle, cx);
                        }
                        view.snapshot_dirty = true;
                        cx.notify();
                    });
                    let _ = window_handle.update(cx, |_, window, _| window.refresh());
                    while scrolled.recv().await.is_ok() {
                        if view
                            .update(cx, |view, cx| {
                                view.mark_snapshot_dirty(cx);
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
                        if let Some(index) = attempt
                            && retryable_ssh_error(&error)
                        {
                            view.schedule_ssh_retry(index + 1, window_handle, cx);
                        }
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

    pub(crate) fn ssh_tab_state(&self) -> Option<SshTabState> {
        if !matches!(self.profile.transport, Transport::Ssh(_)) {
            return None;
        }
        Some(if self.ssh_prompt.is_some() {
            SshTabState::AwaitingAction
        } else if self.ssh_retry.is_some() {
            SshTabState::Reconnecting
        } else if self.disconnected {
            SshTabState::Disconnected
        } else if self.ssh.is_some() {
            SshTabState::Connected
        } else if self.ssh_reconnecting {
            SshTabState::Reconnecting
        } else {
            SshTabState::Connecting
        })
    }

    pub(crate) fn ssh_reconnected_at(&self) -> Option<Instant> {
        self.ssh_reconnected_at
    }

    fn schedule_ssh_retry(
        &mut self,
        index: usize,
        window_handle: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        let prefs = SshPreferences::current(cx);
        if !prefs.auto_reconnect {
            self.status = Some("SSH connection lost. Auto-reconnect is off.".into());
            return;
        }
        let Some(seconds) = prefs.retry_seconds(index) else {
            self.status = Some("SSH reconnect attempts exhausted. Reconnect manually.".into());
            return;
        };
        self.status = Some(
            format!(
                "SSH connection lost. Reconnecting in {seconds}s (attempt {}/{})",
                index + 1,
                prefs.attempts
            )
            .into(),
        );
        let delay = cx.background_executor().timer(Duration::from_secs(seconds));
        self.ssh_retry = Some(cx.spawn(async move |view, cx| {
            delay.await;
            let _ = window_handle.update(cx, |_, window, cx| {
                let _ = view.update(cx, |view, cx| {
                    if SshPreferences::current(cx).retry_seconds(index).is_none() {
                        view.ssh_retry = None;
                        view.status = Some("SSH automatic retry stopped by settings".into());
                        window.refresh();
                        cx.notify();
                        return;
                    }
                    if view.disconnected
                        && view.ssh_retry.is_some()
                        && view.ssh.as_ref().is_none_or(SshConnection::transport_lost)
                    {
                        view.reopen_session(Some(index), window, cx);
                    }
                });
            });
        }));
    }

    fn reconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reopen_session(None, window, cx);
    }

    fn reopen_session(
        &mut self,
        attempt: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ssh_retry = None;
        self.stop_remote();
        self.health_task = None;
        self.health = None;
        self.library = None;
        self.commands = commands::Commands::new(&self.profile, cx);
        self.sftp = None;
        self.sftp_visible = false;
        self.terminal_queue = None;
        self.scroll_remainder = 0.;
        self.session = None;
        self.frame = Rc::new(RefCell::new(Frame::new(TerminalTypography::current(cx))));
        self.snapshot_dirty = false;
        self.snapshot_task = None;
        self.applied_theme = TerminalTheme::default();
        self.spare_cells = Vec::new();
        self.spare_revision = None;
        self.spare_rows.clear();
        self.grid.update(cx, |grid, cx| {
            grid.frame = self.frame.clone();
            cx.notify();
        });
        self.stop_selection_drag();
        self.reset_cursor_blink();
        self.search_task = None;
        self.search_results = Default::default();
        self.search_query.clear();
        self.search_pattern = None;
        self.search_open = false;
        self.readout = None;
        self.disconnected = false;
        self.ssh_reconnecting = true;
        self.ssh_reconnected_at = None;
        self.status = Some(CONNECTING_LABEL.into());
        self.ssh_prompt = None;
        let (initial_size, geometry) = async_channel::bounded(1);
        self.initial_size = initial_size;
        (self._session_task, self._prompt_task) = Self::start_session(
            self.profile.clone(),
            SessionStart::Reconnect { attempt },
            geometry,
            window,
            cx,
        );
        if attempt.is_none() {
            self.focus.focus(window, cx);
        }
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
            let submitted = text.ends_with('\r');
            let follow_input = submitted || text.chars().next().is_some_and(|ch| !ch.is_control());
            self.status = match session.input(text.clone()) {
                Ok(true) => None,
                Ok(false) => Some("Terminal input queue is full".into()),
                Err(error) => Some(error.to_string().into()),
            };
            if self.ssh_prompt.is_none() && self.status.is_none() {
                if follow_input {
                    // Keep the return to the live prompt ordered with any pending scrolls.
                    self.terminal_request(TerminalRequest::Scroll(ScrollRequest::Offset(0), None));
                }
                let mut frame = self.frame.borrow_mut();
                frame.track_input(&text);
                if submitted {
                    self.browser_request = frame.viewport.and_then(BrowserRequest::after_enter);
                }
            }
            self.reset_cursor_blink();
            cx.notify();
        }
    }

    pub(crate) fn show_command_library(
        &mut self,
        workspace: WeakEntity<crate::Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = cx.entity().downgrade();
        self.library_bounds = crate::preference_path(LIBRARY_LAYOUT)
            .ok()
            .and_then(|path| crate::read_json::<Option<[f32; 4]>>(&path).ok().flatten())
            .map(|[x, y, w, h]| Bounds::new(point(px(x), px(y)), size(px(w), px(h))));
        self.library = Some(cx.new(|cx| {
            crate::settings::command_library::CommandLibrary::floating(workspace, pane, window, cx)
        }));
        cx.notify();
    }

    pub(crate) fn dismiss_command_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.library = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn apply_library_command(
        &mut self,
        command: &str,
        run: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if run {
            self.run_saved_command(command, window, cx);
        } else {
            self.insert_library_command(command, window, cx);
        }
    }

    fn run_saved_command(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.accepts_library_command() || !commands::valid_snippet(command) {
            return;
        }
        let text = format!("{command}\r");
        if self.production && commands::risky(command) {
            self.confirm_input(text, window, cx);
        } else {
            self.send(text, cx);
            if self.status.is_none() {
                self.commands.history.remember(command.to_owned(), false);
            }
        }
    }

    pub(crate) fn recent_timestamp(&self, command: &str) -> Option<String> {
        self.commands.history.read().timestamp(command).cloned()
    }

    pub(crate) fn recent_commands(&self) -> Vec<String> {
        self.commands.history.read().entries.clone()
    }

    pub(crate) fn clear_recent_commands(&self) {
        self.commands.history.clear();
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

    pub(super) fn finish_resize(
        &mut self,
        frame: &Rc<RefCell<Frame>>,
        resized: bool,
        cx: &mut Context<Self>,
    ) {
        // A reconnect can replace the frame while the old PTY is resizing.
        if !Rc::ptr_eq(&self.frame, frame) {
            return;
        }
        if resized {
            // Start projecting the resized grid before the next render.
            self.snapshot_dirty = true;
            self.request_snapshot(cx);
        }
        cx.notify();
    }

    fn mark_snapshot_dirty(&mut self, cx: &mut Context<Self>) {
        // Hidden panes stay dirty until rendered. An in-flight snapshot already schedules a redraw.
        if !self.snapshot_dirty {
            self.snapshot_dirty = true;
            if self.snapshot_task.is_none() {
                cx.notify();
            }
        }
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
        let buffer_revision = self.spare_revision.take();
        let mut rows = std::mem::take(&mut self.spare_rows);
        let highlight = self.profile.color_scheme.is_none();
        #[cfg(all(test, windows))]
        let timing = crate::mixed_workload::trace_snapshot(self.grid.entity_id(), cx);
        let snapshot = cx.background_executor().spawn(async move {
            let session = session.upgrade()?;
            if let Some(palette) = palette {
                session.set_palette(palette);
            }
            let result = session.snapshot_cached(revision, buffer_revision, &mut cells, &mut rows);
            if highlight
                && let Ok(view) = &result
                && Some(view.revision) != revision
                && !view.mode.contains(TermMode::ALT_SCREEN)
            {
                let colors = theme.palette();
                for &index in &rows {
                    if view.cursor.is_none_or(|cursor| cursor.0 != index) {
                        let start = index * view.columns;
                        commands::highlight(&mut cells[start..start + view.columns], &colors);
                    }
                }
            }
            #[cfg(all(test, windows))]
            if let (Some((timing, queued)), Ok(view)) = (timing, &result)
                && Some(view.revision) != revision
            {
                timing.snapshot_finished(queued, view);
            }
            Some((result, cells, rows))
        });
        self.snapshot_task = Some(cx.spawn(async move |view, cx| {
            let Some((result, mut cells, rows)) = snapshot.await else {
                return;
            };
            let _ = view.update(cx, |view, cx| {
                view.snapshot_task = None;
                let mut changed = false;
                let mut spare_revision = buffer_revision;
                match result {
                    Ok(viewport) if Some(viewport.revision) != revision => {
                        let mut frame = view.frame.borrow_mut();
                        view.commands
                            .reanchor_inline_on_resize(&frame, viewport, &cells);
                        frame.viewport = Some(viewport);
                        std::mem::swap(&mut frame.cells, &mut cells);
                        spare_revision = revision;
                        view.commands.refresh_inline(&mut frame, cx);
                        if view.search_open {
                            frame.highlight_search(
                                view.search_pattern.as_ref(),
                                view.search_results.visible_match(viewport),
                            );
                        }
                        frame.resolve_command_time();
                        if let Some(url) =
                            BrowserRequest::poll(&mut view.browser_request, &frame.cells, viewport)
                        {
                            open_terminal_url(url, cx);
                        }
                        changed = true;
                        App::notify(cx, view.grid.entity_id());
                    }
                    Ok(_) => {}
                    Err(error) => eprintln!("Terminal snapshot: {error}"),
                }
                let visible_cells = view.frame.borrow().cells.len();
                if cells.capacity() <= visible_cells.saturating_mul(4) {
                    view.spare_cells = cells;
                    view.spare_revision = spare_revision;
                }
                view.spare_rows = rows;
                if changed || view.snapshot_dirty {
                    if view.search_open
                        && view.search_pattern.is_some()
                        && view.search_task.is_none()
                        && view
                            .frame
                            .borrow()
                            .viewport
                            .is_some_and(|vp| vp.content_revision != view.search_results.revision)
                    {
                        view.scan_matches(false, cx);
                    }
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
            && !self.has_selection()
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
            if copy_key && self.has_selection() {
                self.copy_selection(true, cx);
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
                        self.commands
                            .submitted(&mut self.frame.borrow_mut(), inline);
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

    fn has_selection(&self) -> bool {
        self.selection_drag
            .as_ref()
            .is_some_and(|drag| drag.extended)
            || self
                .frame
                .borrow()
                .viewport
                .is_some_and(|view| view.selection.is_some())
    }

    fn terminal_request(&self, request: TerminalRequest) {
        if let Some(queue) = &self.terminal_queue {
            queue.submit(request);
        }
    }

    fn move_selection(&mut self, pointer: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(index) = self.cell_at(pointer) else {
            return;
        };
        let Some(view) = self.frame.borrow().viewport else {
            return;
        };
        let point = view.point_at(index);
        let Some(drag) = self.selection_drag.as_mut() else {
            return;
        };
        drag.pointer = pointer;
        if drag.extended || drag.anchor != point {
            drag.extended = true;
            self.terminal_request(TerminalRequest::Extend(point));
        }
        if self.selection_scroll.is_some() || self.selection_scroll_step() == 0 {
            return;
        }
        let executor = cx.background_executor().clone();
        self.selection_scroll = Some(cx.spawn(async move |view, cx| {
            loop {
                executor.timer(Duration::from_millis(45)).await;
                let Ok(keep_scrolling) = view.update(cx, |view, _| {
                    let lines = view.selection_scroll_step();
                    if lines == 0 {
                        view.selection_scroll = None;
                        return false;
                    }
                    view.queue_scroll(ScrollRequest::Lines(lines));
                    true
                }) else {
                    break;
                };
                if !keep_scrolling {
                    break;
                }
            }
        }));
    }

    fn selection_scroll_step(&self) -> i32 {
        let frame = self.frame.borrow();
        let (Some(drag), Some(view), Some(bounds)) =
            (&self.selection_drag, frame.viewport, frame.bounds)
        else {
            return 0;
        };
        let row_height = frame.typography.cell.height;
        let last_row_top = bounds.top() + row_height * view.rows.saturating_sub(1) as f32;
        if drag.pointer.y < bounds.top() + row_height && view.display_offset < view.history_size {
            2
        } else if drag.pointer.y >= last_row_top && view.display_offset > 0 {
            -2
        } else {
            0
        }
    }

    fn stop_selection_drag(&mut self) -> Option<SelectionDrag> {
        self.selection_scroll = None;
        self.selection_drag.take()
    }

    fn copy(&mut self, _: &CopySelection, _: &mut Window, cx: &mut Context<Self>) {
        self.copy_selection(false, cx);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        self.paste_clipboard(window, cx);
    }

    fn copy_selection(&mut self, clear: bool, cx: &mut Context<Self>) {
        if self.terminal_queue.is_none() {
            return;
        }
        self.stop_selection_drag();
        let (reply, copied) = async_channel::bounded(1);
        self.terminal_request(TerminalRequest::Copy(clear, reply));
        self.receive_copy(copied, None, cx);
    }

    fn receive_copy(
        &self,
        copied: async_channel::Receiver<Option<String>>,
        command_line: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |view, cx| {
            if let Ok(Some(text)) = copied.recv().await
                && !text.is_empty()
            {
                let feedback = command_line.map(|line| (line, std::time::Instant::now()));
                let _ = view.update(cx, |view, cx| {
                    commands::smoke::write_selection_to_clipboard(text, cx);
                    if feedback.is_some() {
                        view.frame.borrow_mut().copied_command = feedback;
                        cx.notify();
                    }
                });
                if feedback.is_some() {
                    cx.background_executor()
                        .timer(Duration::from_millis(1600))
                        .await;
                    let _ = view.update(cx, |view, cx| {
                        let mut frame = view.frame.borrow_mut();
                        if frame.copied_command == feedback {
                            frame.copied_command = None;
                            cx.notify();
                        }
                    });
                }
            }
        })
        .detach();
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
        ui::focus_next_frame(window, focus);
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

    fn update_search_highlight(&self, cx: &mut Context<Self>) {
        let mut frame = self.frame.borrow_mut();
        let current = frame
            .viewport
            .and_then(|vp| self.search_results.visible_match(vp));
        frame.highlight_search(self.search_pattern.as_ref(), current);
        App::notify(cx, self.grid.entity_id());
    }

    fn start_search(&mut self, query: String, jump: bool, cx: &mut Context<Self>) {
        self.search_task = None;
        self.search_pattern = if query.is_empty() {
            None
        } else {
            SearchPattern::new(&query, self.search_options).ok()
        };
        self.search_query = query;
        self.search_steps = 0;
        self.search_results = Default::default();
        self.update_search_highlight(cx);
        if self.search_pattern.is_some() {
            self.scan_matches(jump, cx);
        }
        cx.notify();
    }

    fn scan_matches(&mut self, jump: bool, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else {
            return;
        };
        let Some(pattern) = self.search_pattern.clone() else {
            return;
        };
        let (result, search) = async_channel::bounded(1);
        self.search_task = Some(cx.spawn(async move |view, cx| {
            // Coalesce edits before scanning a large scrollback buffer.
            cx.background_executor()
                .timer(Duration::from_millis(80))
                .await;
            cx.background_executor()
                .spawn(async move {
                    let matches = session.search_scrollback(&pattern, || result.is_closed(), false);
                    let _ = result.try_send(matches);
                })
                .detach();
            let Ok(Some(mut matches)) = search.recv().await else {
                return;
            };
            let _ = view.update(cx, |view, cx| {
                view.search_task = None;
                if matches.total > 0 {
                    let base = view.search_results.index.min(matches.total - 1);
                    matches.index =
                        (base as i64 + view.search_steps).rem_euclid(matches.total as i64) as usize;
                }
                view.search_results = matches;
                let navigate = jump || view.search_steps != 0;
                view.search_steps = 0;
                if navigate {
                    view.reveal_match(cx);
                } else {
                    view.update_search_highlight(cx);
                }
                if view
                    .frame
                    .borrow()
                    .viewport
                    .is_some_and(|vp| vp.content_revision > view.search_results.revision)
                {
                    view.scan_matches(false, cx);
                }
                cx.notify();
            });
        }));
    }

    fn move_match(&mut self, older: bool, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().to_string();
        if self.search_query != query {
            self.start_search(query, true, cx);
        } else if self.search_task.is_some() && self.search_results.total == 0 {
            self.search_steps += if older { 1 } else { -1 };
        } else {
            self.search_results.step(older);
            self.reveal_match(cx);
        }
    }

    fn reveal_match(&mut self, cx: &mut Context<Self>) {
        let Some((line, _)) = self.search_results.current() else {
            return;
        };
        // Leave room above the result for the floating search bar.
        let offset = (3 - line).max(0) as u32;
        self.scroll(ScrollRequest::Offset(offset), cx);
        self.update_search_highlight(cx);
        cx.notify();
    }

    fn queue_scroll(&mut self, request: ScrollRequest) {
        let end = self.selection_drag.as_ref().and_then(|drag| {
            let index = self.cell_at(drag.pointer)?;
            let view = self.frame.borrow().viewport?;
            Some(view.viewport_point(index))
        });
        if end.is_some()
            && let Some(drag) = &mut self.selection_drag
        {
            drag.extended = true;
        }
        self.terminal_request(TerminalRequest::Scroll(request, end));
    }

    fn scroll(&mut self, request: ScrollRequest, cx: &mut Context<Self>) {
        self.scrollbar_visible = true;
        let hide = cx.background_executor().timer(Duration::from_millis(1000));
        self.scrollbar_timer = Some(cx.spawn(async move |view, cx| {
            hide.await;
            let _ = view.update(cx, |view, cx| {
                view.scrollbar_visible = false;
                cx.notify();
            });
        }));
        self.queue_scroll(request);
        cx.notify();
    }
}

impl TerminalView {
    #[cfg(all(test, windows))]
    pub(crate) fn benchmark_grid(&self) -> EntityId {
        self.grid.entity_id()
    }

    #[cfg(all(test, windows))]
    pub(crate) fn benchmark_sftp(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<SftpBrowser>> {
        if self.sftp.is_none() {
            self.toggle_sftp(window, cx);
        }
        self.sftp.clone()
    }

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
                .and_then(|session| session.try_shell_directory(None));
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

    pub(crate) fn contains_pane_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx) || self.pane_focus.contains_focused(window, cx)
    }

    fn status_bar(&self, focused: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let connection = match &self.profile.transport {
            Transport::Ssh(ssh) => ssh_status(&ssh.user, &ssh.host),
            Transport::Telnet { host, port } => format!("{host}:{port}"),
            _ => self.profile.name.clone(),
        };
        let size = self
            .frame
            .borrow()
            .viewport
            .map(|view| grid_dimensions(view.columns, view.rows));
        #[cfg(windows)]
        let (connection, size) = match cx.try_global::<crate::workspace_smoke::ScreenFixture>() {
            Some(fixture) if fixture.missing.get() => (
                "SSH \u{10ffff} demo@example.invalid".to_owned(),
                Some("176 \u{10ffff} 45".to_owned()),
            ),
            Some(fixture) if fixture.reference.get() => (
                "SSH \u{2022} demo@example.invalid".to_owned(),
                Some("176 \u{00d7} 45".to_owned()),
            ),
            Some(_) => (
                ssh_status("demo", "example.invalid"),
                Some(grid_dimensions(176, 45)),
            ),
            None => (connection, size),
        };
        let theme = cx.theme();
        div()
            .id("terminal-statusbar")
            .relative()
            .flex()
            .items_center()
            .gap(ui::space::XS)
            .flex_none()
            .h(ui::tokens::COMPACT_HEIGHT)
            .px(ui::space::XS)
            .border_t_1()
            .border_color(cx.theme().status_bar_border)
            .bg(theme.status_bar)
            .caption_text()
            .text_color(if focused {
                theme.foreground
            } else {
                theme.muted_foreground
            })
            .child(
                crate::appearance::profile_icon(&self.profile.transport)
                    .size(px(12.))
                    .flex_none(),
            )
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
            .when(self.production, |bar| {
                bar.child(
                    div()
                        .flex_none()
                        .text_color(cx.theme().danger)
                        .child("PROD"),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::space::XS)
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .when(self.sftp_visible, |details| {
                        let sync = self
                            .sftp
                            .as_ref()
                            .is_some_and(|browser| browser.read(cx).following_shell());
                        details.child(div().flex_none().child(if sync {
                            "SFTP / Follow CWD"
                        } else {
                            "SFTP"
                        }))
                    })
                    .children(size)
                    .child(div().flex_none().child("UTF-8")),
            )
            .child(self.pane_actions(cx))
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

impl TerminalView {
    pub(crate) fn working_directory(&self) -> Option<std::path::PathBuf> {
        if !matches!(&self.profile.transport, Transport::Local { .. }) {
            return None;
        }
        self.session
            .as_ref()
            .and_then(|session| session.shell_directory())
            .as_deref()
            .and_then(local_directory::absolute_path)
            .or_else(|| {
                self.profile
                    .cwd
                    .clone()
                    .or_else(|| std::env::current_dir().ok())
            })
    }
}

impl BasePanel for TerminalView {
    fn panel_name(&self) -> &'static str {
        PANEL_NAME
    }

    fn dump(&self, cx: &App) -> PanelState {
        let mut state = PanelState::new(PANEL_NAME);
        let id = &self.profile.id;
        let mut info = if matches!(&self.profile.transport, Transport::Ssh(ssh) if ssh.login_script.is_empty())
        {
            self.session
                .as_ref()
                .and_then(|session| session.shell_directory())
                .or_else(|| self.restored_remote_directory.clone())
                .filter(|directory| {
                    crate::terminal_core::ssh::is_posix_working_directory(directory)
                })
                .map(|directory| serde_json::json!({ "profile": id, "remote_cwd": directory }))
        } else {
            self.working_directory()
                .map(|directory| serde_json::json!({ "profile": id, "cwd": directory }))
        };
        if let Some(capture) = cx.try_global::<ScrollbackCapture>()
            && self.profile.scrollback != 0
            && matches!(
                &self.profile.transport,
                Transport::Local { .. } | Transport::Ssh(_)
            )
        {
            let remaining = capture.0.get();
            let text = match &self.session {
                Some(session) if remaining != 0 => session.saved_scrollback(remaining),
                None => self
                    .pending_scrollback
                    .as_deref()
                    .filter(|text| text.len() <= remaining)
                    .map(str::to_owned),
                Some(_) => None,
            };
            if let Some(text) = text {
                capture.0.set(remaining - text.len());
                info.get_or_insert_with(|| serde_json::json!({ "profile": id }))["scrollback"] =
                    serde_json::Value::String(text);
            }
        }
        state.info =
            PanelInfo::panel(info.unwrap_or_else(|| serde_json::Value::String(id.clone())));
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

        let mut terminal = terminal_canvas(self.production, self.disconnected, cx.theme().danger)
            .id("terminal-canvas")
            .role(Role::Terminal)
            .aria_label(format!("{} terminal", self.profile.name))
            .aria_description(
                "Press Control Shift Y to read visible output. Press F6 for workspace controls.",
            )
            .key_context("Terminal")
            .track_focus(&self.focus)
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
                let query = view.search.read(cx).value().to_string();
                view.start_search(query, false, cx);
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
                    view.stop_selection_drag();
                    let output = view.frame.borrow().output_at(event.position);
                    if let Some((line, next, continuation)) = output {
                        cx.stop_propagation();
                        let (reply, copied) = async_channel::bounded(1);
                        view.terminal_request(TerminalRequest::Output(
                            line,
                            next,
                            continuation,
                            reply,
                        ));
                        view.receive_copy(copied, Some(line), cx);
                        return;
                    }
                    let viewport = view.frame.borrow().viewport;
                    if event.click_count >= 2 {
                        let range = viewport.zip(view.word_at(event.position)).map(
                            |(grid, (start, end))| (grid.point_at(start), Some(grid.point_at(end))),
                        );
                        view.terminal_request(TerminalRequest::Select(range));
                    } else if let Some((grid, index)) = viewport.zip(view.cell_at(event.position)) {
                        let anchor = grid.point_at(index);
                        view.selection_drag = Some(SelectionDrag {
                            anchor,
                            pointer: event.position,
                            extended: false,
                        });
                        view.terminal_request(TerminalRequest::Select(Some((anchor, None))));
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
                    if view.has_selection() {
                        view.copy_selection(true, cx);
                    } else {
                        view.paste_clipboard(window, cx);
                    }
                    cx.stop_propagation();
                }),
            )
            .on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    view.move_selection(event.position, cx);
                } else {
                    view.stop_selection_drag();
                }
            }))
            .on_mouse_exit(cx.listener(|view, event: &MouseExitEvent, _, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    view.move_selection(event.position, cx);
                }
            }))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|view, _, _, _| {
                    view.stop_selection_drag();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, event: &MouseUpEvent, _, cx| {
                    if let Some(drag) = view.stop_selection_drag()
                        && !drag.extended
                        && !view.scrollbar_dragging
                        && let Some(index) = view.cell_at(event.position)
                    {
                        let frame = view.frame.borrow();
                        if let Some(viewport) = frame.viewport
                            && viewport.point_at(index) == drag.anchor
                            && !viewport.mode.contains(TermMode::ALT_SCREEN)
                            && let Some(url) = web_link_at(&frame.cells, viewport.columns, index)
                        {
                            open_terminal_url(url, cx);
                        }
                    }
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
                        terminal: cx.entity().downgrade(),
                        session,
                        frame: self.frame.clone(),
                        cursor_visible: self.cursor_visible,
                        #[cfg(all(test, windows))]
                        grid: self.grid.entity_id(),
                        suggestion: if self.focus.is_focused(window)
                            && !self.has_selection()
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
            let total = self.search_results.total;
            let counter = if self.search_query.is_empty() {
                String::new()
            } else if self.search_pattern.is_none() {
                "Invalid pattern".to_owned()
            } else if self.search_task.is_some() && total == 0 {
                "…".to_owned()
            } else if total == 0 {
                "0 of 0".to_owned()
            } else {
                format!("{} of {total}", self.search_results.index + 1)
            };
            let options = self.search_options;
            let toggle = |id,
                          symbol: &'static str,
                          label: &'static str,
                          active: bool,
                          changed: SearchOptions| {
                ui::button(id)
                    .ghost()
                    .xsmall()
                    .label(symbol)
                    .selected(active)
                    .toggled(active)
                    .when(active, |button| {
                        button
                            .bg(cx.theme().secondary)
                            .text_color(cx.theme().primary)
                    })
                    .accessibility_label(label)
                    .tooltip(label)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.search.focus_handle(cx).focus(window, cx);
                        view.search_options = changed;
                        let query = view.search.read(cx).value().to_string();
                        view.start_search(query, true, cx);
                    }))
            };
            let navigate = |id, icon, label: &'static str, older| {
                ui::button(id)
                    .ghost()
                    .xsmall()
                    .icon(Icon::new(icon))
                    .accessibility_label(label)
                    .tooltip(label)
                    .disabled(total == 0 && self.search_task.is_none())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.search.focus_handle(cx).focus(window, cx);
                        view.move_match(older, cx);
                    }))
            };
            pane = pane.child(
                div()
                    .id("scrollback-search")
                    .key_context("TerminalSearch")
                    .absolute()
                    .top(px(8.))
                    .left(px(8.))
                    .right(px(12.))
                    .flex()
                    .justify_end()
                    .capture_action(cx.listener(|view, _: &MoveUp, _, cx| {
                        cx.stop_propagation();
                        view.move_match(true, cx);
                    }))
                    .capture_action(cx.listener(|view, _: &MoveDown, _, cx| {
                        cx.stop_propagation();
                        view.move_match(false, cx);
                    }))
                    .on_action(cx.listener(|view, _: &DismissSearch, window, cx| {
                        view.search_open = false;
                        view.start_search(String::new(), false, cx);
                        view.focus.focus(window, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(520.))
                            .max_w_full()
                            .min_w_0()
                            .occlude()
                            .rounded(ui::tokens::PANEL_RADIUS)
                            .border_1()
                            .border_color(cx.theme().sidebar_border)
                            .bg(cx.theme().sidebar)
                            .p(ui::space::XS)
                            .shadow_lg()
                            .flex()
                            .items_center()
                            .gap(ui::space::XS)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(ui::search(&self.search, "Find in scrollback")),
                            )
                            .child(
                                div()
                                    .caption_text()
                                    .flex_none()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(counter),
                            )
                            .child(toggle(
                                "find-case",
                                "Aa",
                                "Match case",
                                options.match_case,
                                SearchOptions {
                                    match_case: !options.match_case,
                                    ..options
                                },
                            ))
                            .child(toggle(
                                "find-word",
                                "ab",
                                "Whole word",
                                options.whole_word,
                                SearchOptions {
                                    whole_word: !options.whole_word,
                                    ..options
                                },
                            ))
                            .child(toggle(
                                "find-regex",
                                ".*",
                                "Regular expression",
                                options.regex,
                                SearchOptions {
                                    regex: !options.regex,
                                    ..options
                                },
                            ))
                            .child(navigate(
                                "find-older",
                                IconName::ChevronUp,
                                "Previous match (↑)",
                                true,
                            ))
                            .child(navigate(
                                "find-newer",
                                IconName::ChevronDown,
                                "Next match (↓)",
                                false,
                            )),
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
            .or_else(|| connecting.then(|| CONNECTING_LABEL.into()))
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
        if let Some(library) = &self.library {
            let terminal = cx.entity_id();
            let entity = cx.entity().downgrade();
            let previous_size = self.library_pane_size;
            let available = previous_size.unwrap_or(window.viewport_size());
            let margin = ui::space::SM;
            let max_width = (available.width - margin * 2.).max(px(0.));
            let max_height = (available.height - margin * 2.).max(px(0.));
            let desired = self.library_bounds.unwrap_or_else(|| {
                let width = (available.width * 0.82).max(px(680.)).min(max_width);
                let height = available.height * 0.78;
                Bounds::new(
                    point(
                        (available.width - width) * 0.5,
                        (available.height - height) * 0.5,
                    ),
                    size(width, height),
                )
            });
            let width = desired.size.width.max(px(420.)).min(max_width);
            let height = desired.size.height.max(px(280.)).min(max_height);
            let position = point(
                desired
                    .origin
                    .x
                    .clamp(margin, (available.width - width - margin).max(margin)),
                desired
                    .origin
                    .y
                    .clamp(margin, (available.height - height - margin).max(margin)),
            );
            let bounds = Bounds::new(position, size(width, height));
            let handles = [
                LibraryHandle::Left,
                LibraryHandle::Right,
                LibraryHandle::Top,
                LibraryHandle::Bottom,
            ]
            .into_iter()
            .enumerate()
            .map(|(index, handle)| {
                let grip = div()
                    .id(("library-edge", index))
                    .absolute()
                    .occlude()
                    .on_drag(
                        LibraryDrag::new(terminal, handle, bounds),
                        LibraryDrag::begin,
                    );
                let thickness = px(7.);
                match handle {
                    LibraryHandle::Left => grip
                        .left_0()
                        .top_0()
                        .h_full()
                        .w(thickness)
                        .cursor_col_resize(),
                    LibraryHandle::Right => grip
                        .right_0()
                        .top_0()
                        .h_full()
                        .w(thickness)
                        .cursor_col_resize(),
                    LibraryHandle::Top => grip
                        .top_0()
                        .left_0()
                        .w_full()
                        .h(thickness)
                        .cursor_row_resize(),
                    LibraryHandle::Bottom => grip
                        .bottom_0()
                        .left_0()
                        .w_full()
                        .h(thickness)
                        .cursor_row_resize(),
                    LibraryHandle::Move => unreachable!(),
                }
            });
            pane = pane
                .on_children_prepainted(move |children, window, cx| {
                    // The first child is the full terminal canvas, including in split panes.
                    if let Some(canvas) = children.first()
                        && Some(canvas.size) != previous_size
                    {
                        let size = canvas.size;
                        let entity = entity.clone();
                        window.defer(cx, move |_, cx| {
                            let _ = entity.update(cx, |view, cx| {
                                view.library_pane_size = Some(size);
                                cx.notify();
                            });
                        });
                    }
                })
                .on_drag_move(cx.listener(
                    move |view, event: &DragMoveEvent<LibraryDrag>, _, cx| {
                        let drag = event.drag(cx);
                        if drag.terminal == terminal && view.library.is_some() {
                            let next = drag.adjusted(event.event.position, available);
                            drag.pending.set(Some(next));
                            ui::update_if_changed(&mut view.library_bounds, Some(next), || {
                                cx.notify()
                            });
                        }
                    },
                ))
                .child(
                    div()
                        .id("floating-command-library")
                        .absolute()
                        .top(position.y)
                        .left(position.x)
                        .w(width)
                        .h(height)
                        .occlude()
                        .flex()
                        .flex_col()
                        .p(ui::space::SM)
                        .rounded(ui::tokens::PANEL_RADIUS)
                        .shadow_lg()
                        .bg(cx.theme().popover)
                        .text_color(cx.theme().popover_foreground)
                        .body_text(cx)
                        .capture_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                            let key = &event.keystroke;
                            if key.key == "escape"
                                || (key.key == "space"
                                    && key.modifiers.control
                                    && key.modifiers.shift)
                            {
                                cx.stop_propagation();
                                window.prevent_default();
                                view.dismiss_command_library(window, cx);
                            }
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .id("library-drag-handle")
                                        .flex_1()
                                        .cursor_grab()
                                        .child("Command library")
                                        .on_drag(
                                            LibraryDrag::new(terminal, LibraryHandle::Move, bounds),
                                            LibraryDrag::begin,
                                        ),
                                )
                                .child(
                                    ui::button("close-library")
                                        .ghost()
                                        .xsmall()
                                        .label("Close")
                                        .tooltip("Close (Esc)")
                                        .on_click(cx.listener(|view, _, window, cx| {
                                            view.dismiss_command_library(window, cx)
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .id("floating-library-content")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .child(div().h_full().min_h(px(320.)).child(library.clone())),
                        )
                        .children(handles),
                );
        }
        let root = crate::workspace_smoke::track_terminal(div(), cx.entity_id(), cx);
        let focused = self.contains_pane_focus(window, cx) || self.pane_menu_open;
        pane_smoke::record_focus(cx.entity_id(), focused, cx);
        let mut root = root
            .id("terminal-pane")
            .track_focus(&self.pane_focus)
            .size_full()
            .flex()
            .flex_col();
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
                .child(if prompt.challenge.host_verification {
                    "SSH host verification"
                } else {
                    "SSH authentication"
                });
            if !prompt.challenge.title.is_empty() {
                form = form.child(prompt.challenge.title.clone());
            }
            if !prompt.challenge.instructions.is_empty() {
                for line in prompt.challenge.instructions.lines() {
                    form = form.child(line.to_owned());
                }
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
                                ui::update_if_changed(&mut prompt.remember, *checked, || {
                                    cx.notify()
                                });
                            }
                        })),
                );
            }
            let mut actions = div().flex().gap(ui::space::SM);
            if prompt.challenge.host_verification {
                for (id, label, decision) in [
                    ("ssh-trust-once", "Trust once", HostKeyDecision::TrustOnce),
                    (
                        "ssh-trust-save",
                        "Trust & Save",
                        HostKeyDecision::TrustAndSave,
                    ),
                ] {
                    actions = actions.child(ui::button(id).label(label).on_click(cx.listener(
                        move |view, _, window, cx| {
                            if let Some(prompt) = view.ssh_prompt.take() {
                                prompt.challenge.respond_host_key(decision);
                            }
                            view.focus.focus(window, cx);
                            window.refresh();
                            cx.notify();
                        },
                    )));
                }
            } else {
                actions = actions.child(ui::button("submit-ssh-auth").label("Continue").on_click(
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
                        window.refresh();
                        cx.notify();
                    }),
                ));
            }
            root = root.child(
                form.child(
                    actions.child(ui::button("cancel-ssh-auth").label("Cancel").on_click(
                        cx.listener(|view, _, window, cx| {
                            view.ssh_prompt = None;
                            view.focus.focus(window, cx);
                            window.refresh();
                            cx.notify();
                        }),
                    )),
                ),
            );
        }
        let row = div();
        #[cfg(all(test, windows))]
        let row = crate::sftp::browser::gui_test::track_split(row, cx);
        let mut row = row
            .id("terminal-pane-body")
            .relative()
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(div().flex_1().min_w_0().h_full().child(pane));
        if self.sftp_visible
            && let Some(browser) = &self.sftp
        {
            let max_width = window.viewport_size().width * 0.55;
            let min_width = px(245.).min(max_width);
            let max_width = px(640.).min(max_width);
            let width = self.sftp_width.min(max_width);
            let terminal = cx.entity_id();
            row = row
                .on_drag_move(
                    cx.listener(move |view, event: &DragMoveEvent<SftpResize>, _, cx| {
                        let drag = event.drag(cx);
                        if drag.terminal == terminal {
                            let next = (drag.width + drag.start_x.get() - event.event.position.x)
                                .clamp(min_width, max_width);
                            ui::update_if_changed(&mut view.sftp_width, next, || cx.notify());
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
                        .map(|drawer| crate::workspace_smoke::track_seam(drawer, "SFTP drawer", cx))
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
                                        let Some(delta) = ui::horizontal_resize_delta(
                                            event.keystroke.key.as_str(),
                                        ) else {
                                            return;
                                        };
                                        cx.stop_propagation();
                                        let next = (width - delta).clamp(min_width, max_width);
                                        ui::update_if_changed(&mut view.sftp_width, next, || {
                                            cx.notify()
                                        });
                                    },
                                ))
                                .absolute()
                                .left_0()
                                .top(ui::space::SM)
                                .bottom(ui::space::SM)
                                .rounded_full()
                                .w(px(6.))
                                .occlude()
                                .map(|handle| {
                                    crate::workspace_smoke::track_edge(handle, "SFTP", cx)
                                })
                                .cursor_col_resize()
                                .hover(|style| style.bg(cx.theme().ring.opacity(0.50)))
                                .on_drag(
                                    SftpResize {
                                        terminal,
                                        width,
                                        start_x: Cell::new(px(0.)),
                                    },
                                    |drag, _, window, cx| {
                                        ui::start_horizontal_drag(drag, &drag.start_x, window, cx)
                                    },
                                ),
                        ),
                    "sftp-drawer-enter",
                    cx,
                ));
        }
        root.child(row).child(self.status_bar(focused, cx))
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

fn open_terminal_url(url: String, cx: &App) {
    if let Some(probe) = cx.try_global::<crate::workspace_smoke::BrowserProbe>() {
        probe.0.borrow_mut().push(url);
    } else {
        cx.open_url(&url);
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
