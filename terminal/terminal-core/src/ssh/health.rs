use super::*;
use std::str;

const PROBE: &str = r#"LC_ALL=C; export LC_ALL
IFS=' ' read -r load rest < /proc/loadavg || exit 1
IFS=' ' read -r uptime rest < /proc/uptime || exit 1
awk -v load="$load" -v uptime="$uptime" '
    /^MemTotal:/ { total = $2 }
    /^MemAvailable:/ { available = $2; found = 1 }
    END { if (!total || !found) exit 1; print load, uptime, total, available }
' /proc/meminfo || exit 1
df -P / | awk 'NR == 2 { print $5 }'
"#;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinuxHealth {
    pub load_one_minute: f32,
    pub uptime_seconds: u64,
    pub memory_used_percent: u8,
    pub root_disk_used_percent: u16,
}

impl LinuxHealth {
    fn parse(bytes: &[u8]) -> Result<Self> {
        let mut fields = str::from_utf8(bytes)?.split_ascii_whitespace();
        let mut read = || fields.next().context("Incomplete Linux health response");
        let load: f32 = read()?.parse()?;
        let uptime: f64 = read()?.parse()?;
        let total: u64 = read()?.parse()?;
        let available: u64 = read()?.parse()?;
        let disk: u16 = read()?
            .strip_suffix('%')
            .context("Invalid disk usage")?
            .parse()?;
        ensure!(
            read().is_err()
                && total > 0
                && available <= total
                && load.is_finite()
                && load >= 0.
                && uptime.is_finite()
                && uptime >= 0.
                && uptime < u64::MAX as f64,
            "Invalid Linux health response"
        );
        Ok(Self {
            load_one_minute: load,
            uptime_seconds: uptime as u64,
            memory_used_percent: (u128::from(total - available) * 100 / u128::from(total)) as u8,
            root_disk_used_percent: disk,
        })
    }
}

impl SshConnection {
    /// Call from a background worker. The probe uses a separate, non-interactive SSH channel.
    pub fn linux_health(&self) -> Result<LinuxHealth> {
        let output = self.command_output(PROBE, Duration::from_secs(5), 1024)?;
        ensure!(!output.timed_out, "Linux health probe timed out");
        ensure!(!output.truncated, "Linux health response too large");
        ensure!(
            output.exit_status == Some(0),
            "Linux health probe failed. It requires Linux /proc, awk, and df."
        );
        LinuxHealth::parse(&output.stdout)
    }
}

#[cfg(test)]
#[path = "../../tests/unit/ssh_health.rs"]
mod tests;
