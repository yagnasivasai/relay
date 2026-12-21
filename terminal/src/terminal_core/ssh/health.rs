use super::*;
use std::str;

const PROBE: &str = r#"LC_ALL=C; export LC_ALL
printf '%s
' 'RELAY_HEALTH_V1'
if IFS=' ' read -r uptime rest < /proc/uptime; then printf 'uptime %s
' "$uptime"; fi
if IFS=' ' read -r load rest < /proc/loadavg; then printf 'load %s
' "$load"; fi
if command -v awk >/dev/null 2>&1; then
    if [ -r /proc/meminfo ]; then
        awk '/^MemTotal:/ { total = $2 }
             /^MemAvailable:/ { available = $2; found = 1 }
             END { if (total && found) print "memory", total, available }' /proc/meminfo
    fi
    if [ -r /proc/stat ]; then
        awk '/^cpu / {
            printf "cpu"
            for (i = 2; i <= 9; i++) printf " %s", (i <= NF ? $i : "0")
            printf "\n"; exit
        }' /proc/stat
    fi
    if [ -r /proc/net/dev ]; then
        awk -F: 'BEGIN { print "network" }
                 NR > 2 {
                     name = $1; gsub(/^[[:space:]]+|[[:space:]]+$/, "", name)
                     if (name != "lo") {
                         line = $2; sub(/^[[:space:]]+/, "", line)
                         split(line, counter, /[[:space:]]+/)
                         print "interface", name, counter[1], counter[9]
                     }
                 }' /proc/net/dev
    fi
    if command -v df >/dev/null 2>&1; then
        df -P / | awk 'NR == 2 && $5 ~ /^[0-9]+%$/ { print "disk", $5 }'
    fi
fi
printf '%s
' 'RELAY_HEALTH_END'
"#;

#[derive(Clone, Debug, PartialEq)]
pub struct LinuxHealth {
    pub load_one_minute: Option<f32>,
    pub uptime_seconds: u64,
    pub memory_used_percent: Option<u8>,
    pub root_disk_used_percent: Option<u16>,
    uptime: f64,
    cpu: Option<(u64, u64)>,
    interfaces: Option<Vec<(String, u64, u64)>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LinuxRates {
    pub cpu_percent: Option<f64>,
    pub network_bytes_per_second: Option<(f64, f64)>,
}

impl LinuxHealth {
    fn parse(bytes: &[u8]) -> Result<Self> {
        let mut records = str::from_utf8(bytes)?
            .lines()
            .skip_while(|line| line.trim() != "RELAY_HEALTH_V1");
        ensure!(
            records.next().is_some(),
            "Remote command did not return Linux health data"
        );
        let mut uptime = None;
        let mut load = None;
        let mut memory = None;
        let mut disk = None;
        let mut cpu = None;
        let mut interfaces = None::<Vec<(String, u64, u64)>>;
        let mut finished = false;
        for line in records {
            let mut fields = line.split_ascii_whitespace();
            match fields.next() {
                Some("RELAY_HEALTH_END") => {
                    finished = true;
                    break;
                }
                Some("uptime") => {
                    uptime = fields.next().and_then(|value| value.parse::<f64>().ok())
                }
                Some("load") => {
                    load = fields
                        .next()
                        .and_then(|value| value.parse::<f32>().ok())
                        .filter(|value| value.is_finite() && *value >= 0.)
                }
                Some("memory") => {
                    let total = fields.next().and_then(|value| value.parse::<u64>().ok());
                    let available = fields.next().and_then(|value| value.parse::<u64>().ok());
                    memory = total.zip(available).and_then(|(total, available)| {
                        (total > 0 && available <= total).then(|| {
                            (u128::from(total - available) * 100 / u128::from(total)) as u8
                        })
                    });
                }
                Some("disk") => {
                    disk = fields
                        .next()
                        .and_then(|value| value.strip_suffix('%'))
                        .and_then(|value| value.parse().ok())
                }
                Some("cpu") => {
                    let mut ticks = [0_u64; 8];
                    if ticks.iter_mut().all(|value| {
                        fields
                            .next()
                            .and_then(|field| field.parse().ok())
                            .is_some_and(|field| {
                                *value = field;
                                true
                            })
                    }) {
                        cpu = ticks
                            .into_iter()
                            .try_fold(0_u64, u64::checked_add)
                            .zip(ticks[3].checked_add(ticks[4]));
                    }
                }
                Some("network") => interfaces = Some(Vec::new()),
                Some("interface") => {
                    let counters = fields
                        .next()
                        .zip(fields.next().and_then(|value| value.parse().ok()))
                        .zip(fields.next().and_then(|value| value.parse().ok()));
                    if let (Some(list), Some(((name, rx), tx))) = (&mut interfaces, counters) {
                        list.push((name.to_owned(), rx, tx));
                    } else {
                        interfaces = None;
                    }
                }
                _ => {}
            }
        }
        ensure!(finished, "Incomplete Linux health response");
        let uptime = uptime
            .filter(|value| value.is_finite() && *value >= 0. && *value < u64::MAX as f64)
            .context("Could not read /proc/uptime on the SSH host")?;
        if let Some(list) = &mut interfaces {
            list.sort_unstable_by(|a, b| a.0.cmp(&b.0));
            if list.windows(2).any(|pair| pair[0].0 == pair[1].0) {
                interfaces = None;
            }
        }
        Ok(Self {
            load_one_minute: load,
            uptime_seconds: uptime as u64,
            memory_used_percent: memory,
            root_disk_used_percent: disk,
            uptime,
            cpu,
            interfaces,
        })
    }

