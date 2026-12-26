use super::{Connection, DEADLINE, runtime};
use anyhow::{Context, Result, ensure};
use std::{
    collections::{HashMap, hash_map::Entry},
    io,
    net::{Ipv4Addr, Ipv6Addr},
    sync::{Arc, Mutex, Weak},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional},
    net::{TcpListener, TcpStream},
    sync::{Semaphore, watch},
    task::JoinSet,
    time::timeout,
};

#[derive(Default, Clone)]
pub(super) struct RemoteRoutes(Arc<Mutex<HashMap<u16, RemoteRoute>>>);

struct RemoteRoute {
    bind: &'static str,
    host: String,
    target_port: u16,
    ready: bool,
    cancel: watch::Sender<bool>,
}

pub(super) fn remote_target(
    routes: &RemoteRoutes,
    address: &str,
    port: u32,
) -> Option<(String, u16, watch::Receiver<bool>)> {
    let port = u16::try_from(port).ok()?;
    let routes = routes.0.lock().unwrap();
    let route = routes.get(&port)?;
    (route.ready && !*route.cancel.borrow() && (route.bind == "0.0.0.0" || route.bind == address))
        .then(|| {
            (
                route.host.clone(),
                route.target_port,
                route.cancel.subscribe(),
            )
        })
}

pub(super) async fn request_remote(
    connection: &Connection,
    port: u16,
    host: String,
    target_port: u16,
    exposed: bool,
) -> Result<()> {
    ensure!(
        port != 0 && target_port != 0,
        "Remote forward ports must be nonzero"
    );
    ensure!(
        !host.is_empty() && !host.chars().any(|c| c.is_control() || c.is_whitespace()),
        "Enter a destination host"
    );
    ensure!(
        !*connection.cancel.borrow() && !connection.peer.is_closed(),
        "SSH connection is closed"
    );
    let bind = if exposed { "0.0.0.0" } else { "127.0.0.1" };
    {
        let mut routes = connection.remote.0.lock().unwrap();
        let Entry::Vacant(slot) = routes.entry(port) else {
            anyhow::bail!("Remote port {port} is already forwarded by this SSH connection");
        };
        slot.insert(RemoteRoute {
            bind,
            host,
            target_port,
            ready: false,
            cancel: watch::channel(false).0,
        });
    }
    match timeout(
        DEADLINE,
        connection.peer.tcpip_forward(bind, u32::from(port)),
    )
    .await
    {
        Ok(Ok(_)) => {
            if let Some(route) = connection.remote.0.lock().unwrap().get_mut(&port) {
                route.ready = true;
            }
            Ok(())
        }
        Ok(Err(error)) => {
            connection.remote.0.lock().unwrap().remove(&port);
            Err(error).context("SSH server rejected remote forwarding")
        }
        Err(error) => {
            let _ = cancel_remote(connection, port).await;
            Err(error).context("SSH remote forward request timed out")
        }
    }
}

async fn cancel_remote(connection: &Connection, port: u16) -> Result<()> {
    let bind = {
        let routes = connection.remote.0.lock().unwrap();
        let Some(route) = routes.get(&port) else {
            return Ok(());
        };
        route.cancel.send_replace(true);
        route.bind
    };
    let result = timeout(
        DEADLINE,
        connection.peer.cancel_tcpip_forward(bind, u32::from(port)),
    )
    .await;
    connection.remote.0.lock().unwrap().remove(&port);
    result
        .context("SSH remote forward cancellation timed out")?
        .context("SSH server rejected remote forward cancellation")
}

pub struct SshRemoteForward {
    connection: Weak<Connection>,
    port: Option<u16>,
}

impl SshRemoteForward {
    pub(super) fn new(connection: &Arc<Connection>, port: u16) -> Self {
        Self {
            connection: Arc::downgrade(connection),
            port: Some(port),
        }
    }

    pub fn is_active(&self) -> bool {
        self.port.is_some()
            && self.connection.upgrade().is_some_and(|connection| {
                !*connection.cancel.borrow() && !connection.peer.is_closed()
            })
    }

    pub fn stop(mut self) -> Result<()> {
        if let (Some(connection), Some(port)) = (self.connection.upgrade(), self.port.take()) {
            runtime()?.block_on(cancel_remote(&connection, port))?;
        }
        Ok(())
    }
}

impl Drop for SshRemoteForward {
    fn drop(&mut self) {
        if let (Some(connection), Some(port), Ok(runtime)) =
            (self.connection.upgrade(), self.port.take(), runtime())
        {
            runtime.spawn(async move {
                let _ = cancel_remote(&connection, port).await;
            });
        }
    }
}

