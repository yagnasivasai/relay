use super::*;
use std::{
    cell::Cell,
    io::Write as _,
    net::{Ipv4Addr, TcpListener, TcpStream},
};

#[derive(Clone, Copy)]
pub(super) enum ButtonKind {
    Mode,
    Start,
    Stop(usize),
}
#[derive(Default)]
struct Probe {
    mode: Cell<Option<Point<Pixels>>>,
    start: Cell<Option<Point<Pixels>>>,
    stop: Cell<Option<(usize, Point<Pixels>)>>,
}
impl Global for Probe {}

/// Exercise the normal form and list layout without opening listeners or running kubectl.
pub(crate) async fn check_forward_layout(
    workspace: &Entity<Workspace>,
    kube: bool,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<()> {
    let (stop, _receiver) = mpsc::channel();
    let saved = cx.update(|_, cx| {
        panel_layout::begin(cx);
        workspace.update(cx, |view, cx| {
            let manager = view
                .forward_manager_mut(kube)
                .expect("Forwarding tab is open");
            let fixture = |id, port, status, stop| Row {
                id,
                port,
                title: if kube {
                    format!("fixture / default / service/web-{id}:80")
                } else {
                    format!("127.0.0.1:{port} → web-{id}:80 via fixture")
                },
                local_listener: true,
                status,
                stop,
            };
            // Newest first in the UI: an active row with Stop and a stopped row without it.
            let rows = vec![
                fixture(0, 8080, Status::Stopped, None),
                fixture(1, 8081, Status::Active, Some(stop)),
            ];
            let previous = std::mem::replace(&mut manager.rows, rows);
            cx.notify();
            previous
        })
    })?;
    let result = async {
        panel_layout::verify_responsive(cx, Some(kube)).await?;
        if kube {
            picker::picker_smoke::verify(workspace, cx).await?;
        }
        Ok::<_, anyhow::Error>(())
    }
    .await;
    cx.update(|_, cx| {
        workspace.update(cx, |view, cx| {
            let manager = view
                .forward_manager_mut(kube)
                .expect("Forwarding tab is open");
            manager.rows = saved;
            cx.notify();
        });
    })?;
    result
}

pub(super) fn track_button(element: Div, kind: ButtonKind, cx: &App) -> Div {
    crate::workspace_smoke::track_control(element, 0, cx, move |probe: &Probe, bounds| {
        if let Some(bounds) = bounds {
            match kind {
                ButtonKind::Mode => probe.mode.set(Some(bounds.center())),
                ButtonKind::Start => probe.start.set(Some(bounds.center())),
                ButtonKind::Stop(id) => probe.stop.set(Some((id, bounds.center()))),
            }
        }
    })
}

#[derive(serde::Deserialize)]
struct Fixture {
    port: u16,
    pin: String,
    key: PathBuf,
    kubectl: PathBuf,
}

pub(crate) const FIXTURE_ENV: &str = "RELAY_FORWARD_SMOKE_FIXTURE";

pub(crate) async fn verify(
    path: &std::path::Path,
    workspace: &Entity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<PathBuf> {
    let fixture: Fixture = serde_json::from_slice(&std::fs::read(path)?)?;
    let initial = cx.update(|window, cx| {
        workspace.update(cx, |view, cx| {
            let initial = view.active;
            let mut profile = view.profiles.default_profile().clone();
            profile.id = "forward-smoke".into();
            profile.name = "Loopback SSH fixture".into();
            let mut ssh = crate::profiles::SshProfile::password_login(
                "127.0.0.1".into(),
                "fixture".into(),
                fixture.port,
                fixture.pin,
            );
            ssh.password_prompt = false;
            ssh.identity_file = Some(fixture.key);
            profile.transport = Transport::Ssh(ssh);
            view.open(profile, None, window, cx);
            initial
        })
    })?;
    let deadline = Instant::now() + Duration::from_secs(8);
    let ssh = loop {
        crate::workspace_smoke::painted(cx).await?;
        if let Some(id) = cx.update(|_, cx| {
            workspace
                .read(cx)
                .ssh_targets(cx)
                .into_iter()
                .next()
                .map(|target| target.id)
        })? {
            break id;
        }
        anyhow::ensure!(Instant::now() < deadline, "SSH fixture did not connect");
    };
    cx.update(|_, cx| {
        cx.set_global(Probe::default());
    })?;
    cx.update(|window, cx| {
        workspace.update(cx, |view, cx| view.toggle_forwards(false, window, cx))
    })?;
    for (index, mode) in TunnelMode::ALL.into_iter().enumerate() {
        crate::workspace_smoke::painted(cx).await?;
        click(cx, ButtonKind::Mode)?;
        let mut keys = vec!["down"; index + 1];
        keys.push("enter");
        crate::connections_smoke::press(cx, &keys).await?;
        anyhow::ensure!(
            cx.update(|_, cx| workspace
                .read(cx)
                .forward_manager(false)
                .unwrap()
                .tunnel_mode
                == mode)?,
            "Could not select {} in the SSH tunnels menu",
            mode.label()
        );
        check_forward(workspace, cx, Some(mode), ssh).await?;
        println!("GPUI SSH {} Add tunnel and Stop passed", mode.label());
    }
    let saved = cx.update(|window, cx| {
        workspace.update(cx, |view, cx| {
            view.toggle_forwards(true, window, cx);
            std::mem::replace(
                &mut view.kubectl_executable,
                fixture.kubectl.to_string_lossy().into_owned(),
            )
        })
    })?;
    let kubernetes = check_forward(workspace, cx, None, ssh).await;
    cx.update(|_, cx| workspace.update(cx, |view, _| view.kubectl_executable = saved))?;
    kubernetes?;
    println!("GPUI Kubernetes forward Start and Stop passed, including loopback traffic");
    cx.update(|window, cx| {
        workspace.update(cx, |view, cx| {
            for kube in [true, false] {
                if let Some(index) = view
                    .tabs
                    .iter()
                    .position(|tab| matches!(tab, WorkspaceTab::Forwards(_, kind) if *kind == kube))
                {
                    view.close_tab(index, window, cx);
                }
            }
            let active = view.active;
            if active != initial {
                view.close_tab(active, window, cx);
            }
            view.select_tab(initial, window, cx);
        })
    })?;
    Ok(fixture.kubectl)
}

async fn check_forward(
    workspace: &Entity<Workspace>,
    cx: &mut AsyncWindowContext,
    mode: Option<TunnelMode>,
    ssh: EntityId,
) -> anyhow::Result<()> {
    let kubernetes = mode.is_none();
    let reservation = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = reservation.local_addr()?.port();
    let remote = mode
        .is_some_and(TunnelMode::is_remote)
        .then(|| TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))
        .transpose()?;
    let destination_port = remote
        .as_ref()
        .map(TcpListener::local_addr)
        .transpose()?
        .map_or(8080, |addr| addr.port());
    let destination = if remote.is_some() {
        "127.0.0.1"
    } else if kubernetes {
        "service/fixture"
    } else {
        "fixture.invalid"
    };
    let expected_id = cx.update(|window, cx| {
        workspace.update(cx, |view, cx| {
            let manager = view.forward_manager_mut(kubernetes).unwrap();
            manager.ssh = Some(ssh);
            for (input, value) in [
                (&manager.local, port.to_string()),
                (&manager.remote, destination_port.to_string()),
                (&manager.destination, destination.into()),
                (&manager.context, "forward-fixture".into()),
            ] {
                input.update(cx, |input, cx| input.set_value(value, window, cx));
            }
            cx.notify();
            manager.next_id
        })
    })?;
    crate::workspace_smoke::painted(cx).await?;
    drop(reservation);
    click(cx, ButtonKind::Start)?;
    let id = wait(workspace, cx, kubernetes, false).await?;
    anyhow::ensure!(id == expected_id, "Add tunnel did not start a new forward");
    anyhow::ensure!(
        cx.update(|window, cx| {
            let manager = workspace.read(cx).forward_manager(kubernetes).unwrap();
            manager.local.read(cx).value().is_empty()
                && manager.local.focus_handle(cx).is_focused(window)
                && manager.remote.read(cx).value() == destination_port.to_string().as_str()
                && manager.destination.read(cx).value() == destination
                && manager.context.read(cx).value() == "forward-fixture"
        })?,
        "Starting a forward did not clear and refocus only the listen port"
    );
    cx.background_executor()
        .spawn(async move {
            let address = (Ipv4Addr::LOCALHOST, port);
            // kubectl must keep accepting traffic while a previous connection is idle.
            let _idle_probe = kubernetes
                .then(|| TcpStream::connect(address))
                .transpose()
                .context("Connecting the idle Kubernetes probe")?;
            let mut wire =
                TcpStream::connect(address).context("Connecting to the active forward")?;
            wire.set_read_timeout(Some(Duration::from_secs(3)))?;
            wire.set_write_timeout(Some(Duration::from_secs(3)))?;
            if mode == Some(TunnelMode::Dynamic) {
                wire.write_all(&[5, 1, 0])?;
                let mut method = [0; 2];
                wire.read_exact(&mut method)?;
                anyhow::ensure!(method == [5, 0], "SOCKS5 greeting failed");
                let host = b"fixture.invalid";
                wire.write_all(&[5, 1, 0, 3, host.len() as u8])?;
                wire.write_all(host)?;
                wire.write_all(&8080_u16.to_be_bytes())?;
                let mut reply = [0; 10];
                wire.read_exact(&mut reply)?;
                anyhow::ensure!(
                    reply == [5, 0, 0, 1, 0, 0, 0, 0, 0, 0],
                    "SOCKS5 CONNECT failed"
                );
            }
            wire.write_all(b"ping")
                .context("Sending the forwarding fixture ping")?;
            let mut data = [0; 4];
            if let Some(endpoint) = remote {
                endpoint.set_nonblocking(true)?;
                let deadline = Instant::now() + Duration::from_secs(3);
                let mut local = loop {
                    match endpoint.accept() {
                        Ok((socket, _)) => break socket,
                        Err(error)
                            if error.kind() == io::ErrorKind::WouldBlock
                                && Instant::now() < deadline =>
                        {
                            thread::sleep(Duration::from_millis(10));
                        }
                        Err(error) => {
                            return Err(error)
                                .context("Remote forwarding did not reach the local fixture");
                        }
                    }
                };
                local.set_read_timeout(Some(Duration::from_secs(3)))?;
                local.set_write_timeout(Some(Duration::from_secs(3)))?;
                local.read_exact(&mut data)?;
                anyhow::ensure!(&data == b"ping", "Remote forwarding dropped the request");
                local.write_all(&data)?;
            }
            wire.read_exact(&mut data)
                .context("Waiting for the forwarding fixture echo")?;
            anyhow::ensure!(&data == b"ping", "Fixture response was not forwarded");
            Ok::<_, anyhow::Error>(())
        })
        .await?;
    crate::workspace_smoke::painted(cx).await?;
    click(cx, ButtonKind::Stop(id))?;
    anyhow::ensure!(
        wait(workspace, cx, kubernetes, true).await? == id,
        "Wrong tunnel stopped"
    );
    anyhow::ensure!(
        TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err(),
        "Stopped listener still accepted connections"
    );
    Ok(())
}

fn click(cx: &mut AsyncWindowContext, kind: ButtonKind) -> anyhow::Result<()> {
    cx.update(|window, cx| {
        let probe = cx.global::<Probe>();
        let position = match kind {
            ButtonKind::Mode => probe.mode.get(),
            ButtonKind::Start => probe.start.get(),
            ButtonKind::Stop(id) => probe
                .stop
                .get()
                .filter(|(target, _)| *target == id)
                .map(|(_, position)| position),
        }
        .context("Forward button not painted")?;
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position,
                ..Default::default()
            }),
            cx,
        );
        crate::workspace_smoke::click_at(window, cx, position, 1);
        Ok::<_, anyhow::Error>(())
    })?
}

async fn wait(
    workspace: &Entity<Workspace>,
    cx: &mut AsyncWindowContext,
    kubernetes: bool,
    stopped: bool,
) -> anyhow::Result<usize> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        crate::workspace_smoke::painted(cx).await?;
        if let Some(id) = cx.update(|_, cx| {
            let manager = workspace.read(cx).forward_manager(kubernetes).unwrap();
            if let Some(error) = &manager.error {
                anyhow::bail!("{error}");
            }
            let row = manager
                .rows
                .last()
                .context("Start did not add a forward row")?;
            if let Status::Failed(error) = &row.status {
                anyhow::bail!("{error}");
            }
            Ok::<_, anyhow::Error>(match row.status {
                Status::Active if !stopped => Some(row.id),
                Status::Stopped if stopped => Some(row.id),
                _ => None,
            })
        })?? {
            return Ok(id);
        }
        anyhow::ensure!(Instant::now() < deadline, "Forward state did not change");
    }
}
