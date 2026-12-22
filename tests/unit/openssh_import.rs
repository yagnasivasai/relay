use super::*;

#[test]
fn imports_aliases_includes_nested_jumps_and_native_proxy_arguments() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("config");
    let helper = dir.path().join("proxy helper.exe");
    std::fs::write(
        dir.path().join("aliases.conf"),
        format!(
            r#"
Host edge
  HostName edge.example
  ProxyCommand "{}" --remote "%h:%p" --alias %n
Host middle
  HostName middle.example
  ProxyJump edge
Host work
  HostName work.example
  ProxyJump middle,deployer@last.example:2222
  ProxyCommand "{}" overwritten
Host ignored
  ProxyCommand "{}" | shell
Host !ignored *
  User defaults
  UserKnownHostsFile ~/test-known-hosts
"#,
            helper.display(),
            helper.display(),
            helper.display()
        ),
    )?;
    std::fs::write(
        &path,
        "Host *
  PreferredAuthentications password
Include aliases.conf
",
    )?;
    let imported = import(&path, dir.path(), "localuser")?;
    assert_eq!(imported.skipped, 0);
    let mut profile = imported
        .logins
        .iter()
        .find(|profile| profile.name == "work")
        .expect("destination alias")
        .clone();
    profile.resolve_route(imported.logins.iter());
    let Transport::Ssh(ssh) = &profile.transport else {
        panic!("Expected SSH profile");
    };
    let options = ssh.connection_options(&profile.id)?;
    assert_eq!(options.host, "work.example");
    assert_eq!(options.user, "defaults");
    let route = options
        .jump_hosts
        .iter()
        .map(|hop| hop.host.as_str())
        .collect::<Vec<_>>();
    assert_eq!(route, ["edge.example", "middle.example", "last.example"]);
    assert_eq!(options.jump_hosts[2].port, 2222);
    assert_eq!(options.jump_hosts[2].user, "deployer");
    let command = options
        .proxy_command
        .expect("first hop has a native helper");
    assert_eq!(command.program, helper);
    assert_eq!(command.args, ["--remote", "%h:%p", "--alias", "edge"]);
    assert!(
        options
            .jump_hosts
            .iter()
            .all(|hop| hop.proxy_command.is_none())
    );
    Ok(())
}

#[test]
fn match_final_preserves_first_values_and_honors_negation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("config");
    std::fs::write(
        &path,
        r#"
Match final originalhost work host !ignored,name.example localuser operator
  Port 2222
  User overridden
Host work
  HostName name.example
  User deploy
Host ignored
  HostName ignored
Match all
  PreferredAuthentications password
"#,
    )?;
    let imported = import(&path, dir.path(), "operator")?;
    assert_eq!(imported.skipped, 0);
    for profile in imported.logins {
        let Transport::Ssh(ssh) = &profile.transport else {
            panic!("Expected SSH profile");
        };
        let options = ssh.connection_options(&profile.id)?;
        if profile.name == "work" {
            assert_eq!((options.port, options.user.as_str()), (2222, "deploy"));
        } else {
            assert_eq!((options.port, options.user.as_str()), (22, "operator"));
        }
    }
    Ok(())
}

#[test]
fn cyclic_jump_is_rejected_and_shell_text_is_preserved() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("config");
    let helper = dir.path().join("proxy.exe");
    std::fs::write(
        &path,
        format!(
            "Host one
 ProxyJump two
Host two
 ProxyJump one
Host shell
 ProxyCommand \"{}\" \"$VARIABLE\"
",
            helper.display()
        ),
    )?;
    let imported = import(&path, dir.path(), "local")?;
    assert_eq!(imported.skipped, 2);
    let Transport::Ssh(ssh) = &imported.logins[0].transport else {
        panic!("Expected SSH profile");
    };
    assert!(
        ssh.proxy_command
            .as_ref()
            .and_then(|command| command.shell.as_deref())
            .is_some_and(|shell| shell.contains("$VARIABLE"))
    );
    Ok(())
}

