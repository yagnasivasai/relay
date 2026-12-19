use crate::profiles::{JumpLogin, Profile, ProxyProfile, SshProfile, Transport};
use gpui_kit::component::input::InputState;
use gpui_kit::{App, AppContext, Context, Entity, Result, Window};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::PathBuf,
    time::SystemTime,
};

#[cfg(test)]
#[path = "../tests/unit/saved_logins.rs"]
mod tests;

pub(crate) const DEFAULT_CONNECTION_FOLDER: &str = "Default";

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SavedLogins {
    pub profiles: Vec<Profile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    folder_by_login: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    hidden_empty_folders: BTreeSet<String>,
    #[serde(skip)]
    path_override: Option<PathBuf>,
}

impl SavedLogins {
    pub(crate) fn with_path(mut self, path: PathBuf) -> Self {
        self.path_override = Some(path);
        self
    }

    fn path() -> Result<PathBuf> {
        Ok(crate::storage::directory()?.join("ssh-logins.toml"))
    }

    pub fn load() -> Result<Self> {
        let mut config: Self = match std::fs::read_to_string(Self::path()?) {
            Ok(text) => toml::from_str(&text)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Self::default(),
            Err(error) => return Err(error.into()),
        };
        let mut ids = std::collections::HashSet::new();
        for profile in &config.profiles {
            if profile.name.trim().is_empty() || profile.id.is_empty() || !ids.insert(&profile.id) {
                return Err(io::Error::other("Invalid or duplicate saved SSH login").into());
            }
            if let Transport::Ssh(ssh) = &profile.transport {
                ssh.validate()?;
            } else {
                return Err(io::Error::other("Saved logins must use SSH").into());
            }
        }
        config.merge_default_folder();
        Ok(config)
    }

    fn merge_default_folder(&mut self) {
        let is_default = |name: &str| name.eq_ignore_ascii_case(DEFAULT_CONNECTION_FOLDER);
        self.folders.retain(|name| !is_default(name));
        self.folder_by_login.retain(|_, name| !is_default(name));
        self.hidden_empty_folders.retain(|name| !is_default(name));
    }

    pub fn upsert(&mut self, profile: Profile) -> Result<()> {
        let folder = self.folder_for(&profile.id).map(str::to_owned);
        self.save_to_folder(profile, folder.as_deref())
    }

    fn save_to_folder(&mut self, profile: Profile, folder: Option<&str>) -> Result<()> {
        let mut updated = self.clone();
        updated.assign_folder(&profile.id, folder)?;
        if let Some(existing) = updated
            .profiles
            .iter_mut()
            .find(|existing| existing.id == profile.id)
        {
            *existing = profile;
        } else {
            updated.profiles.push(profile);
        }
        self.commit(updated)
    }

    pub fn extend(&mut self, profiles: Vec<Profile>) -> Result<(usize, usize)> {
        let mut updated = self.clone();
        let mut added = 0;
        let mut duplicates = 0;
        for profile in profiles {
            if updated.profiles.iter().any(|p| p.id == profile.id) {
                duplicates += 1;
            } else {
                updated.profiles.push(profile);
                added += 1;
            }
        }
        if added > 0 {
            self.commit(updated)?;
        }
        Ok((added, duplicates))
    }

    pub fn remove(&mut self, id: &str) -> Result<()> {
        let Some(profile) = self.profiles.iter().find(|profile| profile.id == id) else {
            return Ok(());
        };
        if let Transport::Ssh(ssh) = &profile.transport {
            if ssh.password_prompt {
                ssh.password_store(id).forget()?;
            }
            if let Some(jump) = &ssh.jump_login {
                jump.password_store(id).forget()?;
            }
            if let Some(store) = ssh.key_passphrase_store(id) {
                store.forget()?;
            }
        }
        let mut updated = self.clone();
        updated.profiles.retain(|profile| profile.id != id);
        updated.folder_by_login.remove(id);
        self.commit(updated)
    }

    pub fn folder_for(&self, id: &str) -> Option<&str> {
        self.folder_by_login
            .get(id)
            .filter(|folder| self.folders.contains(folder))
            .map(String::as_str)
    }

    pub fn hides_empty_folder(&self, folder: &str) -> bool {
        self.hidden_empty_folders.contains(folder)
    }

    pub fn set_hide_empty_folder(&mut self, folder: &str, hidden: bool) -> Result<()> {
        self.validate_folder(folder)?;
        let mut updated = self.clone();
        if hidden {
            updated.hidden_empty_folders.insert(folder.into());
        } else {
            updated.hidden_empty_folders.remove(folder);
        }
        self.commit(updated)
    }

