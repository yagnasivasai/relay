use super::LinuxHealth;

#[test]
fn parses_linux_health() {
    assert_eq!(
        LinuxHealth::parse(b"0.42 3602.5 4096 1024\n108%\n").unwrap(),
        LinuxHealth {
            load_one_minute: 0.42,
            uptime_seconds: 3602,
            memory_used_percent: 75,
            root_disk_used_percent: 108,
        },
    );
}

#[test]
fn rejects_invalid_linux_health() {
    for bytes in [
        "NaN 1 1024 256 30%",
        "0.5 -1 1024 256 30%",
        "0.5 1 0 0 30%",
        "0.5 1 256 1024 30%",
        "0.5 1 1024 256",
        "0.5 1 1024 256 30% extra",
    ] {
        assert!(LinuxHealth::parse(bytes.as_bytes()).is_err(), "{bytes}");
    }
}
