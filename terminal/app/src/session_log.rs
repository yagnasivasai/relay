use crate::profiles::Profile;
use sha2::{Digest, Sha256};
use std::{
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
    create_in(&directory()?, &profile.id, &profile.name).map(|(file, _)| file)
}

pub(crate) struct KubernetesLogEntry {
    pub context: String,
    pub command: String,
    pub summary: String,
    pub output: gpui_kit::SharedString,
}

pub(crate) fn open_kubernetes_run() -> gpui_kit::Result<Option<(File, PathBuf)>> {
    if !enabled()? {
        return Ok(None);
    }
    Ok(Some(create_in(&directory()?, "kubernetes", "Kubernetes")?))
}

pub(crate) async fn write_kubernetes_run(
    mut file: File,
    label: &str,
    scope: &str,
    results: async_channel::Receiver<KubernetesLogEntry>,
) -> io::Result<()> {
    writeln!(file, "Run: {label}\nScope: {scope}")?;
    while let Ok(entry) = results.recv().await {
        writeln!(
            file,
            "\n[{}] {}\n{}\n{}",
            entry.context, entry.command, entry.summary, entry.output
        )?;
    }
    Ok(())
}

fn create_in(root: &Path, id: &str, name: &str) -> io::Result<(File, PathBuf)> {
    create_at(root, id, name, time::OffsetDateTime::now_utc())
}

fn create_at(
    root: &Path,
    id: &str,
    name: &str,
    created: time::OffsetDateTime,
) -> io::Result<(File, PathBuf)> {
    let directory = profile_directory(root, id);
    fs::create_dir_all(&directory)?;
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
#[path = "../tests/unit/session_log.rs"]
mod tests;