    pub fn create_folder(&mut self, name: &str) -> Result<()> {
        self.commit(self.with_folder_name(None, name)?)
    }

    pub fn rename_folder(&mut self, old: &str, name: &str) -> Result<()> {
        self.commit(self.with_folder_name(Some(old), name)?)
    }

    fn with_folder_name(&self, old: Option<&str>, name: &str) -> Result<Self> {
        let name = name.trim();
        anyhow::ensure!(
            !name.is_empty() && name.chars().count() <= 64 && !name.chars().any(char::is_control),
            "Enter a folder name of 1 to 64 characters"
        );
        anyhow::ensure!(
            !name.eq_ignore_ascii_case(DEFAULT_CONNECTION_FOLDER),
            "Choose a name different from Default"
        );
        anyhow::ensure!(
            !self
                .folders
                .iter()
                .any(|folder| Some(folder.as_str()) != old && folder.eq_ignore_ascii_case(name)),
            "A folder with that name already exists"
        );
        let mut updated = self.clone();
        if let Some(old) = old {
            let folder = updated
                .folders
                .iter_mut()
                .find(|folder| *folder == old)
                .ok_or_else(|| io::Error::other("The folder is unavailable"))?;
            *folder = name.into();
            if updated.hidden_empty_folders.remove(old) {
                updated.hidden_empty_folders.insert(name.into());
            }
            for assigned in updated
                .folder_by_login
                .values_mut()
                .filter(|folder| *folder == old)
            {
                *assigned = name.into();
            }
        } else {
            updated.folders.push(name.into());
        }
        Ok(updated)
    }

    pub fn delete_folder(&mut self, name: &str) -> Result<()> {
        self.commit(self.without_folder(name))
    }

    fn without_folder(&self, name: &str) -> Self {
        let mut updated = self.clone();
        updated.folders.retain(|folder| folder != name);
        updated.folder_by_login.retain(|_, folder| folder != name);
        updated.hidden_empty_folders.remove(name);
        updated
    }

    pub fn move_to_folder(&mut self, id: &str, folder: Option<&str>) -> Result<()> {
        anyhow::ensure!(
            self.profiles.iter().any(|profile| profile.id == id),
            "The connection is unavailable"
        );
        let mut updated = self.clone();
        updated.assign_folder(id, folder)?;
        self.commit(updated)
    }

    fn validate_folder(&self, folder: &str) -> Result<()> {
        anyhow::ensure!(
            self.folders.iter().any(|name| name == folder),
            "The folder is unavailable"
        );
        Ok(())
    }

    fn assign_folder(&mut self, id: &str, folder: Option<&str>) -> Result<()> {
        if let Some(folder) = folder {
            self.validate_folder(folder)?;
            self.folder_by_login.insert(id.into(), folder.into());
        } else {
            self.folder_by_login.remove(id);
        }
        Ok(())
    }

    fn commit(&mut self, updated: Self) -> Result<()> {
        let path = match &self.path_override {
            Some(path) => path.clone(),
            None => Self::path()?,
        };
        let directory = path
            .parent()
            .ok_or_else(|| io::Error::other("Invalid saved login path"))?;
        std::fs::create_dir_all(directory)?;
        let mut file = tempfile::NamedTempFile::new_in(directory)?;
        use io::Write;
        file.write_all(toml::to_string_pretty(&updated)?.as_bytes())?;
        file.as_file().sync_all()?;
        file.persist(path)?;
        *self = updated;
        Ok(())
    }
}

pub struct LoginEditor {
    original: Option<Profile>,
    pub folder: Option<String>,
    pub ec2: bool,
    pub iam: bool,
    pub advanced: bool,
    pub require_known_hosts: bool,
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

    pub fn profile(&self, cx: &App) -> Result<Profile> {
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
        if name.is_empty() {
            return Err(io::Error::other("Enter a name for this SSH login").into());
        }
        if self.ec2 {
            anyhow::ensure!(!identity.is_empty(), "Choose the EC2 private key file");
            anyhow::ensure!(
                !self.require_known_hosts || (!trust.is_empty() && !trust.starts_with("SHA256:")),
                "Enter the OpenSSH known_hosts file path"
            );
        }
        let port = port
            .parse::<u16>()
            .map_err(|_| io::Error::other("Enter a port from 1 to 65535"))?;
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

    pub fn save(&self, saved: &mut SavedLogins, cx: &App) -> Result<()> {
        use relay_terminal_core::ssh::SavedPassword;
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
        Ok(())
    }
}
