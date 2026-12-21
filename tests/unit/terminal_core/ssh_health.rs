use super::{LinuxHealth, decode_probe};
use crate::terminal_core::ssh::CommandOutput;

#[test]
fn parses_linux_health_and_calculates_sample_rates() {
    let before = LinuxHealth::parse(b"RELAY_HEALTH_V1\nuptime 3602.5\nload 0.42\nmemory 4096 1024\ndisk 108%\ncpu 100 0 20 880 0 0 0 0\nnetwork\ninterface eth0 2000 1000\nRELAY_HEALTH_END\n").unwrap();
    assert_eq!(before.load_one_minute, Some(0.42));
    assert_eq!(before.uptime_seconds, 3602);
    assert_eq!(before.memory_used_percent, Some(75));
    assert_eq!(before.root_disk_used_percent, Some(108));
    let after = LinuxHealth::parse(b"RELAY_HEALTH_V1\nuptime 3604.5\nload 0.80\nmemory 4096 1024\ndisk 75%\ncpu 120 0 30 950 0 0 0 0\nnetwork\ninterface eth0 6000 2000\nRELAY_HEALTH_END\n").unwrap();
    let rates = after.rates_since(&before);
    assert_eq!(rates.cpu_percent, Some(30.));
    assert_eq!(rates.network_bytes_per_second, Some((2000., 500.)));
    assert_eq!(before.rates_since(&after), Default::default());
    let changed = LinuxHealth::parse(b"RELAY_HEALTH_V1\nuptime 3604.5\ncpu 120 0 30 950 0 0 0 0\nnetwork\ninterface veth1 6000 2000\nRELAY_HEALTH_END\n").unwrap();
    assert_eq!(changed.rates_since(&before).network_bytes_per_second, None);
}

#[test]
fn missing_metrics_and_shell_banners_do_not_discard_valid_samples() {
    let sample=LinuxHealth::parse(b"mount: startup banner\nRELAY_HEALTH_V1\nuptime 3602.5\nload 0.42\nmemory 4096 8192\nRELAY_HEALTH_END\n").unwrap();
    assert_eq!(sample.load_one_minute, Some(0.42));
    assert_eq!(sample.uptime_seconds, 3602);
    assert_eq!(sample.memory_used_percent, None);
    assert_eq!(sample.root_disk_used_percent, None);
    assert_eq!(sample.interfaces, None);
}

#[test]
fn requires_a_complete_frame_and_valid_uptime() {
    for invalid in [
        "uptime 1.0\n",
        "RELAY_HEALTH_V1\nuptime 1.0\n",
        "RELAY_HEALTH_V1\nRELAY_HEALTH_END\n",
        "RELAY_HEALTH_V1\nuptime -1\nRELAY_HEALTH_END\n",
    ] {
        assert!(LinuxHealth::parse(invalid.as_bytes()).is_err(), "{invalid}");
    }
}

#[test]
fn accepts_missing_exit_status_only_for_a_complete_frame() {
    let mut output = CommandOutput {
        stdout: b"RELAY_HEALTH_V1\nuptime 30\nRELAY_HEALTH_END\n".to_vec(),
        stderr: Vec::new(),
        exit_status: None,
        timed_out: false,
        truncated: false,
    };
    assert_eq!(
        decode_probe(CommandOutput {
            stdout: output.stdout.clone(),
            stderr: vec![],
            exit_status: None,
            timed_out: false,
            truncated: false
        })
        .unwrap()
        .uptime_seconds,
        30
    );
    output.exit_status = Some(126);
    output.stderr = b"restricted\ncommand\x1b".to_vec();
    assert_eq!(
        decode_probe(output).unwrap_err().to_string(),
        "Linux health command exited with status 126: restricted command"
    );
}
