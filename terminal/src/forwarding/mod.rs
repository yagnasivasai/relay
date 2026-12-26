use crate::broadcast::plain_rows::{self, Part};
use crate::terminal_core::ssh::SshConnection;
use crate::*;
use anyhow::Context as _;
use std::{
    io::{self, Read},
    os::windows::io::AsRawHandle,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, RecvTimeoutError},
    thread,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    },
};

mod picker;

const LIMIT: usize = 8;
const STATUS_WIDTH: Pixels = px(200.);
const FIELD_WIDTH: Pixels = px(180.);

pub(super) struct Manager {
    kubernetes: bool,
    tunnel_mode: TunnelMode,
    ssh: Option<EntityId>,
    context: Entity<InputState>,
    namespace: Entity<InputState>,
    destination: Entity<InputState>,
    local: Entity<InputState>,
    remote: Entity<InputState>,
    rows: Vec<Row>,
    next_id: usize,
    error: Option<String>,
    picker: picker::Picker,
}

struct Row {
    id: usize,
    title: String,
    port: u16,
    local_listener: bool,
    status: Status,
    stop: Option<mpsc::Sender<()>>,
}

enum Status {
    Starting,
    Active,
    Stopping,
    Stopped,
    Failed(String),
}

enum Destination {
    Ssh {
        ssh: SshConnection,
        target: SshTarget,
    },
    Kubernetes(Command),
}

enum SshTarget {
    Local(String, u16),
    Dynamic,
    Remote {
        host: String,
        port: u16,
        exposed: bool,
    },
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum TunnelMode {
    #[default]
    Local,
    Dynamic,
    Remote,
    RemoteNetwork,
}

impl TunnelMode {
    const ALL: [Self; 4] = [
        Self::Local,
        Self::Dynamic,
        Self::Remote,
        Self::RemoteNetwork,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Local => "Local (-L)",
            Self::Dynamic => "Dynamic SOCKS5 (-D)",
            Self::Remote => "Remote (-R)",
            Self::RemoteNetwork => "Remote, server network (-R)",
        }
    }

    fn is_remote(self) -> bool {
        matches!(self, Self::Remote | Self::RemoteNetwork)
    }
}

impl Manager {
    pub(crate) fn focus_handle(&self, cx: &App) -> FocusHandle {
        if !self.kubernetes && self.tunnel_mode == TunnelMode::Dynamic {
            self.local.focus_handle(cx)
        } else {
            self.destination.focus_handle(cx)
        }
    }
}

pub(super) fn title(kube: bool) -> &'static str {
    if kube {
        "Kubernetes port forwarding"
    } else {
        "SSH tunnels"
    }
}

impl Workspace {
    pub(super) fn forward_manager(&self, kube: bool) -> Option<&Manager> {
        if kube {
            self.kube_forwards.as_ref()
        } else {
            self.forwards.as_ref()
        }
    }

    fn forward_manager_mut(&mut self, kube: bool) -> Option<&mut Manager> {
        if kube {
            self.kube_forwards.as_mut()
        } else {
            self.forwards.as_mut()
        }
    }