    pub fn cpu_available(&self) -> bool {
        self.cpu.is_some()
    }

    pub fn network_available(&self) -> bool {
        self.interfaces.is_some()
    }

    pub fn rates_since(&self, previous: &Self) -> LinuxRates {
        let interval = self.uptime - previous.uptime;
        if interval <= 0. {
            return LinuxRates::default();
        }
        let cpu_percent = (|| {
            let (total, idle) = self.cpu?;
            let (old_total, old_idle) = previous.cpu?;
            let total = total.checked_sub(old_total)?;
            let idle = idle.checked_sub(old_idle)?;
            (total != 0 && idle <= total).then(|| (total - idle) as f64 * 100. / total as f64)
        })();
        let network_bytes_per_second = (|| {
            let interfaces = self.interfaces.as_ref()?;
            let previous = previous.interfaces.as_ref()?;
            if interfaces.len() != previous.len() {
                return None;
            }
            let (rx, tx) = interfaces.iter().zip(previous).try_fold(
                (0_u64, 0_u64),
                |(rx, tx), (current, old)| {
                    (current.0 == old.0).then_some(())?;
                    Some((
                        rx.checked_add(current.1.checked_sub(old.1)?)?,
                        tx.checked_add(current.2.checked_sub(old.2)?)?,
                    ))
                },
            )?;
            Some((rx as f64 / interval, tx as f64 / interval))
        })();
        LinuxRates {
            cpu_percent,
            network_bytes_per_second,
        }
    }
}

fn decode_probe(output: CommandOutput) -> Result<LinuxHealth> {
    ensure!(!output.timed_out, "Linux health probe timed out");
    ensure!(!output.truncated, "Linux health response too large");
    // Startup chatter is ignored by the framed parser. Use only a short,
    // printable stderr excerpt when a shell or SSH policy rejects the probe.
    let detail: String = String::from_utf8_lossy(&output.stderr)
        .split_whitespace()
        .take(12)
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .take(180)
        .collect();
    if let Some(code) = output.exit_status.filter(|&code| code != 0) {
        if detail.is_empty() {
            bail!("Linux health command exited with status {code}");
        }
        bail!("Linux health command exited with status {code}: {detail}");
    }
    match LinuxHealth::parse(&output.stdout) {
        Ok(sample) => Ok(sample),
        Err(error) if !detail.is_empty() => bail!("{error}: {detail}"),
        Err(error) => Err(error),
    }
}

impl SshConnection {
    /// Call from a background worker. The probe uses a separate, non-interactive SSH channel.
    pub fn linux_health(&self) -> Result<LinuxHealth> {
        let command = format!("exec /bin/sh -c '{}'", PROBE.replace('\'', "'\\''"));
        decode_probe(self.command_output(&command, Duration::from_secs(5), 16 * 1024)?)
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/terminal_core/ssh_health.rs"]
mod tests;
