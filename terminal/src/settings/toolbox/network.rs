use anyhow::{Context, Result, ensure};
use std::{
    io::{Read, Write},
    net::IpAddr,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Command, Stdio},
};

pub(super) const METHODS: [&str; 7] = ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];
const OUTPUT_LIMIT: u64 = 128 * 1024;

pub(super) fn diagnostic_args(host: &str, trace: bool) -> Result<Vec<String>> {
    let host = host.trim();
    let dns_name = !host.is_empty()
        && host.len() <= 253
        && host.trim_end_matches('.').split('.').all(|part| {
            let bytes = part.as_bytes();
            bytes.len() <= 63
                && bytes.first().is_some_and(u8::is_ascii_alphanumeric)
                && bytes.last().is_some_and(u8::is_ascii_alphanumeric)
                && bytes
                    .iter()
                    .all(|b| b.is_ascii_alphanumeric() || *b == b'-')
        });
    ensure!(
        host.parse::<IpAddr>().is_ok() || dns_name,
        "Enter one hostname or IP address"
    );
    let flags = if trace {
        ["-d", "-h", "12", "-w", "750"]
    } else {
        ["-n", "4", "-w", "1500", ""]
    };
    Ok(flags
        .into_iter()
        .filter(|flag| !flag.is_empty())
        .chain([host])
        .map(str::to_owned)
        .collect())
}

pub(super) fn diagnostic(host: &str, trace: bool) -> Result<String> {
    let args = diagnostic_args(host, trace)?;
    let mut command = system_command(if trace { "tracert.exe" } else { "ping.exe" })?;
    command.args(args);
    capture(command, None)
}

pub(super) struct Request {
    method: String,
    url: String,
    headers: Vec<String>,
    body: String,
    redirects: bool,
}

impl Request {
    pub(super) fn new(
        method: &str,
        url: &str,
        headers: &str,
        body: &str,
        redirects: bool,
    ) -> Result<Self> {
        let url = url.trim();
        ensure!(METHODS.contains(&method), "Unsupported HTTP method");
        ensure!(
            url.len() <= 8 * 1024 && !url.chars().any(|ch| ch.is_whitespace() || ch.is_control()),
            "Invalid HTTP URL"
        );
        let authority = url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"))
            .and_then(|rest| rest.split(['/', '?', '#']).next())
            .context("Enter an http:// or https:// URL")?;
        ensure!(
            !authority.is_empty() && !authority.contains(['@', '\\']),
            "Enter a host without embedded credentials"
        );
        ensure!(
            headers.len() + body.len() <= 64 * 1024,
            "Request headers and body exceed 64 KiB"
        );
        ensure!(
            !body.contains('\0'),
            "Request body contains a NUL character"
        );
        ensure!(
            !matches!(method, "GET" | "HEAD") || body.is_empty(),
            "{method} requests cannot have a body here"
        );
        let mut parsed = Vec::new();
        for line in headers
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
        {
            let (name, value) = line
                .split_once(':')
                .context("Enter headers as Name: value, one per line")?;
            ensure!(
                !name.is_empty()
                    && name
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric()
                            || b"!#$%&'*+-.^_`|~".contains(&byte)),
                "Invalid HTTP header name"
            );
            ensure!(
                !value.chars().any(|ch| ch.is_control() && ch != '\t'),
                "Invalid HTTP header value"
            );
            parsed.push(format!("{name}: {}", value.trim()));
        }
        ensure!(
            !redirects || parsed.is_empty(),
            "Turn off redirects when sending custom headers"
        );
        Ok(Self {
            method: method.into(),
            url: url.into(),
            headers: parsed,
            body: body.into(),
            redirects,
        })
    }

    pub(super) fn config(&self) -> String {
        let mut config = String::from(
            "silent\nshow-error\ninclude\ngloboff\nmax-time = 20\nconnect-timeout = 5\nmax-filesize = 131072\nproto = \"=http,https\"\n",
        );
        if self.method == "HEAD" {
            config.push_str("head\n");
        } else {
            config.push_str(&format!("request = \"{}\"\n", self.method));
        }
        if self.redirects {
            config.push_str("location\nmax-redirs = 5\n");
            config.push_str(if self.url.starts_with("https://") {
                "proto-redir = \"=https\"\n"
            } else {
                "proto-redir = \"=http,https\"\n"
            });
        }
        config.push_str(&format!("url = {}\n", quote(&self.url)));
        for header in &self.headers {
            config.push_str(&format!("header = {}\n", quote(header)));
        }
        if !self.body.is_empty() {
            config.push_str(&format!("data-raw = {}\n", quote(&self.body)));
        }
        config
    }

    pub(super) fn send(&self) -> Result<String> {
        let mut command = system_command("curl.exe")?;
        command.args(["-q", "--config", "-"]);
        capture(command, Some(&self.config()))
    }
}

fn quote(value: &str) -> String {
    format!(
        "\"{}\"",
        value
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\r', "\\r")
            .replace('\n', "\\n")
            .replace('\t', "\\t")
    )
}

fn system_command(name: &str) -> Result<Command> {
    let root = std::env::var_os("SystemRoot").context("Windows system directory is unavailable")?;
    let mut command = Command::new(PathBuf::from(root).join("System32").join(name));
    command.creation_flags(0x08000000);
    Ok(command)
}

fn capture(mut command: Command, input: Option<&str>) -> Result<String> {
    let mut errors = tempfile::tempfile()?;
    let mut child = command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(errors.try_clone()?)
        .spawn()
        .context("Could not launch the Windows utility")?;
    let result = (|| -> Result<Vec<u8>> {
        if let Some(input) = input {
            child
                .stdin
                .take()
                .context("Missing utility input")?
                .write_all(input.as_bytes())?;
        }
        let mut output = Vec::new();
        child
            .stdout
            .take()
            .context("Missing utility output")?
            .take(OUTPUT_LIMIT + 1)
            .read_to_end(&mut output)?;
        ensure!(
            output.len() as u64 <= OUTPUT_LIMIT,
            "Utility output exceeded 128 KiB"
        );
        Ok(output)
    })();
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    let output = result?;
    std::io::Seek::rewind(&mut errors)?;
    let mut stderr = Vec::new();
    errors.take(4096).read_to_end(&mut stderr)?;
    let stdout = String::from_utf8_lossy(&output);
    let stderr = String::from_utf8_lossy(&stderr);
    Ok(if status.success() {
        stdout.into_owned()
    } else {
        format!("{stdout}\n{stderr}\nUtility exited with {status}")
    })
}