    /// Opens Port forwards in its own tab, switches to it if it is already open, and closes it
    /// when it is the tab you are on.
    pub(super) fn toggle_forwards(
        &mut self,
        kube: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| matches!(tab, WorkspaceTab::Forwards(_, kind) if *kind == kube))
        {
            if index == self.active {
                self.close_tab(index, window, cx);
            } else {
                self.select_tab(index, window, cx);
            }
            return;
        }
        if kube && self.kubernetes_contexts.is_none() && self.kubernetes_load.is_none() {
            self.load_kubernetes_contexts(cx);
        }
        let slot = if kube {
            &mut self.kube_forwards
        } else {
            &mut self.forwards
        };
        if slot.is_none() {
            let input = |label, window: &mut Window, cx: &mut Context<Self>| {
                cx.new(|cx| InputState::new(window, cx).placeholder(label))
            };
            *slot = Some(Manager {
                kubernetes: kube,
                tunnel_mode: TunnelMode::default(),
                ssh: None,
                context: input("Kubernetes context", window, cx),
                namespace: input("Namespace (default)", window, cx),
                destination: input("Destination", window, cx),
                local: input(if kube { "Local port" } else { "Listen port" }, window, cx),
                remote: input("Destination port", window, cx),
                rows: Vec::new(),
                next_id: 0,
                error: None,
                picker: Default::default(),
            });
        }
        if let Some(manager) = slot {
            let id = manager.destination.entity_id();
            self.open_tool_tab(WorkspaceTab::Forwards(id, kube), window, cx);
        }
    }

    fn forward_spec(&self, kube: bool, cx: &App) -> anyhow::Result<(u16, String, Destination)> {
        let manager = self
            .forward_manager(kube)
            .context("Open the forwarding manager")?;
        let mode = manager.tunnel_mode;
        let listen = parse_port(&manager.local.read(cx).value()).context(if mode.is_remote() {
            "Server listen port"
        } else {
            "Local port"
        })?;
        let destination = manager.destination.read(cx).value();
        let name = destination.trim();
        if manager.kubernetes {
            let port = parse_port(&manager.remote.read(cx).value()).context("Destination port")?;
            anyhow::ensure!(!name.is_empty(), "Enter a destination");
            let context = manager.context.read(cx).value();
            let context = context.trim();
            let namespace = manager.namespace.read(cx).value();
            let namespace = namespace.trim();
            let namespace = if namespace.is_empty() {
                "default"
            } else {
                namespace
            };
            let command = kube_command(
                &self.kubectl_executable,
                self.kubeconfig.as_deref(),
                context,
                namespace,
                name,
                listen,
                port,
            )?;
            Ok((
                listen,
                format!("Kubernetes {context} / {namespace} / {name}:{port}"),
                Destination::Kubernetes(command),
            ))
        } else {
            let target = self
                .ssh_targets(cx)
                .into_iter()
                .find(|t| Some(t.id) == manager.ssh)
                .context("Select a connected SSH session")?;
            let (label, route) = if mode == TunnelMode::Dynamic {
                (
                    format!("127.0.0.1:{listen} → SOCKS5 via {}", target.label),
                    SshTarget::Dynamic,
                )
            } else {
                anyhow::ensure!(valid_host(name), "Enter a destination hostname or IP");
                let port =
                    parse_port(&manager.remote.read(cx).value()).context("Destination port")?;
                if mode.is_remote() {
                    let exposed = mode == TunnelMode::RemoteNetwork;
                    let bind = if exposed {
                        "server network"
                    } else {
                        "server loopback"
                    };
                    (
                        format!("{} ({bind}):{listen} → {name}:{port}", target.label),
                        SshTarget::Remote {
                            host: name.into(),
                            port,
                            exposed,
                        },
                    )
                } else {
                    (
                        format!("127.0.0.1:{listen} → {name}:{port} via {}", target.label),
                        SshTarget::Local(name.into(), port),
                    )
                }
            };
            Ok((
                listen,
                label,
                Destination::Ssh {
                    ssh: target.ssh,
                    target: route,
                },
            ))
        }
    }

    fn start_forward(&mut self, kube: bool, window: &mut Window, cx: &mut Context<Self>) {
        let spec = self
            .forward_spec(kube, cx)
            .and_then(|(port, title, destination)| {
                let active = [self.forwards.as_ref(), self.kube_forwards.as_ref()]
                    .into_iter()
                    .flatten()
                    .flat_map(|manager| &manager.rows)
                    .filter(|row| row.stop.is_some());
                let local_listener = !matches!(
                    &destination,
                    Destination::Ssh {
                        target: SshTarget::Remote { .. },
                        ..
                    }
                );
                anyhow::ensure!(
                    !local_listener
                        || !active
                            .clone()
                            .any(|row| row.local_listener && row.port == port),
                    "Local port {port} is already managed by Relay"
                );
                anyhow::ensure!(
                    active.count() < LIMIT,
                    "Stop a forward before starting another (limit {LIMIT})"
                );
                Ok((port, title, destination, local_listener))
            });
        let Some(manager) = self.forward_manager_mut(kube) else {
            return;
        };
        let (port, title, destination, local_listener) = match spec {
            Ok(spec) => spec,
            Err(error) => {
                manager.error = Some(format!("{error:#}"));
                cx.notify();
                return;
            }
        };
        if manager.rows.len() >= 32
            && let Some(position) = manager.rows.iter().position(|row| row.stop.is_none())
        {
            manager.rows.remove(position);
        }
        manager.error = None;
        let id = manager.next_id;
        manager.next_id += 1;
        let submitted_local = manager.local.read(cx).value();
        let submitted_mode = manager.tunnel_mode;
        let (stop, controller) = mpsc::channel();
        let (updates, events) = async_channel::bounded(2);
        match thread::Builder::new()
            .name("relay-forward".into())
            .spawn(move || {
                let result = match destination {
                    Destination::Ssh { ssh, target } => {
                        run_ssh(ssh, port, target, &controller, &updates)
                    }
                    Destination::Kubernetes(command) => {
                        run_kube(command, port, &controller, &updates)
                    }
                };
                let status = match result {
                    Ok(()) => Status::Stopped,
                    Err(error) => Status::Failed(error.to_string()),
                };
                let _ = updates.send_blocking(status);
            }) {
            Ok(_) => manager.rows.push(Row {
                id,
                title,
                port,
                local_listener,
                status: Status::Starting,
                stop: Some(stop),
            }),
            Err(error) => {
                manager.error = Some(error.to_string());
                cx.notify();
                return;
            }
        }
        cx.spawn_in(window, async move |workspace, cx| {
            while let Ok(status) = events.recv().await {
                if cx
                    .update(|window, cx| {
                        workspace.update(cx, |view, cx| {
                            let visible = matches!(
                                view.tabs.get(view.active),
                                Some(WorkspaceTab::Forwards(_, kind)) if *kind == kube
                            );
                            if let Some(manager) = view.forward_manager_mut(kube)
                                && let Some(row) = manager.rows.iter_mut().find(|row| row.id == id)
                            {
                                if matches!(status, Status::Stopped | Status::Failed(_)) {
                                    row.stop = None;
                                }
                                if !matches!(row.status, Status::Stopping)
                                    || !matches!(status, Status::Active)
                                {
                                    use gpui_component::notification::NotificationType;
                                    let toast = match &status {
                                        Status::Active => Some((
                                            NotificationType::Success,
                                            format!("Forward active on port {port}"),
                                        )),
                                        Status::Failed(_) => Some((
                                            NotificationType::Error,
                                            format!("Forward failed on port {port}"),
                                        )),
                                        _ => None,
                                    };
                                    let started = matches!(row.status, Status::Starting)
                                        && matches!(status, Status::Active);
                                    row.status = status;
                                    if started
                                        && manager.next_id == id + 1
                                        && manager.tunnel_mode == submitted_mode
                                        && manager.local.read(cx).value() == submitted_local
                                    {
                                        manager.local.update(cx, |input, cx| {
                                            input.set_value("", window, cx);
                                            if visible {
                                                input.focus_handle(cx).focus(window, cx);
                                            }
                                        });
                                    }
                                    if let Some((kind, message)) = toast {
                                        crate::ui::toast(window, cx, kind, &message);
                                    }
                                }
                                cx.notify();
                            }
                        })
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_forwards(&self, kube: bool, cx: &mut Context<Self>) -> AnyElement {
        let manager = self
            .forward_manager(kube)
            .expect("Forward manager initialized on open");
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p_4()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(title(kube)))
                    .child(
                        Button::new("close-forwards")
                            .small()
                            .ghost()
                            .label("Back to terminal")
                            .on_click(cx.listener(move |workspace, _, window, cx| {
                                workspace.toggle_forwards(kube, window, cx)
                            })),
                    ),
            )
            .when(kube, |panel| {
                panel
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .items_center()
                            .children(self.forward_kubernetes_picker(manager, cx))
                            .child(div().w(FIELD_WIDTH).child(Input::new(&manager.destination)
                                .aria_label("Kubernetes resource (pod/name, service/name or deployment/name)")))
                            .map(|row| plain_rows::track(row, Part::KubernetesResourceRow, cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .items_center()
                            .child(div().w(FIELD_WIDTH).child(Input::new(&manager.local).aria_label("Local port")))
                            .child(self.forward_destination_port(manager, cx))
                            .child(Self::forward_start_button(true, false, cx))
                            .map(|row| plain_rows::track(row, Part::KubernetesPortRow, cx)),
                    )
                    .child(div().text_sm().text_color(cx.theme().muted_foreground)
                        .child("Use pod/name, service/name, or deployment/name. Binds to 127.0.0.1."))
            })
            .when(!kube, |panel| panel.child(self.ssh_tunnel_form(manager, cx)))
            .children(
                manager
                    .error
                    .as_ref()
                    .map(|error| div().text_color(cx.theme().danger).child(error.clone())),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(div().flex_1().child(if kube { "Forward" } else { "Tunnel" }))
                            .child(div().w(STATUS_WIDTH).child("Status"))
                            .map(|row| plain_rows::track(row, Part::ForwardHeading, cx)),
                    )
                    .when(manager.rows.is_empty(), |list| {
                        list.child(
                            div().text_sm().text_color(cx.theme().muted_foreground)
                                .child(if kube { "No managed forwards" } else { "No tunnels yet" }),
                        )
                    })
                    .children(manager.rows.iter().rev().enumerate().map(|(index, row)| {
                        let id = row.id;
                        let status = match &row.status {
                            Status::Starting => "Starting".into(),
                            Status::Active => "Active".into(),
                            Status::Stopping => "Stopping".into(),
                            Status::Stopped => "Stopped".into(),
                            Status::Failed(error) => format!("Failed: {error}"),
                        };
                        let endpoint = if kube {
                            format!("127.0.0.1:{} → {}", row.port, row.title)
                        } else {
                            row.title.clone()
                        };
                        let actions = div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .w(STATUS_WIDTH)
                            .child(div().flex_1().min_w_0().child(status))
                            .children(row.stop.as_ref().map(|_| {
                                smoke::track_button(div(), smoke::ButtonKind::Stop(id), cx).child(
                                    Button::new(("stop-forward", id))
                                        .small()
                                        .ghost()
                                        .label("Stop")
                                        .disabled(matches!(row.status, Status::Stopping))
                                        .on_click(cx.listener(move |view, _, _, cx| {
                                            if let Some(row) =
                                                view.forward_manager_mut(kube).and_then(|m| {
                                                    m.rows.iter_mut().find(|r| r.id == id)
                                                })
                                                && let Some(stop) = &row.stop
                                            {
                                                let _ = stop.send(());
                                                row.status = Status::Stopping;
                                                cx.notify();
                                            }
                                        })),
                                )
                            }));
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .py_1()
                            .child(div().flex_1().min_w_0().child(endpoint))
                            .child(plain_rows::track(actions, Part::ForwardActions(index), cx))
                            .map(|row| plain_rows::track(row, Part::ForwardRow(index), cx))
                    }))
                    .map(|list| plain_rows::track(list, Part::ForwardList, cx))
                    .id("forward-list")
                    .overflow_y_scroll(),
            )
            .into_any_element()
    }
    fn forward_start_button(kube: bool, disabled: bool, cx: &mut Context<Self>) -> Div {
        smoke::track_button(div(), smoke::ButtonKind::Start, cx).child(
            Button::new("start-forward")
                .small()
                .primary()
                .label(if kube { "Start" } else { "Add tunnel" })
                .disabled(disabled)
                .on_click(
                    cx.listener(move |view, _, window, cx| view.start_forward(kube, window, cx)),
                ),
        )
    }

    fn ssh_tunnel_form(&self, manager: &Manager, cx: &mut Context<Self>) -> Div {
        let targets = self.ssh_targets(cx);
        let selected = targets.iter().find(|target| Some(target.id) == manager.ssh);
        let has_selection = selected.is_some();
        let server_label = selected.map_or_else(
            || {
                if targets.is_empty() {
                    "Open an SSH session first"
                } else {
                    "Select SSH session"
                }
                .to_owned()
            },
            |target| target.label.clone(),
        );
        let mode = manager.tunnel_mode;
        let workspace = cx.entity().downgrade();
        let mode_target = workspace.clone();
        let listen_label = if mode.is_remote() {
            "Server listen port"
        } else {
            "Local listen port"
        };
        let destination_label = if mode.is_remote() {
            "Destination from this computer"
        } else {
            "Destination from the server"
        };
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(match mode {
                TunnelMode::Local => "Forward a local loopback port to a destination reachable from the SSH server.",
                TunnelMode::Dynamic => "Use the local loopback port as a SOCKS5 proxy through the SSH server.",
                TunnelMode::Remote => "Forward a loopback port on the SSH server to a destination reachable from this computer.",
                TunnelMode::RemoteNetwork => "Request a server-network listener. Server policy controls which clients can reach it.",
            }))
            .child(div().flex().flex_col().gap_1().child("SSH session")
                .child(Button::new("forward-ssh-target").small().outline().label(server_label)
                    .disabled(targets.is_empty())
                    .dropdown_menu(move |menu, _, _| {
                        targets.iter().fold(menu, |menu, target| {
                            let id = target.id;
                            let workspace = workspace.clone();
                            menu.item(PopupMenuItem::new(target.label.clone()).on_click(move |_, _, cx| {
                                let _ = workspace.update(cx, |view, cx| {
                                    if let Some(manager) = &mut view.forwards {
                                        manager.ssh = Some(id);
                                        manager.error = None;
                                        cx.notify();
                                    }
                                });
                            }))
                        }).scrollable(true)
                    })))
            .child(div().flex().flex_wrap().items_end().gap_2()
                .child(div().flex().flex_col().gap_1().child("Tunnel type")
                    .child(smoke::track_button(div(), smoke::ButtonKind::Mode, cx)
                    .child(Button::new("ssh-tunnel-mode").small().outline().label(mode.label())
                        .dropdown_menu(move |menu, _, _| {
                            TunnelMode::ALL.into_iter().fold(menu, |menu, option| {
                                let workspace = mode_target.clone();
                                menu.item(PopupMenuItem::new(option.label()).checked(mode == option)
                                    .on_click(move |_, _, cx| {
                                        let _ = workspace.update(cx, |view, cx| {
                                            if let Some(manager) = &mut view.forwards {
                                                manager.tunnel_mode = option;
                                                manager.error = None;
                                                cx.notify();
                                            }
                                        });
                                    }))
                            })
                        }))))
                .child(Self::ssh_tunnel_field(listen_label, &manager.local, px(142.)))
                .when(mode != TunnelMode::Dynamic, |form| form
                    .child(Self::ssh_tunnel_field(destination_label, &manager.destination, px(212.)))
                    .child(Self::ssh_tunnel_field("Destination port", &manager.remote, px(142.))))
                .child(Self::forward_start_button(false, !has_selection, cx))
                .map(|fields| plain_rows::track(fields, Part::TunnelFields, cx)))
            .map(|form| plain_rows::track(form, Part::TunnelForm, cx))
    }

    fn ssh_tunnel_field(label: &'static str, input: &Entity<InputState>, width: Pixels) -> Div {
        div()
            .w(width)
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_sm().child(label))
            .child(Input::new(input).small().aria_label(label))
    }
}

fn parse_port(input: &str) -> anyhow::Result<u16> {
    let port = input.trim().parse::<u16>()?;
    anyhow::ensure!(port != 0, "Enter a port between 1 and 65535");
    Ok(port)
}
fn valid_host(input: &str) -> bool {
    !input.is_empty()
        && input.len() <= 253
        && input
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':'))
}
fn valid_name(input: &str) -> bool {
    !input.is_empty()
        && input.len() <= 253
        && input.split('.').all(|part| {
            let bytes = part.as_bytes();
            let alnum = |byte: &u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
            bytes.first().is_some_and(alnum)
                && bytes.last().is_some_and(alnum)
                && bytes.iter().all(|b| alnum(b) || *b == b'-')
        })
}
fn kube_command(
    executable: &str,
    kubeconfig: Option<&str>,
    context: &str,
    namespace: &str,
    resource: &str,
    local: u16,
    remote: u16,
) -> anyhow::Result<Command> {
    anyhow::ensure!(
        !context.is_empty() && context.len() <= 256 && !context.chars().any(char::is_control),
        "Enter a Kubernetes context"
    );
    anyhow::ensure!(valid_name(namespace), "Enter a valid namespace");
    let (kind, name) = resource
        .split_once('/')
        .context("Enter a resource such as service/my-service")?;
    anyhow::ensure!(
        matches!(kind, "service" | "pod" | "deployment") && valid_name(name),
        "Use a valid pod/name, service/name, or deployment/name"
    );
    let mut command = kubernetes::command(executable, kubeconfig);
    command.args([
        &format!("--context={context}"),
        &format!("--namespace={namespace}"),
        "port-forward",
        "--address=127.0.0.1",
        "--pod-running-timeout=20s",
        resource,
        &format!("{local}:{remote}"),
    ]);
    Ok(command)
}

