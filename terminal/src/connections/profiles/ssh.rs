//! SSH profile schema and transport options.

use super::proxy::{ProxyProfile, ProxyType};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

fn default_port() -> u16 {
    22
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SshProfile {
    #[serde(default)]
    pub ec2_key_pair: bool,
    #[serde(default)]
    pub trust_on_first_use: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ec2_instance_connect: Option<crate::terminal_core::ssh::Ec2InstanceConnect>,
    pub host: String,
    pub user: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub jump_hosts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jump_login: Option<JumpLogin>,
    pub outbound_proxy: Option<ProxyProfile>,
    pub proxy_command: Option<crate::terminal_core::ssh::ProxyCommand>,
    #[serde(skip)]
    pub(super) route: Option<Result<Vec<(String, SshProfile)>, String>>,
    pub host_key_sha256: Option<String>,
    pub known_hosts: Option<PathBuf>,
    #[serde(default)]
    agent: bool,
    #[serde(default)]
    pub pageant: bool,
    #[serde(default)]
    pub agent_forward: bool,
    pub x11: Option<X11Profile>,
    #[serde(default)]
    pub reuse_session: bool,
    #[serde(default)]
    pub login_script: Vec<crate::terminal_core::ssh::LoginStep>,
    #[serde(default)]
    keyboard_interactive: bool,
    #[serde(default)]
    socks_ports: Vec<u16>,
    pub identity_file: Option<PathBuf>,
    pub passphrase_env: Option<String>,
    pub password_env: Option<String>,
    #[serde(default)]
    pub password_prompt: bool,
    #[serde(default)]
    local_forwards: Vec<LocalForward>,
    #[serde(default)]
    remote_forwards: Vec<RemoteForward>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct JumpLogin {
    pub host: String,
    pub user: String,
    #[serde(default = "default_port")]
    pub port: u16,
}

impl JumpLogin {
    pub(super) fn ssh(&self) -> SshProfile {
        let mut ssh = SshProfile::password_login(
            self.host.clone(),
            self.user.clone(),
            self.port,
            String::new(),
        );
        ssh.trust_on_first_use = true;
        ssh
    }

    pub(super) fn route_id(profile: &str) -> String {
        format!("{profile}/inline-jump")
    }

    pub fn password_store(&self, profile: &str) -> crate::credentials::WindowsPassword {
        self.ssh().password_store(&Self::route_id(profile))
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct X11Profile {
    pub port: u16,
    #[serde(default)]
    pub screen: u32,
    pub cookie_env: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct LocalForward {
    listen_port: u16,
    target_host: String,
    target_port: u16,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RemoteForward {
    listen_port: u16,
    target_port: u16,
}

impl SshProfile {
    pub(crate) fn validate(&self) -> gpui_kit::Result<()> {
        let valid_pin = self
            .host_key_sha256
            .as_deref()
            .and_then(|pin| pin.strip_prefix("SHA256:"))
            .is_some_and(|key| {
                key.len() == 43
                    && key
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/'))
            });
        if self.host.is_empty()
            || self.host.starts_with('-')
            || self.host.chars().any(char::is_whitespace)
            || self.host.contains(['\0', '@'])
            || self.user.trim().is_empty()
            || self.user.contains('\0')
            || self.port == 0
            || !matches!(
                (
                    self.host_key_sha256.is_some(),
                    self.known_hosts.is_some(),
                    valid_pin,
                    self.trust_on_first_use
                ),
                (true, false, true, false)
                    | (false, true, false, false)
                    | (false, false, false, true)
            )
        {
            return Err(std::io::Error::other(
                "SSH requires a host, username, port, and a host verification mode",
            )
            .into());
        }
        let primary = usize::from(self.identity_file.is_some())
            + usize::from(self.password_env.is_some())
            + usize::from(self.password_prompt)
            + usize::from(self.agent)
            + usize::from(self.ec2_instance_connect.is_some());
        if let Some(ec2) = &self.ec2_instance_connect {
            ec2.validate()?;
            anyhow::ensure!(
                !self.keyboard_interactive,
                "EC2 Instance Connect uses temporary key authentication"
            );
        }
        if self.pageant && !self.agent
            || primary > 1
            || primary == 0 && !self.keyboard_interactive
            || self.passphrase_env.is_some() && self.identity_file.is_none()
        {
            return Err(std::io::Error::other(
                "Choose an SSH identity_file, password_env, password_prompt, agent, or keyboard_interactive; keyboard_interactive can supplement one primary method",
            ).into());
        }
        if let Some(jump) = &self.jump_login {
            anyhow::ensure!(
                self.jump_hosts.is_empty(),
                "Use either a jump host address or saved jump profile IDs."
            );
            jump.ssh()
                .validate()
                .map_err(|error| anyhow::anyhow!("Invalid jump host: {error}"))?;
        }
        if self.jump_hosts.len() > 8
            || self.jump_hosts.iter().any(|id| id.trim().is_empty())
            || self.outbound_proxy.as_ref().is_some_and(|proxy| {
                proxy.port == 0
                    || proxy.host.is_empty()
                    || proxy.host.chars().any(char::is_whitespace)
            })
        {
            return Err(std::io::Error::other("Invalid SSH jump list or outbound proxy").into());
        }
        if self
            .x11
            .as_ref()
            .is_some_and(|x11| x11.port == 0 || x11.cookie_env.trim().is_empty())
        {
            return Err(std::io::Error::other(
                "X11 forwarding requires a local port and cookie environment variable",
            )
            .into());
        }
        if let Some(command) = &self.proxy_command {
            command.validate()?;
            if self.outbound_proxy.is_some() {
                return Err(
                    std::io::Error::other("Choose an outbound proxy or ProxyCommand").into(),
                );
            }
        }
        if let Some(proxy) = &self.outbound_proxy {
            let valid_auth = match (&proxy.username, &proxy.password_env) {
                (None, None) => true,
                (Some(user), Some(variable)) => {
                    !user.trim().is_empty() && !variable.trim().is_empty()
                }
                _ => false,
            };
            if !valid_auth {
                return Err(std::io::Error::other(
                    "Set both the proxy username and password_env, or leave both unset",
                )
                .into());
            }
        }
        let mut ports = std::collections::HashSet::new();
        for forward in &self.local_forwards {
            if forward.listen_port == 0
                || forward.target_port == 0
                || forward.target_host.trim().is_empty()
                || !ports.insert(forward.listen_port)
            {
                return Err(std::io::Error::other("Invalid or duplicate local SSH forward").into());
            }
        }
        for &port in &self.socks_ports {
            if port == 0 || !ports.insert(port) {
                return Err(
                    std::io::Error::other("Invalid or duplicate SSH SOCKS listener port").into(),
                );
            }
        }
        ports.clear();
        for forward in &self.remote_forwards {
            if forward.listen_port == 0
                || forward.target_port == 0
                || !ports.insert(forward.listen_port)
            {
                return Err(
                    std::io::Error::other("Invalid or duplicate remote SSH forward").into(),
                );
            }
        }
        Ok(())
    }

    pub fn uses_agent(&self) -> bool {
        self.agent
    }

    pub fn uses_interactive(&self) -> bool {
        self.keyboard_interactive
    }

    pub fn trust_text(&self) -> String {
        self.host_key_sha256
            .clone()
            .or_else(|| {
                self.known_hosts
                    .as_ref()
                    .map(|path| path.display().to_string())
            })
            .unwrap_or_default()
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "Apply the SSH editor fields together"
    )]
    pub fn update_login(
        &mut self,
        host: String,
        user: String,
        port: u16,
        trust: String,
        identity: String,
        agent: bool,
        interactive: bool,
    ) -> gpui_kit::Result<()> {
        let mut updated = Self::password_login(host, user, port, trust);
        updated.ec2_key_pair = self.ec2_key_pair;
        updated.trust_on_first_use = self.trust_on_first_use
            && updated.host_key_sha256.is_none()
            && updated.known_hosts.is_none();
        if let Some(path) = updated.known_hosts.as_mut() {
            *path = std::path::absolute(&*path)?;
        }
        updated.identity_file = (!identity.is_empty())
            .then(|| std::path::absolute(identity))
            .transpose()?;
        updated.agent = agent;
        updated.pageant = agent && self.pageant;
        updated.jump_hosts.clone_from(&self.jump_hosts);
        updated.jump_login.clone_from(&self.jump_login);
        updated.outbound_proxy.clone_from(&self.outbound_proxy);
        updated.proxy_command.clone_from(&self.proxy_command);
        updated.agent_forward = self.agent_forward;
        updated.x11.clone_from(&self.x11);
        updated.reuse_session = self.reuse_session;
        updated.login_script.clone_from(&self.login_script);
        updated.keyboard_interactive = interactive;
        updated.password_prompt = !agent && updated.identity_file.is_none() && !interactive;
        updated.local_forwards = std::mem::take(&mut self.local_forwards);
        updated.remote_forwards = std::mem::take(&mut self.remote_forwards);
        updated.socks_ports = std::mem::take(&mut self.socks_ports);
        if updated.identity_file == self.identity_file {
            updated.passphrase_env = self.passphrase_env.clone();
        }
        updated.validate()?;
        *self = updated;
        Ok(())
    }

    pub fn password_store(&self, profile: &str) -> crate::credentials::WindowsPassword {
        crate::credentials::WindowsPassword::new(
            profile,
            &self.host,
            self.port,
            &self.user,
            self.host_key_sha256.as_deref(),
        )
    }

    pub fn password_login(host: String, user: String, port: u16, trust: String) -> Self {
        let (host_key_sha256, known_hosts) = if trust.starts_with("SHA256:") {
            (Some(trust), None)
        } else {
            (None, (!trust.is_empty()).then(|| PathBuf::from(trust)))
        };
        Self {
            ec2_instance_connect: None,
            ec2_key_pair: false,
            trust_on_first_use: false,
            host,
            user,
            port,
            host_key_sha256,
            known_hosts,
            jump_hosts: Vec::new(),
            jump_login: None,
            outbound_proxy: None,
            proxy_command: None,
            route: None,
            password_prompt: true,
            agent: false,
            pageant: false,
            agent_forward: false,
            x11: None,
            reuse_session: false,
            login_script: Vec::new(),
            keyboard_interactive: false,
            socks_ports: Vec::new(),
            local_forwards: Vec::new(),
            remote_forwards: Vec::new(),
            identity_file: None,
            passphrase_env: None,
            password_env: None,
        }
    }

    pub fn key_passphrase_store(
        &self,
        profile: &str,
    ) -> Option<crate::credentials::WindowsPassword> {
        if self.passphrase_env.is_some() {
            return None;
        }
        self.identity_file
            .as_ref()
            .map(|path| crate::credentials::WindowsPassword::for_key(profile, path))
    }

    pub fn connection_options(
        &self,
        id: &str,
    ) -> gpui_kit::Result<crate::terminal_core::ssh::SshOptions> {
        if !self.jump_hosts.is_empty() || self.jump_login.is_some() {
            match &self.route {
                Some(Ok(_)) => {}
                Some(Err(message)) => return Err(std::io::Error::other(message.clone()).into()),
                None => {
                    return Err(
                        std::io::Error::other("SSH jump profiles have not been resolved").into(),
                    );
                }
            }
        }
        let mut options = self.options(id);
        if let Some(first) = options.jump_hosts.first_mut()
            && options.outbound_proxy.is_none()
            && options.proxy_command.is_none()
        {
            options.outbound_proxy = first.outbound_proxy.take();
            options.proxy_command = first.proxy_command.take();
        }
        if self.reuse_session {
            // Include the full destination and jump profile settings, so a changed
            // trust policy, account, or forward list cannot hit an old pool entry.
            let hops = self.route.as_ref().and_then(|route| route.as_ref().ok());
            options.reuse_key = Some(serde_json::to_string(&(id, self, hops))?);
        }
        Ok(options)
    }

    pub fn options(&self, profile: &str) -> crate::terminal_core::ssh::SshOptions {
        use crate::terminal_core::ssh::{LocalForward, RemoteForward, SshOptions};
        SshOptions {
            ec2_instance_connect: self.ec2_instance_connect.clone(),
            tofu_directory: self.trust_on_first_use.then(|| {
                crate::storage::directory()
                    .unwrap_or_else(|_| std::env::temp_dir().join("Relay"))
                    .join("ec2-host-keys")
            }),
            host: self.host.clone(),
            port: self.port,
            user: self.user.clone(),
            jump_hosts: self
                .route
                .as_ref()
                .and_then(|route| route.as_ref().ok())
                .map(|hops| hops.iter().map(|(id, ssh)| ssh.options(id)).collect())
                .unwrap_or_default(),
            outbound_proxy: self.outbound_proxy.as_ref().map(|proxy| {
                crate::terminal_core::ssh::OutboundProxy {
                    kind: match proxy.kind {
                        ProxyType::HttpConnect => crate::terminal_core::ssh::ProxyKind::HttpConnect,
                        ProxyType::Socks5 => crate::terminal_core::ssh::ProxyKind::Socks5,
                    },
                    host: proxy.host.clone(),
                    port: proxy.port,
                    auth: proxy
                        .username
                        .as_ref()
                        .zip(proxy.password_env.as_ref())
                        .map(|(username, password_env)| {
                            crate::terminal_core::ssh::ProxyAuthentication {
                                username: username.clone(),
                                password_env: password_env.clone(),
                            }
                        }),
                }
            }),
            proxy_command: self.proxy_command.clone(),
            host_key_sha256: self.host_key_sha256.clone(),
            known_hosts: self.known_hosts.clone(),
            agent: self.agent,
            reuse_key: None,
            login_script: self.login_script.clone(),
            pageant: self.pageant,
            agent_forward: self.agent_forward,
            x11: self
                .x11
                .as_ref()
                .map(|x11| crate::terminal_core::ssh::X11Options {
                    port: x11.port,
                    screen: x11.screen,
                    cookie_env: x11.cookie_env.clone(),
                }),
            keyboard_interactive: self.keyboard_interactive,
            socks_ports: self.socks_ports.clone(),
            identity_file: self.identity_file.clone(),
            passphrase_env: self.passphrase_env.clone(),
            password_env: self.password_env.clone(),
            saved_password: self.password_prompt.then(|| {
                std::sync::Arc::new(self.password_store(profile))
                    as std::sync::Arc<dyn crate::terminal_core::ssh::SavedPassword>
            }),
            saved_key_passphrase: self.key_passphrase_store(profile).map(|store| {
                std::sync::Arc::new(store)
                    as std::sync::Arc<dyn crate::terminal_core::ssh::SavedPassword>
            }),
            local_forwards: self
                .local_forwards
                .iter()
                .map(|forward| LocalForward {
                    listen_port: forward.listen_port,
                    target_host: forward.target_host.clone(),
                    target_port: forward.target_port,
                })
                .collect(),
            remote_forwards: self
                .remote_forwards
                .iter()
                .map(|forward| RemoteForward {
                    listen_port: forward.listen_port,
                    target_port: forward.target_port,
                })
                .collect(),
        }
    }
}