#[cfg(windows)]
#[test]
fn imported_multihop_uses_both_windows_jump_servers() -> Result<()> {
    use crate::terminal_core::{Size, ssh::SshConnection};
    use russh::{
        Channel, ChannelOpenFailure, Pty,
        keys::{Algorithm, PrivateKey, PublicKey},
        server::{self, Server},
    };
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use tokio::net::{TcpListener, TcpStream};
    struct Peer {
        identity: PublicKey,
        next: Option<(&'static str, u16)>,
        forwards: Arc<AtomicUsize>,
    }
    impl Server for Peer {
        type Handler = Self;
        fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> Self {
            Self {
                identity: self.identity.clone(),
                next: self.next,
                forwards: self.forwards.clone(),
            }
        }
    }
    impl server::Handler for Peer {
        type Error = anyhow::Error;
        async fn auth_publickey(
            &mut self,
            user: &str,
            key: server::VerifiedPublicKey<'_>,
        ) -> Result<server::Auth> {
            Ok(if user == "fixture" && key.public_key == &self.identity {
                server::Auth::Accept
            } else {
                server::Auth::reject()
            })
        }
        async fn channel_open_direct_tcpip(
            &mut self,
            channel: Channel<server::Msg>,
            host: &str,
            port: u32,
            _: &str,
            _: u32,
            reply: server::ChannelOpenHandle,
            _: &mut server::Session,
        ) -> Result<()> {
            match self.next {
                Some((name, next)) if name == host && u32::from(next) == port => {
                    let mut socket = TcpStream::connect(("127.0.0.1", next)).await?;
                    self.forwards.fetch_add(1, Ordering::SeqCst);
                    reply.accept().await;
                    tokio::spawn(async move {
                        let _ =
                            tokio::io::copy_bidirectional(&mut socket, &mut channel.into_stream())
                                .await;
                    });
                }
                _ => {
                    reply
                        .reject(ChannelOpenFailure::AdministrativelyProhibited)
                        .await
                }
            }
            Ok(())
        }
        async fn channel_open_session(
            &mut self,
            _: Channel<server::Msg>,
            reply: server::ChannelOpenHandle,
            _: &mut server::Session,
        ) -> Result<()> {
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
            _: &[(Pty, u32)],
            session: &mut server::Session,
        ) -> Result<()> {
            session.channel_success(channel)?;
            Ok(())
        }
        async fn shell_request(
            &mut self,
            channel: russh::ChannelId,
            session: &mut server::Session,
        ) -> Result<()> {
            session.channel_success(channel)?;
            session.data(channel, b"IMPORTED-MULTIHOP".to_vec())?;
            Ok(())
        }
    }
    let runtime = tokio::runtime::Runtime::new()?;
    let base = tempfile::tempdir()?;
    let key_path = base.path().join("identity");
    let known_path = base.path().join("known_hosts");
    let cfg_path = base.path().join("config");
    let identity = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)?;
    std::fs::write(
        &key_path,
        identity.to_openssh(Default::default())?.as_bytes(),
    )?;
    let forwards = Arc::new(AtomicUsize::new(0));
    let mut servers = Vec::new();
    let mut ports = BTreeMap::new();
    let mut known_hosts = String::new();
    let mut next = None;
    for (alias, host) in [
        ("work", "work.fixture.invalid"),
        ("inner", "inner.fixture.invalid"),
        ("edge", "127.0.0.1"),
    ] {
        let listener = runtime.block_on(async { TcpListener::bind(("127.0.0.1", 0)).await })?;
        let port = listener.local_addr()?.port();
        let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)?;
        known_hosts.push_str(&format!(
            "[{host}]:{port} {}\n",
            key.public_key().to_openssh()?
        ));
        ports.insert(alias, port);
        let mut peer = Peer {
            identity: identity.public_key().clone(),
            next,
            forwards: forwards.clone(),
        };
        servers.push(runtime.spawn(async move {
            peer.run_on_socket(
                Arc::new(server::Config {
                    keys: vec![key],
                    auth_rejection_time: std::time::Duration::ZERO,
                    ..Default::default()
                }),
                &listener,
            )
            .await
        }));
        next = Some((host, port));
    }
    std::fs::write(&known_path, known_hosts)?;
    std::fs::write(
        &cfg_path,
        format!(
            r#"
Host *
 User fixture
 IdentityFile "{}"
 UserKnownHostsFile "{}"
Host edge
 HostName 127.0.0.1
 Port {}
Host inner
 HostName inner.fixture.invalid
 Port {}
 ProxyJump edge
Host work
 HostName work.fixture.invalid
 Port {}
Match host work.fixture.invalid user fixture
 ProxyJump inner
"#,
            key_path.display(),
            known_path.display(),
            ports["edge"],
            ports["inner"],
            ports["work"]
        ),
    )?;
    let imported = import(&cfg_path, base.path(), "fixture")?;
    assert_eq!(imported.skipped, 0);
    let mut work = imported
        .logins
        .iter()
        .find(|profile| profile.name == "work")
        .expect("work alias")
        .clone();
    work.resolve_route(imported.logins.iter());
    let Transport::Ssh(ssh) = work.transport else {
        panic!("Expected imported SSH profile")
    };
    let options = ssh.connection_options(&work.id)?;
    assert_eq!(options.jump_hosts.len(), 2);
    let connected = SshConnection::connect(options)?;
    let terminal = connected.terminal(Size::checked(80, 24)?, 200)?;
    let mut cells = Vec::new();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if let Some(view) = terminal.try_snapshot(None, &mut cells)? {
            let text = cells
                .iter()
                .take(view.columns)
                .map(|cell| cell.character)
                .collect::<String>();
            if text.starts_with("IMPORTED-MULTIHOP") {
                break;
            }
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Destination shell output missing"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(forwards.load(Ordering::SeqCst), 2);
    connected.disconnect();
    for server in servers {
        server.abort();
    }
    assert!(!ssh.host.is_empty());

    Ok(())
}
