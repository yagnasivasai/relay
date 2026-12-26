use super::{TunnelMode, kube_command, parse_port, read_kube_output};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

#[test]
fn kubectl_forward_args_preserve_context_and_only_bind_loopback() {
    let command = kube_command(
        "kubectl",
        None,
        "cluster with spaces",
        "default",
        "service/api",
        8080,
        80,
    )
    .unwrap();
    let args = command
        .get_args()
        .map(|arg| arg.to_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        args,
        [
            "--context=cluster with spaces",
            "--namespace=default",
            "port-forward",
            "--address=127.0.0.1",
            "--pod-running-timeout=20s",
            "service/api",
            "8080:80"
        ]
    );
    assert!(
        kube_command(
            "kubectl",
            None,
            "cluster",
            "default",
            "--address=0.0.0.0",
            8080,
            80
        )
        .is_err()
    );
    assert!(parse_port("0").is_err());
    assert!(parse_port("65536").is_err());
}

#[test]
fn only_the_matching_listener_marks_a_forward_active() {
    let ready = AtomicBool::new(false);
    let detail = Mutex::new(String::new());
    read_kube_output(
        "Forwarding from 127.0.0.1:8081 -> 80\nerror: address unavailable\n".as_bytes(),
        8080,
        &ready,
        &detail,
    );
    assert!(!ready.load(Ordering::Acquire));
    assert_eq!(*detail.lock().unwrap(), "error: address unavailable");
    read_kube_output(
        "Forwarding from 127.0.0.1:8080 -> 80\nHandling connection for 8080\n".as_bytes(),
        8080,
        &ready,
        &detail,
    );
    assert!(ready.load(Ordering::Acquire));
}
#[test]
fn process_fixture_transitions_to_active_and_stops() -> anyhow::Result<()> {
    use super::{Status, run_kube};
    use std::{
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };
    let mut command = crate::kubernetes::command("powershell.exe", None);
    command.args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        "[Console]::WriteLine('Forwarding from 127.0.0.1:8080 -> 80'); Start-Sleep -Seconds 60",
    ]);
    let (stop, controller) = mpsc::channel();
    let (sender, updates) = async_channel::bounded(2);
    let worker = thread::spawn(move || run_kube(command, 8080, &controller, &sender));
    let deadline = Instant::now() + Duration::from_secs(10);
    let active = loop {
        match updates.try_recv() {
            Ok(status) => break matches!(status, Status::Active),
            Err(async_channel::TryRecvError::Closed) => break false,
            Err(async_channel::TryRecvError::Empty) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(25))
            }
            Err(async_channel::TryRecvError::Empty) => break false,
        }
    };
    let _ = stop.send(());
    worker.join().expect("kubectl fixture worker")?;
    assert!(active);
    Ok(())
}

struct DesktopSshFixture {
    identity: russh::keys::PublicKey,
    remote: std::collections::HashMap<(String, u32), tokio::task::JoinHandle<()>>,
}

impl Drop for DesktopSshFixture {
    fn drop(&mut self) {
        for listener in self.remote.values() {
            listener.abort();
        }
    }
}

impl russh::server::Handler for DesktopSshFixture {
    type Error = anyhow::Error;

    async fn auth_publickey(
        &mut self,
        user: &str,
        key: russh::server::VerifiedPublicKey<'_>,
    ) -> Result<russh::server::Auth, Self::Error> {
        Ok(if user == "fixture" && key.public_key == &self.identity {
            russh::server::Auth::Accept
        } else {
            russh::server::Auth::reject()
        })
    }

