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
#[path = "../../../../tests/unit/saved_logins.rs"]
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
    // Desktop smoke checks run in the release binary with a disposable login store.
    #[serde(skip)]
    path_override: Option<PathBuf>,
}

impl SavedLogins {
    pub(crate) fn with_fixture_path(mut self, path: PathBuf) -> Self {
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
        // Index IDs once, including duplicates in this import. Borrow the IDs
        // rather than cloning every profile just to check for duplicates.
        let mut ids: std::collections::HashSet<&str> = self
            .profiles
            .iter()
            .map(|profile| profile.id.as_str())
            .collect();
        let accepted: Vec<_> = profiles
            .iter()
            .map(|profile| ids.insert(profile.id.as_str()))
            .collect();
        drop(ids);
        let added = accepted.iter().filter(|&&keep| keep).count();
        let duplicates = profiles.len() - added;
        if added > 0 {
            let mut updated = self.clone();
            updated.profiles.extend(
                profiles
                    .into_iter()
                    .zip(accepted)
                    .filter_map(|(profile, keep)| keep.then_some(profile)),
            );
            self.commit(updated)?;
        }
        Ok((added, duplicates))
    }

    pub fn remove(&mut self, id: &str) -> Result<()> {
        let Some(profile) = self.profiles.iter().find(|profile| profile.id == id) else {
            return Ok(());
        };
        // The desktop fixture uses disposable profiles and never writes credentials.
        if self.path_override.is_none()
            && let Transport::Ssh(ssh) = &profile.transport
        {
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
        crate::storage::replace_file(&path, |file| {
            use io::Write;
            file.write_all(toml::to_string_pretty(&updated)?.as_bytes())?;
            Ok(())
        })?;
        *self = updated;
        Ok(())
    }
}

mod editor;

pub use editor::{JUMP_FIELDS, LOGIN_FIELDS, LoginEditor};
