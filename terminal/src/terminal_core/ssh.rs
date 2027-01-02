use crate::terminal_core::{InitialScrollback, RemoteResize, Session, Size};
use anyhow::{Context, Result, bail, ensure};
use russh::{
    Channel, ChannelMsg, ChannelOpenFailure, Disconnect, client, keys::PublicKeyOrCertificate,
};
use russh_sftp::client::SftpSession;
#[cfg(test)]
use std::net::Ipv4Addr;
use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::{
    io::copy_bidirectional,
    net::TcpStream,
    runtime::Runtime,
    sync::{OwnedSemaphorePermit, Semaphore, watch},
    time::timeout,
};

mod authentication;
mod command;
pub use command::CommandOutput;
mod ec2;
pub use ec2::Ec2InstanceConnect;
mod forwarding;
pub use forwarding::SshRemoteForward;
mod health;
pub use health::{LinuxHealth, LinuxRates};
mod known_hosts;
mod login_script;
mod outbound;
mod proxy_command;
mod session_forwarding;
mod sftp_delete;
mod sftp_transfer;
pub use sftp_transfer::{
    TransferCancelled, TransferProgress, TransferSnapshot, local_name as sftp_local_name,
};

pub use authentication::{AuthChallenge, HostKeyDecision, SavedPassword};
use known_hosts::HostTrust;
pub use login_script::LoginStep;
pub use outbound::{OutboundProxy, ProxyAuthentication, ProxyKind};
pub use proxy_command::ProxyCommand;
use session_forwarding::SessionForwarding;
pub use session_forwarding::X11Options;

#[cfg(test)]
pub(crate) use tests::loopback_keys;

#[cfg(test)]
#[path = "../../../tests/unit/ssh.rs"]
mod tests;

const DEADLINE: Duration = Duration::from_secs(15);

