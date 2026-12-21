use crate::profiles::{Profile, Transport};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    fs::{File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

pub fn directory() -> io::Result<PathBuf> {
    Ok(crate::storage::directory()?.join("session-logs"))
}

pub fn enabled() -> gpui_kit::Result<bool> {
    let path = crate::preference_path("session-logging.json")?;
    Ok(crate::read_json::<Option<bool>>(&path)?.unwrap_or(true))
}

pub fn set_enabled(enabled: bool) -> gpui_kit::Result<()> {
    let path = crate::preference_path("session-logging.json")?;
    crate::write_json(&path, &enabled)
}

fn profile_directory(root: &Path, id: &str) -> PathBuf {
    let label: String = id
        .chars()
        .take(48)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let key: String = Sha256::digest(id.as_bytes())[..12]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    root.join(format!("profile-{label}-{key}"))
}

pub fn create(profile: &Profile) -> io::Result<File> {
    create_at(
        &terminal_log_directory(&directory()?, profile),
        &profile.name,
        time::OffsetDateTime::now_utc(),
    )
    .map(|(file, _)| file)
}

fn terminal_log_directory(root: &Path, profile: &Profile) -> PathBuf {
    let folder = match &profile.transport {
        Transport::Ssh(_) => "ssh",
        Transport::Local { command, .. } => {
            if profile.id.starts_with(crate::kubernetes::PROFILE_PREFIX) {
                return root.join("kubernetes");
            }
            let program = command.rsplit(['/', '\\']).next().unwrap_or(command);
            match program.to_ascii_lowercase().trim_end_matches(".exe") {
                "bash" | "git-bash" if profile.id == "builtin-git-bash" => "git",
                "powershell" | "pwsh" => "powershell",
                _ => return profile_directory(root, &profile.id),
            }
        }
        _ => return profile_directory(root, &profile.id),
    };
    root.join(folder)
}

pub(crate) struct KubernetesLogEntry {
    pub context: String,
    pub command: String,
    pub summary: String,
    pub output: gpui_kit::SharedString,
}

pub(crate) async fn record_kubernetes_run(
    label: String,
    scope: String,
    results: async_channel::Receiver<KubernetesLogEntry>,
    ready: async_channel::Sender<(String, PathBuf)>,
) -> gpui_kit::Result<()> {
    if enabled()? {
        write_kubernetes_run(
            &directory()?.join("kubernetes"),
            &label,
            &scope,
            results,
            ready,
        )
        .await?;
    }
    Ok(())
}

async fn write_kubernetes_run(
    directory: &Path,
    label: &str,
    scope: &str,
    results: async_channel::Receiver<KubernetesLogEntry>,
    ready: async_channel::Sender<(String, PathBuf)>,
) -> io::Result<()> {
    let created = time::OffsetDateTime::now_utc();
    let mut files = HashMap::new();
    while let Ok(entry) = results.recv().await {
        let (file, path) = match files.entry(entry.context.clone()) {
            std::collections::hash_map::Entry::Occupied(file) => (file.into_mut(), None),
            std::collections::hash_map::Entry::Vacant(slot) => {
                let (mut file, path) = create_at(directory, &entry.context, created)?;
                writeln!(file, "Run: {label}\nScope: {scope}")?;
                (slot.insert(file), Some(path))
            }
        };
        writeln!(
            file,
            "\n[{}] {}\n{}\n{}",
            entry.context, entry.command, entry.summary, entry.output
        )?;
        if let Some(path) = path {
            let _ = ready.try_send((entry.context, path));
        }
    }
    Ok(())
}

fn create_at(
    directory: &Path,
    name: &str,
    created: time::OffsetDateTime,
) -> io::Result<(File, PathBuf)> {
    fs::create_dir_all(directory)?;
    let timestamp = format!(
        "{:04}-{:02}-{:02}_{:02}-{:02}-{:02}Z",
        created.year(),
        u8::from(created.month()),
        created.day(),
        created.hour(),
        created.minute(),
        created.second()
    );
    let label: String = name
        .chars()
        .take(64)
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let label = label.trim_matches([' ', '.']);
    let label = if label.is_empty() { "Session" } else { label };
    let display_name: String = name.chars().filter(|c| !c.is_control()).collect();
    // Reserve the final path exclusively so two Relay processes can record the same profile.
    for number in 1..=u32::MAX {
        let path = directory.join(format!("{timestamp} - {label} - {number:03}.txt"));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                writeln!(file, "{display_name} ({created})\n")?;
                return Ok((file, path));
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "No unused session log filename",
    ))
}

#[cfg(test)]
#[path = "../../../tests/unit/app/session_log.rs"]
mod tests;
