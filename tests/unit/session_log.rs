use super::*;

#[test]
fn kubernetes_transcript_records_each_context_and_keeps_long_output() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let directory = root.path().join("kubernetes");
    let (ready, paths) = async_channel::unbounded();
    let (sender, receiver) = async_channel::unbounded();
    for context in ["one", "two", "one"] {
        sender.try_send(KubernetesLogEntry {
            context: context.into(),
            command: "kubectl get pods".into(),
            summary: "Completed".into(),
            output: format!("{}\nlast line for {context}", "x".repeat(9_000)).into(),
        })?;
    }
    drop(sender);
    tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(write_kubernetes_run(
            &directory,
            "Pods",
            "All namespaces",
            receiver,
            ready,
        ))?;
    assert_eq!(fs::read_dir(&directory)?.count(), 2);
    for (context, other, checks) in [("one", "two", 2), ("two", "one", 1)] {
        let (ready_context, path) = paths.try_recv()?;
        assert_eq!(ready_context, context);
        assert_eq!(path.parent(), Some(directory.as_path()));
        let transcript = fs::read_to_string(path)?;
        assert!(transcript.contains("Scope: All namespaces"));
        assert!(transcript.contains(&format!("[{context}] kubectl get pods")));
        assert_eq!(
            transcript
                .matches(&format!("last line for {context}"))
                .count(),
            checks
        );
        assert!(!transcript.contains(&format!("last line for {other}")));
    }
    Ok(())
}

#[test]
fn files_are_unique_and_grouped_by_stable_profile_id() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let id = r"..\test";
    let folder = profile_directory(root.path(), id);
    assert_eq!(folder.parent(), Some(root.path()));
    assert_ne!(folder, profile_directory(root.path(), r"..\Test"));
    create_at(&folder, "Original", time::OffsetDateTime::UNIX_EPOCH)?;
    create_at(&folder, "Renamed", time::OffsetDateTime::UNIX_EPOCH)?;
    assert_eq!(fs::read_dir(folder)?.count(), 2);
    Ok(())
}

#[test]
fn terminal_log_folders_follow_the_transport_and_shell() {
    let root = Path::new("session-logs");
    let mut profile = crate::profiles::Profiles::default()
        .default_profile()
        .clone();
    for (id, command, expected) in [
        (
            "builtin-git-bash",
            r"C:\Program Files\Git\bin\bash.exe",
            "git",
        ),
        ("builtin-powershell", "powershell.exe", "powershell"),
        ("builtin-pwsh", "PWSH.EXE", "powershell"),
        ("builtin-kubernetes:fixture", "powershell.exe", "kubernetes"),
    ] {
        profile.id = id.into();
        profile.transport = Transport::Local {
            command: command.into(),
            args: vec![],
        };
        assert_eq!(terminal_log_directory(root, &profile), root.join(expected));
    }
    profile.transport = Transport::Ssh(crate::profiles::SshProfile::password_login(
        "fixture.invalid".into(),
        "user".into(),
        22,
        String::new(),
    ));
    assert_eq!(terminal_log_directory(root, &profile), root.join("ssh"));
}

#[cfg(windows)]
#[test]
fn two_conpty_sessions_keep_separate_transcripts() -> anyhow::Result<()> {
    use crate::terminal_core::{Session, Size};
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let root = tempfile::tempdir()?;
    let created = time::OffsetDateTime::UNIX_EPOCH;
    let folder = profile_directory(root.path(), "cmd");
    let launch = || -> anyhow::Result<Session> {
        let (transcript, _) = create_at(&folder, "Command Prompt", created)?;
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