fn runtime() -> Result<&'static Runtime> {
    static RUNTIME: OnceLock<std::result::Result<Runtime, io::Error>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("relay-ssh")
                .enable_all()
                .build()
        })
        .as_ref()
        .map_err(|error| anyhow::anyhow!("Could not start the SSH runtime: {error}"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Keepalive {
    pub interval_seconds: u64,
    pub max_missed: usize,
}

impl Default for Keepalive {
    fn default() -> Self {
        Self {
            interval_seconds: 30,
            max_missed: 3,
        }
    }
}

pub struct SshOptions {
    pub ec2_instance_connect: Option<Ec2InstanceConnect>,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub jump_hosts: Vec<SshOptions>,
    pub outbound_proxy: Option<OutboundProxy>,
    pub proxy_command: Option<ProxyCommand>,
    pub host_key_sha256: Option<String>,
    pub known_hosts: Option<PathBuf>,
    pub tofu_directory: Option<PathBuf>,
    pub agent: bool,
    pub pageant: bool,
    pub agent_forward: bool,
    pub x11: Option<X11Options>,
    pub reuse_key: Option<String>,
    pub login_script: Vec<LoginStep>,
    pub keyboard_interactive: bool,
    pub socks_ports: Vec<u16>,
    pub identity_file: Option<PathBuf>,
    pub passphrase_env: Option<String>,
    pub password_env: Option<String>,
    pub saved_password: Option<Arc<dyn SavedPassword>>,
    pub saved_key_passphrase: Option<Arc<dyn SavedPassword>>,
    pub local_forwards: Vec<LocalForward>,
    pub remote_forwards: Vec<RemoteForward>,
}

pub struct LocalForward {
    pub listen_port: u16,
    pub target_host: String,
    pub target_port: u16,
}

pub struct RemoteForward {
    pub listen_port: u16,
    pub target_port: u16,
}

struct Handler {
    session_forwarding: Arc<SessionForwarding>,
    trust: HostTrust,
    host_prompts: Option<async_channel::Sender<AuthChallenge>>,
    remote: forwarding::RemoteRoutes,
    cancellation: watch::Receiver<bool>,
    capacity: Arc<Semaphore>,
}

impl Handler {
    fn forwarding_permit(&self, enabled: bool) -> Result<OwnedSemaphorePermit, ChannelOpenFailure> {
        if !self.session_forwarding.active() || !enabled || *self.cancellation.borrow() {
            return Err(ChannelOpenFailure::AdministrativelyProhibited);
        }
        self.capacity
            .clone()
            .try_acquire_owned()
            .map_err(|_| ChannelOpenFailure::ResourceShortage)
    }

    async fn accept_forwarding(
        &self,
        enabled: bool,
        reply: client::ChannelOpenHandle,
    ) -> Option<(OwnedSemaphorePermit, watch::Receiver<bool>)> {
        match self.forwarding_permit(enabled) {
            Ok(permit) => {
                let cancel = self.cancellation.clone();
                reply.accept().await;
                Some((permit, cancel))
            }
            Err(reason) => {
                reply.reject(reason).await;
                None
            }
        }
    }
}

impl client::Handler for Handler {
    type Error = anyhow::Error;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool> {
        self.trust
            .verify_with_prompt(key, self.host_prompts.as_ref())
            .await?;
        Ok(true)
    }

    async fn server_channel_open_agent_forward(
        &mut self,
        channel: Channel<client::Msg>,
        reply: client::ChannelOpenHandle,
        _: &mut client::Session,
    ) -> Result<()> {
        let config = &self.session_forwarding;
        let Some((permit, mut cancel)) = self.accept_forwarding(config.agent, reply).await else {
            return Ok(());
        };
        let pageant = config.pageant;
        tokio::spawn(async move {
            let _permit = permit;
            tokio::select! {
                _ = cancel.changed() => {},
                _ = session_forwarding::proxy_agent(channel.into_stream(), pageant) => {},
            }
        });
        Ok(())
    }

    async fn server_channel_open_x11(
        &mut self,
        channel: Channel<client::Msg>,
        _: &str,
        _: u32,
        reply: client::ChannelOpenHandle,
        _: &mut client::Session,
    ) -> Result<()> {
        let config = self.session_forwarding.clone();
        let Some((permit, mut cancel)) = self.accept_forwarding(config.x11.is_some(), reply).await
        else {
            return Ok(());
        };
        tokio::spawn(async move {
            let _permit = permit;
            if let Some(x11) = &config.x11 {
                tokio::select! {
                    _ = cancel.changed() => {},
                    _ = x11.proxy(channel.into_stream()) => {},
                }
            }
        });
        Ok(())
    }

    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: Channel<client::Msg>,
        address: &str,
        port: u32,
        _: &str,
        _: u32,
        reply: client::ChannelOpenHandle,
        _: &mut client::Session,
    ) -> Result<()> {
        let target = forwarding::remote_target(&self.remote, address, port);
        if *self.cancellation.borrow() {
            reply
                .reject(ChannelOpenFailure::AdministrativelyProhibited)
                .await;
            return Ok(());
        }
        let (Some((host, target, mut tunnel_cancel)), Ok(permit)) =
            (target, self.capacity.clone().try_acquire_owned())
        else {
            reply
                .reject(ChannelOpenFailure::AdministrativelyProhibited)
                .await;
            return Ok(());
        };
        let mut cancellation = self.cancellation.clone();
        tokio::spawn(async move {
            let _permit = permit;
            tokio::select! {
                biased;
                _ = cancellation.changed() => {}
                _ = tunnel_cancel.changed() => {}
                _ = async move {
                    let Ok(Ok(mut socket)) = timeout(DEADLINE, TcpStream::connect((host.as_str(), target))).await else {
                        reply.reject(ChannelOpenFailure::ConnectFailed).await;
                        return;
                    };
                    reply.accept().await;
                    let _ = copy_bidirectional(&mut socket, &mut channel.into_stream()).await;
                } => {}
            }
        });
        Ok(())
    }
}

type PoolEntry = tokio::sync::Mutex<std::sync::Weak<Connection>>;

#[derive(Default)]
struct ConnectionPool {
    slots: HashMap<(String, Keepalive), std::sync::Weak<PoolEntry>>,
    sweep_at: usize,
}

impl ConnectionPool {
    fn slot(&mut self, key: (String, Keepalive)) -> Arc<PoolEntry> {
        if let Some(slot) = self.slots.get(&key).and_then(std::sync::Weak::upgrade) {
            return slot;
        }
        // Reuse hits never scan the pool. Sweep expired slots only when the
        // map grows, amortizing cleanup across new connections.
        if self.slots.len() >= self.sweep_at.max(64) {
            self.slots.retain(|_, slot| slot.strong_count() > 0);
            self.sweep_at = self.slots.len().saturating_mul(2);
        }
        let slot = Arc::new(PoolEntry::default());
        self.slots.insert(key, Arc::downgrade(&slot));
        slot
    }
}

struct Connection {
    login_script: Vec<LoginStep>,
    pool_entry: Option<Arc<PoolEntry>>,
    session_forwarding: Arc<SessionForwarding>,
    authentication_notice: Option<String>,
    jumps: Vec<SshConnection>,
    peer: Arc<client::Handle<Handler>>,
    cancel: watch::Sender<bool>,
    remote: forwarding::RemoteRoutes,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.disconnect();
    }
}

