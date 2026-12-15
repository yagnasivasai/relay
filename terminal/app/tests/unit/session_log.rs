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