fn run_ssh(
    ssh: SshConnection,
    port: u16,
    target: SshTarget,
    stop: &mpsc::Receiver<()>,
    events: &async_channel::Sender<Status>,
) -> anyhow::Result<()> {
    use crate::terminal_core::ssh::{SshLocalForward, SshRemoteForward};

    enum Tunnel {
        Local(SshLocalForward),
        Remote(SshRemoteForward),
    }
    let tunnel = match target {
        SshTarget::Local(host, target) => {
            Tunnel::Local(ssh.start_local_forward(port, host, target)?)
        }
        SshTarget::Dynamic => Tunnel::Local(ssh.start_dynamic_forward(port)?),
        SshTarget::Remote {
            host,
            port: target,
            exposed,
        } => Tunnel::Remote(ssh.start_remote_forward(port, host, target, exposed)?),
    };
    drop(ssh);
    let _ = events.send_blocking(Status::Active);
    loop {
        let active = match &tunnel {
            Tunnel::Local(forward) => forward.is_active(),
            Tunnel::Remote(forward) => forward.is_active(),
        };
        if !active {
            anyhow::bail!("SSH tunnel closed");
        }
        if !matches!(
            stop.recv_timeout(Duration::from_millis(300)),
            Err(RecvTimeoutError::Timeout)
        ) {
            return match tunnel {
                Tunnel::Remote(forward) => forward.stop(),
                Tunnel::Local(forward) => {
                    forward.stop();
                    while forward.is_active() {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Ok(())
                }
            };
        }
    }
}

pub(super) struct Job(HANDLE);
impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: this job handle is owned by this value.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

impl Job {
    pub(super) fn attach(child: &Child) -> io::Result<Self> {
        // SAFETY: Windows receives a valid child process handle and initialized job info.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return Err(io::Error::last_os_error());
            }
            let job = Self(job);
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            ) == 0
                || AssignProcessToJobObject(job.0, child.as_raw_handle()) == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(job)
        }
    }
}

