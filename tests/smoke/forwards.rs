use super::*;
use std::{
    cell::Cell,
    io::Write as _,
    net::{Ipv4Addr, TcpListener, TcpStream},
};

#[derive(Clone, Copy)]
pub(super) enum ButtonKind {
    Start,
    Stop(usize),
}
#[derive(Default)]
struct Probe {
    start: Cell<Option<Point<Pixels>>>,
    stop: Cell<Option<(usize, Point<Pixels>)>>,
}
impl Global for Probe {}

pub(super) fn track_button(element: Div, kind: ButtonKind, cx: &App) -> Div {
    if !cx.has_global::<Probe>() {
        return element;
    }
    element.on_children_prepainted(move |bounds, _, cx| {
        let probe = cx.global::<Probe>();
        if let Some(bounds) = bounds.first() {
            match kind {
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

pub(crate) async fn verify(
    workspace: &Entity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<()> {
    let Some(path) = std::env::var_os("RELAY_FORWARD_SMOKE_FIXTURE") else {
        return Ok(());
    };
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
    for kubernetes in [false, true] {
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?
            .local_addr()?
            .port();
        cx.update(|window, cx| {
            workspace.update(cx, |view, cx| {
                view.toggle_forwards(kubernetes, window, cx);
                let manager = view.forward_manager_mut(kubernetes).unwrap();
                manager.ssh = Some(ssh);
                for (input, value) in [
                    (&manager.local, port.to_string()),
                    (&manager.remote, "8080".into()),
                    (
                        &manager.destination,
                        if kubernetes {
                            "service/fixture"
                        } else {
                            "fixture.invalid"
                        }
                        .into(),
                    ),
                    (&manager.context, "forward-fixture".into()),
                ] {
                    input.update(cx, |input, cx| input.set_value(value, window, cx));
                }
                cx.notify();
            })
        })?;
        let saved = if kubernetes {
            Some(cx.update(|_, cx| {
                workspace.update(cx, |view, _| {
                    std::mem::replace(
                        &mut view.kubectl_executable,
                        fixture.kubectl.to_string_lossy().into_owned(),
                    )
                })
            })?)
        } else {
            None
        };
        crate::workspace_smoke::painted(cx).await?;
        click(cx, ButtonKind::Start)?;
        let id = wait(workspace, cx, kubernetes, false).await?;
        anyhow::ensure!(
            cx.update(|window, cx| {
                let manager = workspace.read(cx).forward_manager(kubernetes).unwrap();
                manager.local.read(cx).value().is_empty()
                    && manager.local.focus_handle(cx).is_focused(window)
                    && manager.remote.read(cx).value() == "8080"
                    && manager.context.read(cx).value() == "forward-fixture"
            })?,
            "Starting a forward did not clear and refocus only the local port"
        );
        let connect = cx.background_executor().spawn(async move {
            let mut wire = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
            wire.set_read_timeout(Some(Duration::from_secs(2)))?;
            wire.write_all(b"ping")?;
            let mut data = [0; 4];
            wire.read_exact(&mut data)?;
            anyhow::ensure!(&data == b"ping", "Fixture response was not forwarded");
            Ok::<_, anyhow::Error>(())
        });
        connect.await?;
        crate::workspace_smoke::painted(cx).await?;
        click(cx, ButtonKind::Stop(id))?;
        wait(workspace, cx, kubernetes, true).await?;
        anyhow::ensure!(
            TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err(),
            "Stopped listener still accepted connections"
        );
        if let Some(saved) = saved {
            cx.update(|_, cx| workspace.update(cx, |view, _| view.kubectl_executable = saved))?;
        }
        println!(
            "GPUI {} forward Start and Stop passed, including loopback traffic",
            if kubernetes { "Kubernetes" } else { "SSH" }
        );
    }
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
    Ok(())
}

fn click(cx: &mut AsyncWindowContext, kind: ButtonKind) -> anyhow::Result<()> {
    cx.update(|window, cx| {
        let probe = cx.global::<Probe>();
        let position = match kind {
            ButtonKind::Start => probe.start.get(),
            ButtonKind::Stop(id) => probe
                .stop
                .get()
                .filter(|(target, _)| *target == id)
                .map(|(_, position)| position),
        }
        .context("Forward button not painted")?;
        for event in [
            PlatformInput::MouseMove(MouseMoveEvent {
                position,
                ..Default::default()
            }),
            PlatformInput::MouseDown(MouseDownEvent {
                position,
                click_count: 1,
                ..Default::default()
            }),
            PlatformInput::MouseUp(MouseUpEvent {
                position,
                click_count: 1,
                ..Default::default()
            }),
        ] {
            window.dispatch_event(event, cx);
        }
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
