use anyhow::{Context, Result, ensure};
use std::net::Ipv4Addr;
use time::{Date, Duration, OffsetDateTime, Time, Weekday};

pub(super) struct Subnet {
    network: u32,
    prefix: u8,
}

fn mask(prefix: u8) -> u32 {
    u32::MAX.checked_shl(u32::from(32 - prefix)).unwrap_or(0)
}

impl Subnet {
    pub(super) fn parse(input: &str) -> Result<Self> {
        let (address, suffix) = input
            .trim()
            .split_once('/')
            .context("Enter an address and prefix or netmask separated by /")?;
        let suffix = suffix.trim();
        let prefix = if suffix.contains('.') {
            let bits = u32::from(suffix.parse::<Ipv4Addr>()?);
            let prefix = bits.leading_ones() as u8;
            ensure!(
                mask(prefix) == bits,
                "Netmask must have contiguous leading ones"
            );
            prefix
        } else {
            suffix.parse::<u8>().context("Invalid prefix length")?
        };
        ensure!(prefix <= 32, "Prefix must be between 0 and 32");
        Ok(Self {
            network: u32::from(address.trim().parse::<Ipv4Addr>()?) & mask(prefix),
            prefix,
        })
    }

    pub(super) fn describe(&self, member: &str, split: &str) -> Result<String> {
        let mask = mask(self.prefix);
        let last = self.network | !mask;
        let edge = u32::from(self.prefix < 31);
        let network = Ipv4Addr::from(self.network);
        let mut result = format!(
            "Network       {network}/{}\nNetmask       {}\nWildcard      {}\nFirst host    {}\nLast host     {}\nBroadcast     {}\nUsable hosts  {}\nKind          {}",
            self.prefix,
            Ipv4Addr::from(mask),
            Ipv4Addr::from(!mask),
            Ipv4Addr::from(self.network + edge),
            Ipv4Addr::from(last - edge),
            if self.prefix < 31 {
                Ipv4Addr::from(last).to_string()
            } else {
                "—".into()
            },
            (1_u64 << (32 - self.prefix)) - 2 * u64::from(edge),
            if network.is_private() && Ipv4Addr::from(last).is_private() {
                "Private"
            } else {
                "Other"
            },
        );
        if !member.trim().is_empty() {
            let address: Ipv4Addr = member
                .trim()
                .parse()
                .context("Invalid membership address")?;
            let inside = u32::from(address) & mask == self.network;
            result.push_str(&format!(
                "\n\n{address} is {} this subnet.",
                if inside { "inside" } else { "outside" }
            ));
        }
        if !split.trim().is_empty() {
            let prefix = split
                .trim()
                .trim_start_matches('/')
                .parse::<u8>()
                .context("Invalid split prefix")?;
            ensure!(
                (self.prefix..=32).contains(&prefix),
                "Split prefix must be between {} and 32",
                self.prefix
            );
            let count = 1_u64 << (prefix - self.prefix);
            ensure!(
                count <= 256,
                "Split would create {count} subnets. Use a shorter split prefix to list up to 256."
            );
            result.push_str(&format!("\n\n{count} subnets"));
            for index in 0..count {
                let address = u64::from(self.network) + (index << (32 - prefix));
                result.push_str(&format!("\n{}/{prefix}", Ipv4Addr::from(address as u32)));
            }
        }
        Ok(result)
    }
}

pub(super) const CRON_PRESETS: [(&str, &str); 7] = [
    ("Every 5 minutes", "*/5 * * * *"),
    ("Every hour", "0 * * * *"),
    ("Daily at 02:30", "30 2 * * *"),
    ("Weekdays at 09:00", "0 9 * * 1-5"),
    ("Sundays at 03:00", "0 3 * * 0"),
    ("First day of the month", "0 0 1 * *"),
    ("At startup", "@reboot"),
];

struct CronField {
    values: u64,
    wildcard: bool,
}

impl CronField {
    fn parse(field: &str, min: u8, max: u8) -> Result<Self> {
        let mut values = 0;
        let number = |text: &str| -> Result<u8> {
            let n = text
                .parse::<u8>()
                .with_context(|| format!("Invalid cron value {text:?}"))?;
            ensure!((min..=max).contains(&n), "{n} is outside {min}–{max}");
            Ok(n)
        };
        for item in field.split(',') {
            let (range, step) = if let Some((range, step)) = item.split_once('/') {
                let step = step.parse::<usize>().context("Invalid cron step")?;
                ensure!(step > 0, "Cron step must be positive");
                ensure!(
                    range == "*" || range.contains('-'),
                    "Cron steps need a range or *"
                );
                (range, step)
            } else {
                (item, 1)
            };
            let (start, end) = match range {
                "*" => (min, max),
                _ => match range.split_once('-') {
                    Some((a, b)) => (number(a)?, number(b)?),
                    None => {
                        let n = number(range)?;
                        (n, n)
                    }
                },
            };
            ensure!(start <= end, "Cron range must be ascending");
            for n in (start..=end).step_by(step) {
                values |= 1_u64 << n;
            }
        }
        Ok(Self {
            values,
            wildcard: field.starts_with('*'),
        })
    }

    fn has(&self, n: u8) -> bool {
        self.values & (1_u64 << n) != 0
    }
}

pub(super) struct Cron {
    minute: CronField,
    hour: CronField,
    day: CronField,
    month: CronField,
    weekday: CronField,
}

impl Cron {
    pub(super) fn parse(input: &str) -> Result<Option<Self>> {
        if input.trim() == "@reboot" {
            return Ok(None);
        }
        let fields = input.split_whitespace().collect::<Vec<_>>();
        let [minute, hour, day, month, weekday] = fields.as_slice() else {
            anyhow::bail!("Enter five cron fields or @reboot");
        };
        Ok(Some(Self {
            minute: CronField::parse(minute, 0, 59)?,
            hour: CronField::parse(hour, 0, 23)?,
            day: CronField::parse(day, 1, 31)?,
            month: CronField::parse(month, 1, 12)?,
            weekday: CronField::parse(weekday, 0, 7)?,
        }))
    }

    fn matches_day(&self, date: Date) -> bool {
        let weekday = date.weekday();
        let day_match = self.day.has(date.day());
        let week_match = self.weekday.has(weekday.number_days_from_sunday())
            || (weekday == Weekday::Sunday && self.weekday.has(7));
        self.month.has(u8::from(date.month()))
            && if self.day.wildcard || self.weekday.wildcard {
                day_match && week_match
            } else {
                day_match || week_match
            }
    }

    pub(super) fn next(&self, after: OffsetDateTime, limit: usize) -> Vec<OffsetDateTime> {
        let mut runs = Vec::new();
        let after = after.to_offset(time::UtcOffset::UTC);
        'days: for offset in 0..=366 * 8 {
            let Some(date) = after.date().checked_add(Duration::days(offset)) else {
                break;
            };
            if !self.matches_day(date) {
                continue;
            }
            for hour in (0..24).filter(|&hour| self.hour.has(hour)) {
                for minute in (0..60).filter(|&minute| self.minute.has(minute)) {
                    let run = date
                        .with_time(Time::from_hms(hour, minute, 0).expect("valid cron time"))
                        .assume_utc();
                    if run > after {
                        if runs.len() == limit {
                            break 'days;
                        }
                        runs.push(run);
                    }
                }
            }
        }
        runs
    }
}