pub(super) enum Target {
    Fixed(String, u16),
    Socks,
}

pub(super) async fn listen(
    connection: &Connection,
    port: u16,
    target: Target,
    capacity: Arc<Semaphore>,
) -> Result<tokio::task::JoinHandle<()>> {
    ensure!(port != 0, "SSH forward listener port must be nonzero");
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .await
        .with_context(|| format!("Could not bind SSH forward on 127.0.0.1:{port}"))?;
    let mut cancellation = connection.cancel.subscribe();
    ensure!(
        !*cancellation.borrow() && !connection.peer.is_closed(),
        "SSH connection is closed"
    );
    let peer = connection.peer.clone();
    let target = Arc::new(target);
    Ok(tokio::spawn(async move {
        let mut clients = JoinSet::new();
        loop {
            tokio::select! {
                biased;
                _ = cancellation.changed() => break,
                _ = tokio::time::sleep(std::time::Duration::from_millis(500)) => {
                    if peer.is_closed() { break; }
                }
                _ = clients.join_next(), if !clients.is_empty() => {},
                result = listener.accept() => {
                    let Ok((mut socket, origin)) = result else { break };
                    let Ok(permit) = capacity.clone().try_acquire_owned() else { continue };
                    let peer = peer.clone();
                    let target = target.clone();
                    clients.spawn(async move {
                        let _permit = permit;
                        let (host, port) = match &*target {
                            Target::Fixed(host, port) => (host.clone(), *port),
                            Target::Socks => {
                                let Ok(Ok(destination)) = timeout(DEADLINE, socks_destination(&mut socket)).await else { return };
                                destination
                            }
                        };
                        let channel = timeout(DEADLINE, peer.channel_open_direct_tcpip(
                            host, u32::from(port), origin.ip().to_string(), u32::from(origin.port()),
                        )).await;
                        if matches!(&*target, Target::Socks) &&
                            !matches!(timeout(DEADLINE, socks_status(&mut socket, if matches!(&channel, Ok(Ok(_))) { 0 } else { 1 })).await, Ok(Ok(()))) {
                            return;
                        }
                        if let Ok(Ok(channel)) = channel {
                            let _ = copy_bidirectional(&mut socket, &mut channel.into_stream()).await;
                        }
                    });
                }
            }
        }
    }))
}

async fn socks_destination(socket: &mut TcpStream) -> io::Result<(String, u16)> {
    let mut greeting = [0; 2];
    socket.read_exact(&mut greeting).await?;
    if greeting[0] != 5 {
        return Err(io::Error::other("Expected SOCKS5 greeting"));
    }
    let mut methods = vec![0; usize::from(greeting[1])];
    socket.read_exact(&mut methods).await?;
    if !methods.contains(&0) {
        socket.write_all(&[5, 0xff]).await?;
        return Err(io::Error::other(
            "SOCKS5 requires the no-authentication method",
        ));
    }
    socket.write_all(&[5, 0]).await?;
    let mut request = [0; 4];
    socket.read_exact(&mut request).await?;
    let status = match request {
        [5, 1, 0, 1 | 3 | 4] => 0,
        [5, 1, 0, _] => 8,
        [5, _, 0, _] => 7,
        _ => 1,
    };
    if status != 0 {
        socks_status(socket, status).await?;
        return Err(io::Error::other("Unsupported SOCKS5 request"));
    }
    let host = match request[3] {
        1 => {
            let mut bytes = [0; 4];
            socket.read_exact(&mut bytes).await?;
            Ipv4Addr::from(bytes).to_string()
        }
        4 => {
            let mut bytes = [0; 16];
            socket.read_exact(&mut bytes).await?;
            Ipv6Addr::from(bytes).to_string()
        }
        _ => {
            let len = socket.read_u8().await?;
            let mut bytes = vec![0; usize::from(len)];
            socket.read_exact(&mut bytes).await?;
            if bytes.is_empty() || !bytes.iter().all(|byte| byte.is_ascii_graphic()) {
                socks_status(socket, 8).await?;
                return Err(io::Error::other("Invalid SOCKS5 domain"));
            }
            String::from_utf8(bytes).expect("ASCII domain")
        }
    };
    let port = socket.read_u16().await?;
    if port == 0 {
        socks_status(socket, 1).await?;
        return Err(io::Error::other("Invalid SOCKS5 target port"));
    }
    Ok((host, port))
}

async fn socks_status(socket: &mut TcpStream, status: u8) -> io::Result<()> {
    socket.write_all(&[5, status, 0, 1, 0, 0, 0, 0, 0, 0]).await
}