fn run_kube(
    mut command: Command,
    port: u16,
    stop: &mpsc::Receiver<()>,
    events: &async_channel::Sender<Status>,
) -> anyhow::Result<()> {
    let (reader, writer) = io::pipe()?;
    command
        .stdin(Stdio::null())
        .stdout(writer.try_clone()?)
        .stderr(writer);
    let mut child = command.spawn().context("Could not start kubectl")?;
    drop(command);
    let job = match Job::attach(&child) {
        Ok(job) => job,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error).context("Could not manage kubectl process");
        }
    };
    let ready = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let detail = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let report = thread::Builder::new()
        .name("relay-forward-output".into())
        .spawn({
            let ready = ready.clone();
            let detail = detail.clone();
            move || read_kube_output(reader, port, &ready, &detail)
        });
    let outcome = report
        .as_ref()
        .map_err(|error| anyhow::anyhow!("Could not monitor kubectl: {error}"))
        .and_then(|_| {
            let start = Instant::now();
            let mut announced = false;
            loop {
                if child.try_wait()?.is_some() {
                    return Ok(false);
                }
                if !announced && ready.load(std::sync::atomic::Ordering::Acquire) {
                    announced = true;
                    let _ = events.send_blocking(Status::Active);
                }
                if !announced && start.elapsed() > Duration::from_secs(30) {
                    anyhow::bail!("kubectl did not open the listener within 30 seconds");
                }
                if !matches!(
                    stop.recv_timeout(Duration::from_millis(150)),
                    Err(RecvTimeoutError::Timeout)
                ) {
                    return Ok(true);
                }
            }
        });
    drop(job);
    let _ = child.wait();
    if let Ok(report) = report {
        let _ = report.join();
    }
    if outcome? {
        return Ok(());
    }
    anyhow::bail!("kubectl stopped. {}", detail.lock().unwrap())
}

fn read_kube_output(
    mut reader: impl Read,
    port: u16,
    ready: &std::sync::atomic::AtomicBool,
    detail: &std::sync::Mutex<String>,
) {
    let expected = format!("Forwarding from 127.0.0.1:{port} -> ");
    let mut chunk = [0; 1024];
    let mut line = Vec::new();
    while let Ok(count) = reader.read(&mut chunk) {
        if count == 0 {
            break;
        }
        for &byte in &chunk[..count] {
            if byte == b'\n' {
                let text = String::from_utf8_lossy(&line);
                if text.starts_with(&expected) {
                    ready.store(true, std::sync::atomic::Ordering::Release);
                } else if !text.trim().is_empty() && !text.starts_with("Handling connection for ") {
                    *detail.lock().unwrap() =
                        text.chars().filter(|c| !c.is_control()).take(400).collect();
                }
                line.clear();
            } else if line.len() < 512 {
                line.push(byte);
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/forwards.rs"]
mod tests;

#[path = "../../../tests/smoke/forwards.rs"]
pub(super) mod smoke;
