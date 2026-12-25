//! Saved login form state, validation, and commit.

use super::*;

pub struct LoginEditor {
    original: Option<Profile>,
    pub folder: Option<String>,
    pub ec2: bool,
    pub iam: bool,
    pub advanced: bool,
    pub require_known_hosts: bool,
    pub show_validation: bool,
    _field_observers: Vec<gpui_kit::Subscription>,
    pub password: Entity<InputState>,
    pub jump_fields: [Entity<InputState>; 3],
    pub jump_password: Entity<InputState>,
    pub passphrase: Entity<InputState>,
    pub fields: [Entity<InputState>; 10],
    pub agent: bool,
    pub interactive: bool,
    pub pageant: bool,
    pub password_first: bool,
    pub agent_forward: bool,
    pub reuse_session: bool,
}

pub const JUMP_FIELDS: [&str; 3] = ["Jump host IP or hostname", "Jump username", "Jump port"];

pub const LOGIN_FIELDS: [&str; 10] = [
    "Connection name",
    "Host or IP address",
    "Username",
    "Port",
    "SHA256 fingerprint or known_hosts path",
    "Existing private key file",
    "Jump profile IDs, comma separated (optional)",
    "Outbound proxy URL (optional)",
    "Proxy username (optional)",
    "Proxy password environment variable (optional)",
];