impl Connection {
    fn disconnect(&self) {
        if self.cancel.send_replace(true) {
            return;
        }
        for jump in self.jumps.iter().rev() {
            jump.disconnect();
        }
        let peer = self.peer.clone();
        if let Ok(runtime) = runtime() {
            runtime.spawn(async move {
                let _ = timeout(
                    Duration::from_secs(2),
                    peer.disconnect(Disconnect::ByApplication, "", "en"),
                )
                .await;
            });
        }
    }
}

pub struct SshLocalForward {
    task: tokio::task::JoinHandle<()>,
}

impl SshLocalForward {
    pub fn is_active(&self) -> bool {
        !self.task.is_finished()
    }

    pub fn stop(&self) {
        self.task.abort();
    }
}

impl Drop for SshLocalForward {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Clone)]
pub struct SshConnection(Arc<Connection>);

trait SshStream: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send> SshStream for T {}

pub struct SftpDirectory {
    pub path: String,
    pub entries: Vec<SftpEntry>,
}

pub struct SftpEntry {
    pub name: String,
    pub path: Option<String>,
    pub directory: bool,
    pub symlink: bool,
    pub file: bool,
    pub bytes: u64,
    pub permissions: Option<u32>,
    pub modified: Option<u32>,
}

impl SshConnection {
    async fn connect_or_share(
        options: SshOptions,
        prompts: Option<async_channel::Sender<AuthChallenge>>,
        keepalive: Keepalive,
    ) -> Result<Self> {
        static POOL: OnceLock<std::sync::Mutex<ConnectionPool>> = OnceLock::new();
        let Some(key) = &options.reuse_key else {
            return Self::connect_route(options, prompts, keepalive).await;
        };
        // A shared transport retains its original timers for its full lifetime.
        let key = (key.clone(), keepalive);
        let slot = POOL.get_or_init(Default::default).lock().unwrap().slot(key);
        let mut cached = slot.lock().await;
        if let Some(existing) = cached.upgrade()
            && !existing.peer.is_closed()
            && !*existing.cancel.borrow()
        {
            return Ok(Self(existing));
        }
        let mut connection = Self::connect_route(options, prompts, keepalive).await?;
        Arc::get_mut(&mut connection.0)
            .context("SSH connection published before sharing")?
            .pool_entry = Some(slot.clone());
        *cached = Arc::downgrade(&connection.0);
        Ok(connection)
    }

    pub fn authentication_notice(&self) -> Option<&str> {
        self.0.authentication_notice.as_deref()
    }

    pub fn disconnect(&self) {
        self.0.disconnect();
    }

    /// Synchronous connection helper for loopback fixtures.
    #[cfg(test)]
    pub fn connect(options: SshOptions) -> Result<Self> {
        runtime()?.block_on(Self::connect_with_prompts(options, None))
    }

    #[cfg(test)]
    pub async fn connect_with_prompts(
        options: SshOptions,
        prompts: Option<async_channel::Sender<AuthChallenge>>,
    ) -> Result<Self> {
        Self::connect_with_keepalive(options, prompts, Keepalive::default()).await
    }

    pub async fn connect_with_keepalive(
        options: SshOptions,
        prompts: Option<async_channel::Sender<AuthChallenge>>,
        keepalive: Keepalive,
    ) -> Result<Self> {
        ensure!(!options.user.trim().is_empty(), "Set an SSH username");
        ensure!(
            keepalive.interval_seconds <= 3600 && (1..=10).contains(&keepalive.max_missed),
            "Invalid SSH keep-alive settings"
        );
        let (result, receiver) = async_channel::bounded(1);
        runtime()?.spawn(async move {
            tokio::select! {
                _ = result.closed() => {},
                outcome = async {
                    Self::connect_or_share(options, prompts, keepalive).await
                } => {
                    let _ = result.try_send(outcome);
                }
            }
        });
        receiver
            .recv()
            .await
            .context("SSH connection worker stopped")?
    }

