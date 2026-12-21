use super::*;
use crate::profiles::{Profiles, SshProfile};

#[test]
fn identity_separates_profiles_hosts_users_and_ports_but_survives_rename() {
    let mut profile = Profiles::default().default_profile().clone();
    let local = connection_key(&profile);
    profile.transport = Transport::Ssh(SshProfile::password_login(
        "example.invalid".into(),
        "user".into(),
        22,
        String::new(),
    ));
    let key = connection_key(&profile);
    assert_ne!(key, local);
    profile.name = "Renamed".into();
    assert_eq!(key, connection_key(&profile));
    for (host, user, port) in [
        ("other.invalid", "user", 22),
        ("example.invalid", "root", 22),
        ("example.invalid", "user", 2222),
    ] {
        let mut other = profile.clone();
        other.transport = Transport::Ssh(SshProfile::password_login(
            host.into(),
            user.into(),
            port,
            String::new(),
        ));
        assert_ne!(key, connection_key(&other));
    }
    profile.id.push_str("-other");
    assert_ne!(key, connection_key(&profile));
}

#[test]
fn encrypted_history_round_trip_is_bounded_and_connection_scoped() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    for n in 0..32 {
        update(dir, "first", Some(format!("echo fixture-{n}"))).unwrap();
    }
    update(dir, "first", Some("echo fixture-20".into())).unwrap();
    update(dir, "second", Some("git status".into())).unwrap();
    let path = dir.join("first");
    let entries = load(&path, "first").unwrap();
    assert_eq!(entries.len(), LIMIT);
    assert_eq!(entries[0], "echo fixture-20");
    assert_eq!(entries[1], "echo fixture-31");
    assert!(!String::from_utf8_lossy(&std::fs::read(&path).unwrap()).contains("fixture"));
    assert!(load(&path, "second").is_err());
    update(dir, "first", None).unwrap();
    assert!(load(&path, "first").unwrap().is_empty());
    assert_eq!(load(&dir.join("second"), "second").unwrap(), ["git status"]);
}

#[test]
fn restart_restores_only_submitted_commands_and_clear_survives_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let profile = Profiles::default().default_profile().clone();
    let start = || {
        let (queue, jobs) = async_channel::bounded(32);
        (
            Store {
                queue,
                open: HashMap::new(),
            },
            jobs,
        )
    };
    let flush = |jobs: &async_channel::Receiver<Job>| {
        while let Ok(job) = jobs.try_recv() {
            job.run(dir.path()).unwrap();
        }
    };
    {
        let (mut store, jobs) = start();
        let first = History::connect(&profile, &mut store);
        let second = History::connect(&profile, &mut store);
        first.remember("git status".into(), true);
        first.remember("kubectl get pods".into(), true);
        first.remember("echo {{value}}".into(), false);
        first.remember("export TOKEN=fixture".into(), true);
        assert_eq!(second.read().entries.len(), 3);
        drop((first, second, store));
        flush(&jobs);
    }
    let (mut store, jobs) = start();
    let reopened = History::connect(&profile, &mut store);
    let mut other = profile.clone();
    other.id.push_str("-isolated");
    let isolated = History::connect(&other, &mut store);
    flush(&jobs);
    assert_eq!(reopened.read().entries, ["kubectl get pods", "git status"]);
    assert!(isolated.read().entries.is_empty());
    reopened.clear();
    flush(&jobs);
    drop(reopened);
    let fresh = History::connect(&profile, &mut store);
    flush(&jobs);
    assert!(fresh.read().entries.is_empty());
}