impl LoginEditor {
    pub fn new(
        profile: Option<Profile>,
        window: &mut Window,
        cx: &mut Context<crate::Workspace>,
    ) -> Self {
        let ssh = profile.as_ref().and_then(|p| match &p.transport {
            Transport::Ssh(ssh) => Some(ssh),
            _ => None,
        });
        let values = [
            profile
                .as_ref()
                .map_or_else(String::new, |profile| profile.name.clone()),
            ssh.map_or_else(String::new, |ssh| ssh.host.clone()),
            ssh.map_or_else(String::new, |ssh| ssh.user.clone()),
            ssh.map_or_else(|| "22".into(), |ssh| ssh.port.to_string()),
            ssh.map(SshProfile::trust_text).unwrap_or_default(),
            ssh.and_then(|ssh| ssh.identity_file.as_ref())
                .map(|path| path.display().to_string())
                .unwrap_or_default(),
            ssh.map(|ssh| ssh.jump_hosts.join(", ")).unwrap_or_default(),
            ssh.and_then(|ssh| ssh.outbound_proxy.as_ref())
                .map(ProxyProfile::address)
                .unwrap_or_default(),
            ssh.and_then(|ssh| ssh.outbound_proxy.as_ref())
                .and_then(|proxy| proxy.username.clone())
                .unwrap_or_default(),
            ssh.and_then(|ssh| ssh.outbound_proxy.as_ref())
                .and_then(|proxy| proxy.password_env.clone())
                .unwrap_or_default(),
        ];
        let agent = ssh.is_some_and(SshProfile::uses_agent);
        let agent_forward = ssh.is_some_and(|ssh| ssh.agent_forward);
        let reuse_session = ssh.is_some_and(|ssh| ssh.reuse_session);
        let interactive = ssh.is_some_and(SshProfile::uses_interactive);
        let pageant = ssh.is_some_and(|ssh| ssh.pageant);
        let password_first = ssh.is_some_and(|ssh| ssh.password_prompt && ssh.uses_interactive());
        let fields = std::array::from_fn(|index| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(LOGIN_FIELDS[index])
                    .default_value(values[index].clone())
            })
        });
        let field_observers = fields
            .iter()
            .take(6)
            .map(|field| {
                cx.observe(field, |workspace, _, cx| {
                    if workspace
                        .login_editor
                        .as_ref()
                        .is_some_and(|editor| editor.show_validation)
                    {
                        cx.notify();
                    }
                })
            })
            .collect();
        let jump = ssh.and_then(|ssh| ssh.jump_login.as_ref());
        let jump_values = [
            jump.map_or_else(String::new, |jump| jump.host.clone()),
            jump.map_or_else(String::new, |jump| jump.user.clone()),
            jump.map_or_else(|| "22".into(), |jump| jump.port.to_string()),
        ];
        let jump_fields = std::array::from_fn(|index| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(JUMP_FIELDS[index])
                    .default_value(jump_values[index].clone())
            })
        });
        let ec2 = ssh.is_some_and(|ssh| ssh.ec2_key_pair);
        let require_known_hosts = ec2 && ssh.is_some_and(|ssh| !ssh.trust_on_first_use);
        let iam = ssh.is_some_and(|ssh| ssh.ec2_instance_connect.is_some());
        Self {
            original: profile,
            folder: None,
            ec2,
            iam,
            advanced: false,
            require_known_hosts,
            show_validation: false,
            _field_observers: field_observers,
            password: cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder("Prompt on connect if left blank")
            }),
            jump_fields,
            jump_password: cx.new(|cx| InputState::new(window, cx).masked(true)),
            passphrase: cx.new(|cx| InputState::new(window, cx).masked(true)),
            fields,
            agent,
            interactive,
            pageant,
            password_first,
            agent_forward,
            reuse_session,
        }
    }

    pub fn new_ec2(window: &mut Window, cx: &mut Context<crate::Workspace>) -> Self {
        let mut editor = Self::new(None, window, cx);
        editor.ec2 = true;
        editor.fields[2].update(cx, |field, cx| field.set_value("ubuntu", window, cx));
        editor
    }

    pub fn has_existing_private_key(&self) -> bool {
        self.original.as_ref().is_some_and(|profile| {
            matches!(&profile.transport, Transport::Ssh(ssh) if ssh.identity_file.is_some())
        })
    }

    pub fn original_id(&self) -> Option<&str> {
        self.original.as_ref().map(|profile| profile.id.as_str())
    }

    pub(crate) fn field_error(&self, index: usize, value: &str) -> Option<&'static str> {
        let value = value.trim();
        match index {
            0 if value.is_empty() => Some("Enter a connection name."),
            1 if value.is_empty()
                || value.starts_with('-')
                || value.chars().any(char::is_whitespace)
                || value.contains(['\0', '@']) =>
            {
                Some("Enter a hostname or IP address without a username.")
            }
            2 if value.is_empty() || value.contains('\0') => Some("Enter a username."),
            3 if !value.parse::<u16>().is_ok_and(|port| port > 0) => {
                Some("Enter a port from 1 to 65535.")
            }
            4 if self.ec2
                && self.require_known_hosts
                && (value.is_empty() || value.starts_with("SHA256:")) =>
            {
                Some("Enter the OpenSSH known_hosts file path.")
            }
            5 if self.ec2 && value.is_empty() => Some("Choose the EC2 private key file."),
            _ => None,
        }
    }

    pub(crate) fn first_invalid_field(&self, cx: &App) -> Option<(usize, &'static str)> {
        self.fields
            .iter()
            .take(6)
            .enumerate()
            .find_map(|(index, field)| {
                self.field_error(index, &field.read(cx).value())
                    .map(|error| (index, error))
            })
    }

    pub fn profile(&self, cx: &App) -> Result<Profile> {
        if let Some((_, error)) = self.first_invalid_field(cx) {
            anyhow::bail!("{error}");
        }
        let [
            name,
            host,
            user,
            port,
            trust,
            identity,
            jumps,
            proxy,
            proxy_user,
            proxy_env,
        ] = self
            .fields
            .each_ref()
            .map(|field| field.read(cx).value().trim().to_string());
        let port = port.parse::<u16>()?;
        let mut profile = self.original.clone().unwrap_or(Profile {
            id: format!(
                "saved-ssh-{}",
                SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)?
                    .as_nanos()
            ),
            name: String::new(),
            cwd: None,
            env: Default::default(),
            color_scheme: None,
            scrollback: 25_000,
            transport: Transport::Ssh(SshProfile::password_login(
                host.clone(),
                user.clone(),
                port,
                trust.clone(),
            )),
        });
        profile.name = name;
        if let Transport::Ssh(ssh) = &mut profile.transport {
            let iam = ssh.ec2_instance_connect.clone();
            ssh.ec2_key_pair = self.ec2;
            ssh.trust_on_first_use = if self.ec2 {
                !self.require_known_hosts
            } else {
                trust.is_empty()
            };
            let trust = if ssh.trust_on_first_use {
                String::new()
            } else {
                trust
            };
            ssh.update_login(
                host,
                user,
                port,
                trust,
                identity,
                self.agent,
                self.interactive,
            )?;
            ssh.pageant = self.agent && self.pageant;
            ssh.agent_forward = self.agent_forward;
            ssh.reuse_session = self.reuse_session;
            if !self.ec2 {
                let [jump_host, jump_user, jump_port] = self
                    .jump_fields
                    .each_ref()
                    .map(|field| field.read(cx).value().trim().to_string());
                ssh.jump_login = if jump_host.is_empty() {
                    anyhow::ensure!(
                        jump_user.is_empty() && self.jump_password.read(cx).value().is_empty(),
                        "Enter the jump host IP address or hostname."
                    );
                    None
                } else {
                    Some(JumpLogin {
                        host: jump_host,
                        user: if jump_user.is_empty() {
                            ssh.user.clone()
                        } else {
                            jump_user
                        },
                        port: jump_port
                            .parse()
                            .map_err(|_| io::Error::other("Enter a jump port from 1 to 65535"))?,
                    })
                };
            }
            ssh.jump_hosts = jumps
                .split(',')
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .collect();
            anyhow::ensure!(
                !self.ec2 || ssh.jump_hosts.len() <= 1,
                "Choose a single jump host for this EC2 login"
            );
            ssh.outbound_proxy = ProxyProfile::parse_address(&proxy)?;
            if let Some(proxy) = &mut ssh.outbound_proxy {
                proxy.username = (!proxy_user.is_empty()).then_some(proxy_user);
                proxy.password_env = (!proxy_env.is_empty()).then_some(proxy_env);
            } else if !proxy_user.is_empty() || !proxy_env.is_empty() {
                return Err(io::Error::other(
                    "Set a proxy URL before configuring proxy credentials",
                )
                .into());
            }
            if self.interactive && self.password_first {
                ssh.password_prompt = true;
            }
            if let Some(iam) = iam {
                ssh.ec2_instance_connect = Some(iam);
                ssh.password_prompt = false;
            }
            ssh.validate()?;
        }
        Ok(profile)
    }

    pub fn save(&self, saved: &mut SavedLogins, cx: &App) -> Result<String> {
        use crate::terminal_core::ssh::SavedPassword;
        use zeroize::Zeroizing;

        let profile = self.profile(cx)?;
        let input = if self.ec2 {
            &self.passphrase
        } else {
            &self.password
        };
        let secret = Zeroizing::new(input.read(cx).value().to_string());
        let Transport::Ssh(ssh) = &profile.transport else {
            unreachable!("SSH login editor")
        };
        let mut credentials = Vec::new();
        if !secret.is_empty() {
            let store = if self.ec2 {
                ssh.key_passphrase_store(&profile.id)
                    .ok_or_else(|| io::Error::other("No Credential Manager entry for this key"))?
            } else {
                anyhow::ensure!(
                    ssh.password_prompt,
                    "Clear the password or choose password authentication under Advanced."
                );
                ssh.password_store(&profile.id)
            };
            let previous = store.load()?.map(Zeroizing::new);
            credentials.push((store, secret, previous));
        }
        let jump_secret = Zeroizing::new(self.jump_password.read(cx).value().to_string());
        if !jump_secret.is_empty() {
            let jump = ssh
                .jump_login
                .as_ref()
                .ok_or_else(|| io::Error::other("Enter a jump host before saving its password"))?;
            let store = jump.password_store(&profile.id);
            let previous = store.load()?.map(Zeroizing::new);
            credentials.push((store, jump_secret, previous));
        }

        let id = profile.id.clone();
        let mut written = 0;
        let result = (|| {
            for (store, secret, _) in &credentials {
                store.save(secret)?;
                written += 1;
            }
            saved.save_to_folder(profile, self.folder.as_deref())
        })();
        if let Err(error) = result {
            for (store, _, previous) in credentials.iter().take(written).rev() {
                if let Some(previous) = previous {
                    store.save(previous)?;
                } else {
                    store.forget()?;
                }
            }
            return Err(error);
        }
        Ok(id)
    }
}