    async fn connect_route(
        mut options: SshOptions,
        prompts: Option<async_channel::Sender<AuthChallenge>>,
        keepalive: Keepalive,
    ) -> Result<Self> {
        ensure!(
            options.jump_hosts.len() <= 8,
            "At most eight SSH jump hosts are supported"
        );
        let route = std::mem::take(&mut options.jump_hosts);
        let proxy = options.outbound_proxy.take();
        let command = options.proxy_command.take();
        ensure!(
            proxy.is_none() || command.is_none(),
            "Choose an outbound proxy or ProxyCommand"
        );
        if let Some(command) = &command {
            command.validate()?;
        }
        let mut hops = Vec::<SshConnection>::with_capacity(route.len());
        for (index, mut hop) in route.into_iter().enumerate() {
            ensure!(
                hop.jump_hosts.is_empty()
                    && hop.outbound_proxy.is_none()
                    && hop.proxy_command.is_none(),
                "Set the proxy and ordered SSH jump list on the destination profile"
            );
            hop.socks_ports.clear();
            hop.agent_forward = false;
            hop.x11 = None;
            hop.login_script.clear();
            hop.local_forwards.clear();
            hop.remote_forwards.clear();
            let peer = Self::open_hop(
                hop,
                hops.last(),
                proxy.as_ref(),
                command.as_ref(),
                prompts.clone(),
                Vec::new(),
                keepalive,
            )
            .await
            .with_context(|| format!("SSH jump host {}", index + 1))?;
            hops.push(peer);
        }
        let prior = hops.last().cloned();
        Self::open_hop(
            options,
            prior.as_ref(),
            proxy.as_ref(),
            command.as_ref(),
            prompts,
            hops,
            keepalive,
        )
        .await
    }

    async fn open_hop(
        options: SshOptions,
        prior: Option<&SshConnection>,
        proxy: Option<&OutboundProxy>,
        command: Option<&ProxyCommand>,
        prompts: Option<async_channel::Sender<AuthChallenge>>,
        jumps: Vec<SshConnection>,
        keepalive: Keepalive,
    ) -> Result<Self> {
        ensure!(
            options.port > 0 && !options.user.trim().is_empty(),
            "Set SSH port and username"
        );
        let trust = tokio::task::block_in_place(|| HostTrust::load(&options))?;
        let stream: Box<dyn SshStream> = timeout(DEADLINE, async {
            if let Some(prior) = prior {
                let channel = prior
                    .0
                    .peer
                    .channel_open_direct_tcpip(
                        &options.host,
                        u32::from(options.port),
                        "127.0.0.1",
                        0,
                    )
                    .await
                    .context("Opening tunnel from SSH jump host")?;
                Ok::<Box<dyn SshStream>, anyhow::Error>(Box::new(channel.into_stream()))
            } else if let Some(command) = command {
                Ok::<Box<dyn SshStream>, anyhow::Error>(Box::new(command.spawn(
                    &options.host,
                    options.port,
                    &options.user,
                )?))
            } else {
                Ok::<Box<dyn SshStream>, anyhow::Error>(Box::new(
                    outbound::dial(proxy, &options.host, options.port).await?,
                ))
            }
        })
        .await
        .with_context(|| {
            let route = if prior.is_some() {
                "through the SSH jump host"
            } else if proxy.is_some() {
                "through the outbound proxy"
            } else if command.is_some() {
                "through ProxyCommand"
            } else {
                "over TCP"
            };
            format!(
                "Could not reach SSH at {}:{} {route} before authentication",
                options.host, options.port
            )
        })??;
        let (cancel, cancellation) = watch::channel(false);
        let remote = forwarding::RemoteRoutes::default();
        let capacity = Arc::new(Semaphore::new(64));
        let session_forwarding = SessionForwarding::new(&options)?;
        // SSH global requests probe the encrypted transport without writing to the shell.
        let mut config = client::Config {
            keepalive_interval: (keepalive.interval_seconds != 0)
                .then(|| Duration::from_secs(keepalive.interval_seconds)),
            keepalive_max: keepalive.max_missed,
            ..Default::default()
        };
        if trust.has_authorities() {
            config.preferred.host_key_certificates = config.preferred.key.clone();
        }
        let handshake_deadline = if trust.may_prompt() && prompts.is_some() {
            DEADLINE + Duration::from_secs(120)
        } else {
            DEADLINE
        };
        let mut peer = timeout(
            handshake_deadline,
            client::connect_stream(
                Arc::new(config),
                stream,
                Handler {
                    session_forwarding: session_forwarding.clone(),
                    trust,
                    host_prompts: prompts.clone(),
                    remote: remote.clone(),
                    cancellation,
                    capacity: capacity.clone(),
                },
            ),
        )
        .await
        .context("SSH handshake timed out")?
        .context("SSH handshake failed")?;
        let authentication_notice = authentication::authenticate(&mut peer, &options, prompts)
            .await?
            .or_else(|| {
                jumps
                    .iter()
                    .find_map(|jump| jump.authentication_notice().map(str::to_owned))
            });
        let connection = Self(Arc::new(Connection {
            authentication_notice,
            login_script: options.login_script,
            pool_entry: None,
            session_forwarding,
            jumps,
            peer: Arc::new(peer),
            cancel,
            remote,
        }));
        for forward in options.remote_forwards {
            forwarding::request_remote(
                &connection.0,
                forward.listen_port,
                "127.0.0.1".into(),
                forward.target_port,
                false,
            )
            .await?;
        }
        for forward in options.local_forwards {
            ensure!(
                forward.listen_port > 0
                    && forward.target_port > 0
                    && !forward.target_host.trim().is_empty(),
                "Local forward requires a listener and target"
            );
            forwarding::listen(
                &connection.0,
                forward.listen_port,
                forwarding::Target::Fixed(forward.target_host, forward.target_port),
                capacity.clone(),
            )
            .await?;
        }
        for port in options.socks_ports {
            forwarding::listen(
                &connection.0,
                port,
                forwarding::Target::Socks,
                capacity.clone(),
            )
            .await?;
        }
        Ok(connection)
    }

