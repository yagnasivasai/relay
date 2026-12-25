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
const FIELD_WIDTH: Pixels = px(180.);

pub(super) struct Manager {
    kubernetes: bool,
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
        host: String,
        port: u16,
    },
    Kubernetes(Command),
}

impl Manager {
    pub(crate) fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.destination.focus_handle(cx)
    }
}

impl Workspace {
    /// Opens Port forwards in its own tab, switches to it if it is already open, and closes it
    /// when it is the tab you are on.
    pub(super) fn toggle_forwards(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| matches!(tab, WorkspaceTab::Forwards(_)))
        {
            if index == self.active {
                self.close_tab(index, window, cx);
            } else {
                self.select_tab(index, window, cx);
            }
            return;
        }
        if self.forwards.is_none() {
            let input = |label, window: &mut Window, cx: &mut Context<Self>| {
                cx.new(|cx| InputState::new(window, cx).placeholder(label))
            };
            self.forwards = Some(Manager {
                kubernetes: false,
                ssh: None,
                context: input("Kubernetes context", window, cx),
                namespace: input("Namespace (default)", window, cx),
                destination: input("Destination", window, cx),
                local: input("Local port", window, cx),
                remote: input("Destination port", window, cx),
                rows: Vec::new(),
                next_id: 0,
                error: None,
                picker: Default::default(),
            });
        }
        if let Some(manager) = &self.forwards {
            let id = manager.destination.entity_id();
            self.open_tool_tab(WorkspaceTab::Forwards(id), window, cx);
        }
    }

    fn forward_spec(&self, cx: &App) -> anyhow::Result<(u16, String, Destination)> {
        let manager = self
            .forwards
            .as_ref()
            .context("Open the forwarding manager")?;
        let local = parse_port(&manager.local.read(cx).value()).context("Local port")?;
        let port = parse_port(&manager.remote.read(cx).value()).context("Destination port")?;
        let destination = manager.destination.read(cx).value();
        let name = destination.trim();
        anyhow::ensure!(!name.is_empty(), "Enter a destination");
        if manager.kubernetes {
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
                local,
                port,
            )?;
            Ok((
                local,
                format!("Kubernetes {context} / {namespace} / {name}:{port}"),
                Destination::Kubernetes(command),
            ))
        } else {
            anyhow::ensure!(valid_host(name), "Enter a destination hostname or IP");
            let target = self
                .ssh_targets(cx)
                .into_iter()
                .find(|t| Some(t.id) == manager.ssh)
                .context("Select a connected SSH session")?;
            Ok((
                local,
                format!("SSH {} → {name}:{port}", target.label),
                Destination::Ssh {
                    ssh: target.ssh,
                    host: name.to_owned(),
                    port,
                },
            ))
        }
    }

    fn start_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let spec = self.forward_spec(cx);
        let Some(manager) = &mut self.forwards else {
            return;
        };
        let (port, title, destination) = match spec {
            Ok(spec) => spec,
            Err(error) => {
                manager.error = Some(format!("{error:#}"));
                cx.notify();
                return;
            }
        };
        if manager
            .rows
            .iter()
            .any(|r| r.port == port && r.stop.is_some())
        {
            manager.error = Some(format!("Local port {port} is already managed by Relay"));
            cx.notify();
            return;
        }
        if manager.rows.iter().filter(|row| row.stop.is_some()).count() >= LIMIT {
            manager.error = Some(format!(
                "Stop a forward before starting another (limit {LIMIT})"
            ));
            cx.notify();
            return;
        }
        if manager.rows.len() >= 32
            && let Some(position) = manager.rows.iter().position(|row| row.stop.is_none())
        {
            manager.rows.remove(position);
        }
        manager.error = None;
        let id = manager.next_id;
        manager.next_id += 1;
        let submitted_local = manager.local.read(cx).value();
        let (stop, controller) = mpsc::channel();
        let (updates, events) = async_channel::bounded(2);
        match thread::Builder::new()
            .name("relay-forward".into())
            .spawn(move || {
                let result = match destination {
                    Destination::Ssh {
                        ssh,
                        host,
                        port: remote,
                    } => run_ssh(ssh, port, host, remote, &controller, &updates),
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
                                Some(WorkspaceTab::Forwards(_))
                            );
                            if let Some(manager) = &mut view.forwards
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

    pub(super) fn render_forwards(&self, cx: &mut Context<Self>) -> AnyElement {
        let manager = self
            .forwards
            .as_ref()
            .expect("Forward manager initialized on open");
        let ssh_targets = if manager.kubernetes {
            Vec::new()
        } else {
            self.ssh_targets(cx)
        };
        let ssh_label = ssh_targets
            .iter()
            .find(|t| Some(t.id) == manager.ssh)
            .map_or_else(|| "Select SSH session".to_owned(), |t| t.label.clone());
        let workspace = cx.entity().downgrade();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p_2()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Port forwards"),
                    )
                    .child(
                        Button::new("close-forwards")
                            .small()
                            .ghost()
                            .label("Back to terminal")
                            .on_click(cx.listener(|workspace, _, window, cx| {
                                workspace.toggle_forwards(window, cx)
                            })),
                    ),
            )
            .child(div().flex().gap_1().children(
                [(false, "SSH tunnel"), (true, "Kubernetes")].map(|(kube, label)| {
                    Button::new(label)
                        .small()
                        .ghost()
                        .label(label)
                        .when(manager.kubernetes == kube, |button| button.primary())
                        .on_click(cx.listener(move |workspace, _, _, cx| {
                            if let Some(manager) = &mut workspace.forwards {
                                manager.kubernetes = kube;
                                manager.error = None;
                                if kube
                                    && workspace.kubernetes_contexts.is_none()
                                    && workspace.kubernetes_load.is_none()
                                {
                                    workspace.load_kubernetes_contexts(cx);
                                }
                                cx.notify();
                            }
                        }))
                }),
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .when(manager.kubernetes, |form| {
                        form.children(self.forward_kubernetes_picker(manager, cx))
                    })
                    .when(!manager.kubernetes, |form| {
                        form.child(
                            Button::new("forward-ssh-target")
                                .small()
                                .label(ssh_label)
                                .dropdown_menu(move |menu, _, _| {
                                    ssh_targets
                                        .iter()
                                        .fold(menu, |menu, target| {
                                            let id = target.id;
                                            let workspace = workspace.clone();
                                            menu.item(
                                                PopupMenuItem::new(target.label.clone()).on_click(
                                                    move |_, _, cx| {
                                                        let _ = workspace.update(cx, |view, cx| {
                                                            if let Some(manager) =
                                                                &mut view.forwards
                                                            {
                                                                manager.ssh = Some(id);
                                                                cx.notify();
                                                            }
                                                        });
                                                    },
                                                ),
                                            )
                                        })
                                        .scrollable(true)
                                }),
                        )
                    })
                    .child(div().w(FIELD_WIDTH).child(
                        Input::new(&manager.destination).aria_label(if manager.kubernetes {
                            "Kubernetes resource (pod/name, service/name or deployment/name)"
                        } else {
                            "Remote host"
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .w(FIELD_WIDTH)
                            .child(Input::new(&manager.local).aria_label("Local port")),
                    )
                    .child(self.forward_destination_port(manager, cx))
                    .child(
                        smoke::track_button(div(), smoke::ButtonKind::Start, cx).child(
                            Button::new("start-forward")
                                .small()
                                .primary()
                                .label("Start")
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.start_forward(window, cx)
                                })),
                        ),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(if manager.kubernetes {
                        "Use pod/name, service/name, or deployment/name. Binds to 127.0.0.1."
                    } else {
                        "Enter a destination reachable from the SSH host. Binds to 127.0.0.1."
                    }),
            )
            .children(
                manager
                    .error
                    .as_ref()
                    .map(|error| div().text_color(cx.theme().danger).child(error.clone())),
            )
            .child(
                div()
                    .id("forward-list")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .when(manager.rows.is_empty(), |list| {
                        list.child("No managed forwards")
                    })
                    .children(manager.rows.iter().rev().map(|row| {
                        let id = row.id;
                        let status = match &row.status {
                            Status::Starting => "Starting".into(),
                            Status::Active => "Active".into(),
                            Status::Stopping => "Stopping".into(),
                            Status::Stopped => "Stopped".into(),
                            Status::Failed(error) => format!("Failed: {error}"),
                        };
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .py_1()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(format!("127.0.0.1:{} → {}", row.port, row.title)),
                            )
                            .child(div().max_w(px(400.)).child(status))
                            .children(row.stop.as_ref().map(|_| {
                                smoke::track_button(div(), smoke::ButtonKind::Stop(id), cx).child(
                                    Button::new(("stop-forward", id))
                                        .small()
                                        .ghost()
                                        .label("Stop")
                                        .disabled(matches!(row.status, Status::Stopping))
                                        .on_click(cx.listener(move |view, _, _, cx| {
                                            if let Some(row) =
                                                view.forwards.as_mut().and_then(|m| {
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
                            }))
                    })),
            )
            .into_any_element()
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
    local: u16,
    host: String,
    remote: u16,
    stop: &mpsc::Receiver<()>,
    events: &async_channel::Sender<Status>,
) -> anyhow::Result<()> {
    let forward = ssh.start_local_forward(local, host, remote)?;
    drop(ssh);
    let _ = events.send_blocking(Status::Active);
    loop {
        if !forward.is_active() {
            anyhow::bail!("SSH tunnel closed");
        }
        if !matches!(
            stop.recv_timeout(Duration::from_millis(300)),
            Err(RecvTimeoutError::Timeout)
        ) {
            forward.stop();
            while forward.is_active() {
                thread::sleep(Duration::from_millis(10));
            }
            return Ok(());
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