    async fn channel_open_session(
        &mut self,
        _: russh::Channel<russh::server::Msg>,
        reply: russh::server::ChannelOpenHandle,
        _: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: russh::ChannelId,
        _: &str,
        _: u32,
        _: u32,
        _: u32,
        _: u32,
        _: &[(russh::Pty, u32)],
        session: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: russh::ChannelId,
        session: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        Ok(())
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: russh::Channel<russh::server::Msg>,
        host: &str,
        port: u32,
        _: &str,
        _: u32,
        reply: russh::server::ChannelOpenHandle,
        _: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        anyhow::ensure!(host == "fixture.invalid" && port == 8080);
        reply.accept().await;
        tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let mut stream = channel.into_stream();
            let mut buf = [0; 4];
            if stream.read_exact(&mut buf).await.is_ok() {
                let _ = stream.write_all(&buf).await;
            }
        });
        Ok(())
    }

    async fn tcpip_forward(
        &mut self,
        address: &str,
        port: &mut u32,
        session: &mut russh::server::Session,
    ) -> Result<bool, Self::Error> {
        if !matches!(address, "127.0.0.1" | "0.0.0.0") || *port == 0 {
            return Ok(false);
        }
        let listen_port = u16::try_from(*port)?;
        let key = (address.to_owned(), *port);
        if self.remote.contains_key(&key) {
            return Ok(false);
        }
        // A network-mode request still uses a loopback TCP listener in this fixture.
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", listen_port)).await?;
        let handle = session.handle();
        let address = address.to_owned();
        let port = *port;
        self.remote.insert(
            key,
            tokio::spawn(async move {
                while let Ok((mut socket, origin)) = listener.accept().await {
                    let Ok(channel) = handle
                        .channel_open_forwarded_tcpip(
                            address.as_str(),
                            port,
                            origin.ip().to_string(),
                            u32::from(origin.port()),
                        )
                        .await
                    else {
                        continue;
                    };
                    let _ = tokio::io::copy_bidirectional(&mut socket, &mut channel.into_stream())
                        .await;
                }
            }),
        );
        Ok(true)
    }

    async fn cancel_tcpip_forward(
        &mut self,
        address: &str,
        port: u32,
        _: &mut russh::server::Session,
    ) -> Result<bool, Self::Error> {
        let Some(listener) = self.remote.remove(&(address.to_owned(), port)) else {
            return Ok(false);
        };
        listener.abort();
        let _ = listener.await;
        Ok(true)
    }
}

#[test]
#[ignore = "requires the built Windows release and an interactive desktop"]
fn windows_forward_manager_buttons() -> anyhow::Result<()> {
    use russh::keys::{Algorithm, HashAlg, PrivateKey};
    use std::{path::Path, process::Command, sync::Arc};
    let app = Path::new(env!("CARGO_MANIFEST_DIR"));
    let exe = match std::env::var_os("RELAY_FORWARD_SMOKE_EXE") {
        Some(path) => std::path::PathBuf::from(path),
        None => app.join("../target/release/relay.exe"),
    }
    .canonicalize()?;
    let fixture = tempfile::tempdir()?;
    let stub = fixture.path().join("kubectl-fixture.exe");
    anyhow::ensure!(
        Command::new("rustc")
            .arg(app.join("../tests/integration/forward_kubectl_fixture.rs"))
            .arg("-o")
            .arg(&stub)
            .status()?
            .success(),
        "Could not compile kubectl fixture"
    );
    let host = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)?;
    let identity = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)?;
    let key = fixture.path().join("identity");
    std::fs::write(&key, identity.to_openssh(Default::default())?.as_bytes())?;
    let pin = host.public_key().fingerprint(HashAlg::Sha256).to_string();
    let runtime = tokio::runtime::Runtime::new()?;
    let listener =
        runtime.block_on(async { tokio::net::TcpListener::bind("127.0.0.1:0").await })?;
    let port = listener.local_addr()?.port();
    runtime.spawn(async move {
        let config = Arc::new(russh::server::Config {
            keys: vec![host],
            ..Default::default()
        });
        while let Ok((socket, _)) = listener.accept().await {
            let config = config.clone();
            let handler = DesktopSshFixture {
                identity: identity.public_key().clone(),
                remote: Default::default(),
            };
            tokio::spawn(async move {
                if let Ok(session) = russh::server::run_stream(config, socket, handler).await {
                    let _ = session.await;
                }
            });
        }
    });
    let path = fixture.path().join("forward-fixture.json");
    std::fs::write(
        &path,
        serde_json::to_vec(&serde_json::json!({"port":port,"pin":pin,"key":key,"kubectl":stub}))?,
    )?;
    let output = Command::new(exe)
        .env("RELAY_FORWARD_SMOKE_FIXTURE", &path)
        .arg("--workspace-smoke")
        .output()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    println!("{stdout}{stderr}");
    anyhow::ensure!(
        output.status.success()
            && TunnelMode::ALL.into_iter().all(|mode| {
                stdout.contains(&format!(
                    "GPUI SSH {} Add tunnel and Stop passed",
                    mode.label()
                ))
            })
            && stdout.contains("GPUI Kubernetes forward Start and Stop passed")
            && stdout.contains("GPUI workspace smoke completed"),
        "Actual Relay forward checks failed"
    );
    Ok(())
}