    /// Owns a loopback listener and its clients until the handle is stopped or dropped.
    pub fn start_local_forward(
        &self,
        port: u16,
        host: String,
        target_port: u16,
    ) -> Result<SshLocalForward> {
        ensure!(
            !host.is_empty()
                && !host.chars().any(|c| c.is_control() || c.is_whitespace())
                && target_port != 0,
            "Enter a remote hostname and nonzero port"
        );
        let task = runtime()?.block_on(forwarding::listen(
            &self.0,
            port,
            forwarding::Target::Fixed(host, target_port),
            Arc::new(Semaphore::new(32)),
        ))?;
        Ok(SshLocalForward { task })
    }

    #[cfg(test)]
    pub fn terminal(&self, size: Size, history: u32) -> Result<Session> {
        self.open_shell(size, history, None, false)
            .map(|(session, _)| session)
    }

    pub fn start_dynamic_forward(&self, port: u16) -> Result<SshLocalForward> {
        let task = runtime()?.block_on(forwarding::listen(
            &self.0,
            port,
            forwarding::Target::Socks,
            Arc::new(Semaphore::new(32)),
        ))?;
        Ok(SshLocalForward { task })
    }

    pub fn start_remote_forward(
        &self,
        port: u16,
        host: String,
        target_port: u16,
        exposed: bool,
    ) -> Result<SshRemoteForward> {
        runtime()?.block_on(forwarding::request_remote(
            &self.0,
            port,
            host,
            target_port,
            exposed,
        ))?;
        Ok(SshRemoteForward::new(&self.0, port))
    }

    /// True when the transport closed without a local disconnect request.
    pub fn transport_lost(&self) -> bool {
        self.0.peer.is_closed() && !*self.0.cancel.borrow()
    }

    pub fn open_shell(
        &self,
        size: Size,
        history: u32,
        transcript: Option<std::fs::File>,
        automatic: bool,
    ) -> Result<(Session, Arc<std::sync::atomic::AtomicBool>)> {
        self.open_shell_at(size, history.into(), transcript, automatic, None)
    }

