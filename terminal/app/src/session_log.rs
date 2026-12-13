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
    create_in(&directory()?, &profile.id, &profile.name)
}

fn create_in(root: &Path, id: &str, name: &str) -> io::Result<File> {
    create_at(root, id, name, time::OffsetDateTime::now_utc())
}

fn create_at(root: &Path, id: &str, name: &str, created: time::OffsetDateTime) -> io::Result<File> {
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
        match OpenOptions::new().write(true).create_new(true).open(path) {
            Ok(mut file) => {
                writeln!(file, "{display_name} ({created})\n")?;
                return Ok(file);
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
mod tests {
    use super::*;

    #[test]
    fn files_are_unique_and_grouped_by_stable_profile_id() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let id = r"..\test";
        let folder = profile_directory(root.path(), id);
        assert_eq!(folder.parent(), Some(root.path()));
        assert_ne!(folder, profile_directory(root.path(), r"..\Test"));
        create_in(root.path(), id, "Original")?;
        create_in(root.path(), id, "Renamed")?;
        assert_eq!(fs::read_dir(folder)?.count(), 2);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn two_conpty_sessions_keep_separate_transcripts() -> anyhow::Result<()> {
        use relay_terminal_core::{Session, Size};
        use std::{
            thread,
            time::{Duration, Instant},
        };

        let root = tempfile::tempdir()?;
        let created = time::OffsetDateTime::UNIX_EPOCH;
        let launch = || -> anyhow::Result<Session> {
            let transcript = create_at(root.path(), "cmd", "Command Prompt", created)?;
            Session::open_with_transcript(
                "cmd.exe".into(),
                vec!["/D".into()],
                root.path().to_string_lossy().into_owned(),
                Size::checked(100, 30)?,
                100,
                None,
                Some(transcript),
            )
        };
        let first = launch()?;
        let second = launch()?;
        let folder = profile_directory(root.path(), "cmd");

        for (number, session, marker, other) in [
            (1, first, "relay-first-session", "relay-second-session"),
            (2, second, "relay-second-session", "relay-first-session"),
        ] {
            let updates = session.notifications();
            assert!(session.input(format!("echo {marker}\r"))?);
            assert!(session.input("exit\r".into())?);
            let deadline = Instant::now() + Duration::from_secs(10);
            while !updates.is_closed() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(10));
            }
            assert!(updates.is_closed(), "ConPTY session did not exit");
            let path = folder.join(format!(
                "1970-01-01_00-00-00Z - Command Prompt - {number:03}.txt"
            ));
            let transcript = fs::read_to_string(path)?;
            assert!(
                transcript.contains(&format!("echo {marker}")),
                "{transcript}"
            );
            assert!(
                transcript.lines().any(|line| line.trim() == marker),
                "{transcript}"
            );
            assert!(!transcript.contains(other), "{transcript}");
        }

        let first_path = folder.join("1970-01-01_00-00-00Z - Command Prompt - 001.txt");
        let earlier = fs::read(&first_path)?;
        drop(launch()?);
        assert_eq!(fs::read(first_path)?, earlier);
        assert_eq!(fs::read_dir(folder)?.count(), 3);
        Ok(())
    }
}