    pub fn open_shell_at(
        &self,
        size: Size,
        scrollback: InitialScrollback<'_>,
        transcript: Option<std::fs::File>,
        automatic: bool,
        directory: Option<&str>,
    ) -> Result<(Session, Arc<std::sync::atomic::AtomicBool>)> {
        let start_command = directory
            .filter(|_| !automatic && self.0.login_script.is_empty())
            .and_then(shell_directory_command);
        // A login script can have side effects. Only run it on explicit opens.
        let mut script = login_script::compile(if automatic { &[] } else { &self.0.login_script })?;
        let runtime = runtime()?;
        let channel = runtime.block_on(async {
            timeout(DEADLINE, async {
                let mut channel = self.0.peer.channel_open_session().await?;
                channel
                    .request_pty(
                        true,
                        "xterm-256color",
                        u32::from(size.columns),
                        u32::from(size.rows),
                        0,
                        0,
                        &[],
                    )
                    .await?;
                confirmed(&mut channel, "PTY").await?;
                let forwarding = &self.0.session_forwarding;
                forwarding
                    .requested
                    .store(true, std::sync::atomic::Ordering::Release);
                let requested = async {
                    if forwarding.agent {
                        channel.agent_forward(true).await?;
                        confirmed(&mut channel, "agent forwarding").await?;
                    }
                    if let Some(x11) = &forwarding.x11 {
                        channel
                            .request_x11(
                                true,
                                false,
                                "MIT-MAGIC-COOKIE-1",
                                x11.remote_cookie(),
                                x11.screen,
                            )
                            .await?;
                        confirmed(&mut channel, "X11 forwarding").await?;
                    }
                    Ok::<_, anyhow::Error>(())
                }
                .await;
                if let Err(error) = requested {
                    forwarding
                        .requested
                        .store(false, std::sync::atomic::Ordering::Release);
                    return Err(error);
                }
                if let Some(command) = start_command {
                    channel.exec(true, command).await?;
                    if confirmed(&mut channel, "starting directory").await.is_ok() {
                        return Ok(channel);
                    }
                }
                channel.request_shell(true).await?;
                confirmed(&mut channel, "shell").await?;
                Ok::<_, anyhow::Error>(channel)
            })
            .await?
        })?;
        let (mut read, write) = channel.split();
        let shell_ended = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ended = shell_ended.clone();
        let (geometry, mut sizes) = watch::channel(size);
        let (stop, mut stopped) = watch::channel(false);
        let remote_resize: RemoteResize = Box::new(move |size| {
            geometry
                .send(size)
                .map_err(|_| io::ErrorKind::BrokenPipe.into())
        });
        let keep_alive = self.clone();
        let (session, input, output) = Session::start_async(
            runtime,
            size,
            scrollback,
            transcript,
            remote_resize,
            Box::new(move || {
                stop.send_replace(true);
                drop(keep_alive);
            }),
        );
        runtime.spawn(async move {
            tokio::select! {
                _ = stopped.changed() => {}
                _ = async {
                    for command in script.feed(&[]) {
                        if write.data_bytes(command).await.is_err() { return; }
                    }
                    while let Some(event) = read.wait().await {
                        match event {
                            ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => {
                                let commands = script.feed(&data);
                                if output.send(data).await.is_err() { break }
                                for command in commands {
                                    if write.data_bytes(command).await.is_err() { return; }
                                }
                            }
                            ChannelMsg::ExitStatus { .. } | ChannelMsg::ExitSignal { .. } => {
                                ended.store(true, std::sync::atomic::Ordering::Release);
                            }
                            ChannelMsg::Eof | ChannelMsg::Close => {
                                ended.store(true, std::sync::atomic::Ordering::Release);
                                break;
                            }
                            _ => {}
                        }
                    }
                } => {}
                _ = async {
                    loop {
                        tokio::select! {
                            Ok(()) = sizes.changed() => {
                                let size = *sizes.borrow_and_update();
                                if write.window_change(u32::from(size.columns), u32::from(size.rows), 0, 0).await.is_err() { break }
                            }
                            text = input.recv() => {
                                let Ok(text) = text else { break };
                                if write.data_bytes(text.into_bytes()).await.is_err() { break }
                            }
                        }
                    }
                } => {}
            }
            input.close();
            output.close();
            let _ = timeout(Duration::from_secs(2), write.close()).await;
        });
        Ok((session, shell_ended))
    }

    pub fn list_directory(&self, path: String) -> Result<SftpDirectory> {
        runtime()?.block_on(async {
            timeout(DEADLINE, async {
                let sftp = self.sftp().await?;
                let canonical = sftp.canonicalize(path).await?;
                let path = String::from_utf8(canonical.as_bytes().to_vec())
                    .context("SFTP directory path is not UTF-8")?;
                let mut entries = sftp
                    .read_dir(canonical)
                    .await?
                    .map(|entry| {
                        let metadata = entry.metadata();
                        let filename = entry.file_name();
                        let safe_basename = !matches!(filename.as_bytes(), b"" | b"." | b"..")
                            && !filename
                                .as_bytes()
                                .iter()
                                .any(|byte| matches!(byte, b'/' | 0));
                        SftpEntry {
                            name: filename,
                            path: safe_basename
                                .then(|| String::from_utf8(entry.path().as_bytes().to_vec()).ok())
                                .flatten(),
                            directory: metadata.is_dir(),
                            symlink: metadata.is_symlink(),
                            file: metadata.file_type().is_file(),
                            bytes: metadata.len(),
                            permissions: metadata.permissions,
                            modified: metadata.mtime,
                        }
                    })
                    .collect::<Vec<_>>();
                entries.sort_by(|a, b| {
                    b.directory
                        .cmp(&a.directory)
                        .then_with(|| a.name.cmp(&b.name))
                });
                sftp.close().await?;
                Ok(SftpDirectory { path, entries })
            })
            .await
            .context("SFTP directory request timed out")?
        })
    }

    pub fn rename_entry(&self, parent: &str, old: &str, new: &str) -> Result<()> {
        let source = remote_child(parent, old)?;
        let target = remote_child(parent, new)?;
        ensure!(source != target, "Enter a different SFTP entry name");
        runtime()?.block_on(async {
            timeout(DEADLINE, async {
                let sftp = self.sftp().await?;
                // SFTP v3 RENAME is the non-replacing operation. Do not use
                // the POSIX rename extension, which can overwrite a target.
                sftp.rename(source, target)
                    .await
                    .context("Renaming SFTP entry")?;
                let _ = sftp.close().await;
                Ok(())
            })
            .await
            .context("SFTP rename timed out")?
        })
    }

    pub fn delete_entry(&self, parent: &str, name: &str) -> Result<()> {
        let path = remote_child(parent, name)?;
        runtime()?.block_on(async {
            timeout(DEADLINE, async {
                let sftp = self.sftp().await?;
                let metadata = sftp
                    .symlink_metadata(&path)
                    .await
                    .context("Reading SFTP entry type")?;
                if metadata.is_dir() && !metadata.is_symlink() {
                    sftp.remove_dir(path)
                        .await
                        .context("Removing empty SFTP directory")?;
                } else {
                    sftp.remove_file(path)
                        .await
                        .context("Removing SFTP entry")?;
                }
                let _ = sftp.close().await;
                Ok(())
            })
            .await
            .context("SFTP deletion timed out")?
        })
    }

    pub fn delete_directory_tree(&self, parent: &str, name: &str) -> Result<usize> {
        remote_child(parent, name)?;
        runtime()?.block_on(async {
            let sftp = timeout(DEADLINE, self.sftp()).await??;
            let result = timeout(
                Duration::from_secs(180),
                sftp_delete::delete_tree(&sftp, parent, name),
            )
            .await
            .context("Recursive SFTP deletion timed out. Some entries may have been deleted")?;
            let _ = timeout(Duration::from_secs(2), sftp.close()).await;
            result
        })
    }

    pub fn create_directory(&self, parent: &str, name: &str) -> Result<()> {
        let path = remote_child(parent, name)?;
        runtime()?.block_on(async {
            timeout(DEADLINE, async {
                let sftp = self.sftp().await?;
                sftp.create_dir(path)
                    .await
                    .context("Creating SFTP folder")?;
                let _ = sftp.close().await;
                Ok(())
            })
            .await
            .context("SFTP folder creation timed out")?
        })
    }

    async fn sftp(&self) -> Result<SftpSession> {
        let mut channel = self.0.peer.channel_open_session().await?;
        channel.request_subsystem(true, "sftp").await?;
        confirmed(&mut channel, "SFTP subsystem").await?;
        Ok(SftpSession::new(channel.into_stream()).await?)
    }

    async fn with_transfer_session(
        &self,
        progress: &TransferProgress,
        transfer: impl AsyncFnOnce(&SftpSession) -> Result<u64>,
    ) -> Result<u64> {
        let session = progress
            .interruptible(async { timeout(DEADLINE, self.sftp()).await? })
            .await?;
        let result = transfer(&session).await;
        let _ = timeout(Duration::from_secs(2), session.close()).await;
        result
    }

    pub fn download_directory_with_progress(
        &self,
        parent: &str,
        name: &str,
        local: &Path,
        progress: &TransferProgress,
    ) -> Result<u64> {
        runtime()?.block_on(async {
            self.with_transfer_session(progress, async |session| {
                sftp_transfer::download_tree(session, parent, name, local, progress).await
            })
            .await
        })
    }

    pub fn upload_directory_with_progress(
        &self,
        source: &Path,
        directory: &str,
        progress: &TransferProgress,
    ) -> Result<u64> {
        runtime()?.block_on(async {
            self.with_transfer_session(progress, async |session| {
                let directory = transfer_directory(session, directory, progress).await?;
                sftp_transfer::upload_tree(session, source, &directory, progress).await
            })
            .await
        })
    }

    pub fn download_with_progress(
        &self,
        remote: String,
        destination: PathBuf,
        progress: &TransferProgress,
    ) -> Result<u64> {
        runtime()?.block_on(async {
            self.with_transfer_session(progress, async |sftp| {
                let size = progress
                    .interruptible(async {
                        Ok(sftp
                            .metadata(&remote)
                            .await
                            .ok()
                            .and_then(|metadata| metadata.size))
                    })
                    .await?;
                sftp_transfer::download_file(
                    sftp,
                    &remote,
                    size,
                    &destination,
                    &mut vec![0; sftp_transfer::COPY_BUFFER_SIZE],
                    progress,
                )
                .await
            })
            .await
        })
    }

    pub fn upload_with_progress(
        &self,
        source: &Path,
        directory: &str,
        progress: &TransferProgress,
    ) -> Result<u64> {
        let file_name = source
            .file_name()
            .and_then(|name| name.to_str())
            .context("SFTP upload requires a UTF-8 file name")?;
        runtime()?.block_on(async {
            progress.check_cancelled()?;
            let source = tokio::fs::File::open(source).await?;
            self.with_transfer_session(progress, async |sftp| {
                let directory = transfer_directory(sftp, directory, progress).await?;
                let remote = remote_child(&directory, file_name)?;
                sftp_transfer::upload_file(
                    sftp,
                    &directory,
                    &remote,
                    source,
                    &mut vec![0; sftp_transfer::COPY_BUFFER_SIZE],
                    progress,
                )
                .await
            })
            .await
        })
    }
}

async fn transfer_directory(
    session: &SftpSession,
    directory: &str,
    progress: &TransferProgress,
) -> Result<String> {
    progress
        .interruptible(async {
            let path = session.canonicalize(directory).await?;
            Ok(std::str::from_utf8(path.as_bytes())?.to_owned())
        })
        .await
}

#[cfg(windows)]
pub(crate) fn is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

fn remote_child(parent: &str, name: &str) -> Result<String> {
    ensure!(
        !parent.is_empty()
            && !parent.contains('\0')
            && !name.trim().is_empty()
            && !matches!(name, "." | "..")
            && !name.contains(['/', '\\'])
            && !name.chars().any(char::is_control),
        "Enter a single SFTP entry name"
    );
    Ok(format!("{}/{}", parent.trim_end_matches('/'), name))
}

pub fn is_posix_working_directory(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.first() == Some(&b'/')
        && bytes.len() <= 4096
        && !bytes.iter().any(u8::is_ascii_control)
        && !matches!(bytes, [b'/', drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
}

fn shell_directory_command(directory: &str) -> Option<String> {
    use std::fmt::Write as _;

    if !is_posix_working_directory(directory) {
        return None;
    }
    // Only octal escapes go through the remote command interpreter. The decoded path
    // is passed as one quoted argument to cd, including when it contains shell syntax.
    let mut command = String::from(
        r#"exec /bin/sh -c 'cd "$(printf %b "$1")"; exec "${SHELL:-/bin/sh}" -l' relay '"#,
    );
    for byte in directory.bytes() {
        write!(command, "\\0{byte:03o}").expect("writing to a String cannot fail");
    }
    command.push('\'');
    Some(command)
}

async fn confirmed(channel: &mut Channel<client::Msg>, request: &str) -> Result<()> {
    loop {
        match channel.wait().await {
            Some(ChannelMsg::Success) => return Ok(()),
            Some(ChannelMsg::Failure | ChannelMsg::Close | ChannelMsg::Eof) | None => {
                bail!("SSH server refused {request}");
            }
            Some(_) => continue,
        }
    }
}
