//! kubectl execution, context discovery, and launch profiles.

use super::{CheckResult, Preset, RunPlan, results::pod_rows};
use crate::profiles::{Profile, Transport};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::{
    fs::File,
    io::{Read, Seek},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub(crate) const PROFILE_PREFIX: &str = "builtin-kubernetes:";
const CONTEXT_ENV: &str = "RELAY_KUBERNETES_CONTEXT";
const EXECUTABLE_ENV: &str = "RELAY_KUBECTL_EXECUTABLE";
pub(crate) const DEFAULT_EXECUTABLE: &str = "kubectl.exe";
pub(crate) const EXECUTABLE_PREFERENCE: &str = "kubectl-executable.json";
pub(crate) const KUBECONFIG_PREFERENCE: &str = "kubeconfig-files.json";
pub(crate) const CUSTOM_PRESETS_PREFERENCE: &str = "kubernetes-presets.json";

pub(crate) fn join_kubeconfigs(files: &[String]) -> Result<Option<String>> {
    if files.is_empty() {
        return Ok(None);
    }
    let joined = std::env::join_paths(files)
        .context("A kubeconfig path contains a character that cannot be used in KUBECONFIG")?;
    Ok(Some(joined.into_string().map_err(|_| {
        anyhow::anyhow!("A kubeconfig path is not valid Unicode")
    })?))
}

pub(crate) fn command(executable: &str, kubeconfig: Option<&str>) -> Command {
    let mut command = Command::new(executable);
    if let Some(files) = kubeconfig {
        command.env("KUBECONFIG", files);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
}

pub(crate) fn contexts(executable: &str, kubeconfig: Option<&str>) -> Result<Vec<String>> {
    let (success, stdout, stderr) = capture(
        command(executable, kubeconfig).args([
            "config",
            "view",
            "-o",
            "go-template={{range .contexts}}{{printf \"%s%c\" .name 0}}{{end}}",
        ]),
        Duration::from_secs(10),
        || false,
    )
    .with_context(|| format!("Could not load contexts with {executable}"))?;
    if !success {
        let detail: String = String::from_utf8_lossy(&stderr)
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(400)
            .collect();
        bail!("kubectl could not read the kubeconfig. {detail}");
    }
    let names = String::from_utf8(stdout).context("kubectl returned invalid UTF-8")?;
    if !names.is_empty() && !names.ends_with('\0') {
        bail!("kubectl returned an incomplete context list");
    }
    let mut contexts: Vec<_> = names
        .split('\0')
        .filter(|name| valid_context(name))
        .map(str::to_owned)
        .collect();
    contexts.sort_unstable();
    contexts.dedup();
    Ok(contexts)
}

pub(crate) fn run_check(
    executable: &str,
    kubeconfig: Option<&str>,
    context: &str,
    plan: &RunPlan,
    index: usize,
    cancelled: impl Fn() -> bool,
) -> CheckResult {
    let preset = match plan {
        RunPlan::Health => Some(Preset::QUICK[index]),
        RunPlan::Preset(preset) => Some(*preset),
        RunPlan::Custom { .. } => None,
    };
    let custom_args;
    let args = if let RunPlan::Custom { args, .. } = plan {
        custom_args = args.iter().map(String::as_str).collect::<Vec<_>>();
        custom_args.as_slice()
    } else {
        preset.map_or(&[][..], Preset::args)
    };
    let mut result = CheckResult {
        index,
        label: preset.map_or("Custom command", Preset::label),
        command: format!(
            "kubectl --context={context:?} --request-timeout=15s {}",
            args.join(" ")
        ),
        summary: String::new(),
        output: Default::default(),
        failed: true,
        issues: false,
        pods: None,
    };
    let output = capture(
        command(executable, kubeconfig)
            .arg(format!("--context={context}"))
            .arg("--request-timeout=15s")
            .args(args),
        Duration::from_secs(25),
        cancelled,
    );
    let (success, stdout, stderr) = match output {
        Ok(output) => output,
        Err(error) => {
            result.summary = error.to_string();
            return result;
        }
    };
    let stdout = String::from_utf8_lossy(&stdout);
    let stderr = String::from_utf8_lossy(&stderr);
    if success {
        let summary = match preset {
            Some(Preset::Pods) => (|| {
                let response: Value =
                    serde_json::from_str(&stdout).context("Could not read kubectl JSON")?;
                let summary = Preset::Pods.summarize_json(&response)?;
                result.pods = response["items"].as_array().map(|items| pod_rows(items));
                Ok(summary)
            })(),
            Some(preset) => preset.summarize(&stdout),
            None => Ok(("Completed".into(), false)),
        };
        match summary {
            Ok((summary, issues)) => {
                result.summary = summary;
                result.issues = issues;
                result.failed = false;
            }
            Err(error) => result.summary = format!("{error:#}"),
        }
    } else {
        let diagnostic = stderr.to_ascii_lowercase();
        result.summary = if diagnostic.contains("forbidden") {
            "Permission denied"
        } else if diagnostic.contains("unauthorized") || diagnostic.contains("provide credentials")
        {
            "Authentication required"
        } else if args.first() == Some(&"top") && diagnostic.contains("metrics api not available") {
            "Metrics API not available. Check whether metrics-server is installed and ready."
        } else if diagnostic.contains("timeout") || diagnostic.contains("deadline exceeded") {
            "Request timed out"
        } else if diagnostic.contains("the server doesn't have a resource type") {
            "Unknown resource type in this context. Check the command."
        } else {
            "kubectl failed"
        }
        .into();
    }
    result.output = command_output(&stdout, &stderr).into();
    result
}

pub(super) fn command_output(stdout: &str, stderr: &str) -> String {
    let mut output = String::new();
    for text in [stdout, stderr] {
        if !text.is_empty() {
            if !output.is_empty() && !output.ends_with('\n') {
                output.push('\n');
            }
            output.extend(
                text.chars()
                    .filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t')),
            );
        }
    }
    output
}

pub(crate) fn capture(
    command: &mut Command,
    timeout: Duration,
    cancelled: impl Fn() -> bool,
) -> Result<(bool, Vec<u8>, Vec<u8>)> {
    if cancelled() {
        bail!("kubectl stopped");
    }
    let mut stdout = tempfile::tempfile()?;
    let mut stderr = tempfile::tempfile()?;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(stdout.try_clone()?)
        .stderr(stderr.try_clone()?)
        .spawn()
        .context("Could not start kubectl")?;
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if !cancelled() && start.elapsed() < timeout => {
                thread::sleep(Duration::from_millis(50));
            }
            wait => {
                let _ = child.kill();
                let _ = child.wait();
                wait.context("Could not wait for kubectl")?;
                if cancelled() {
                    bail!("kubectl stopped");
                }
                bail!("kubectl timed out after {} seconds", timeout.as_secs());
            }
        }
    };
    fn read_capture(file: &mut File, stream: &str) -> Result<Vec<u8>> {
        const LIMIT: u64 = 16 * 1024 * 1024;
        if file.metadata()?.len() > LIMIT {
            bail!("kubectl {stream} exceeded 16 MiB. Narrow the command and run it again.");
        }
        file.rewind()?;
        let mut bytes = Vec::new();
        file.take(LIMIT).read_to_end(&mut bytes)?;
        Ok(bytes)
    }
    Ok((
        status.success(),
        read_capture(&mut stdout, "stdout")?,
        read_capture(&mut stderr, "stderr")?,
    ))
}

fn valid_context(name: &str) -> bool {
    !name.is_empty()
        && !name.chars().any(char::is_control)
        && !name.contains('"')
        && !name.ends_with('\\')
}

pub(crate) fn saved_profile(
    id: &str,
    executable: &str,
    kubeconfig: Option<&str>,
) -> Option<Profile> {
    let context = id.strip_prefix(PROFILE_PREFIX)?;
    valid_context(context).then(|| profile(context, executable, kubeconfig))
}

pub(crate) fn profile(context: &str, executable: &str, kubeconfig: Option<&str>) -> Profile {
    let script = concat!(
        "function global:kubectl { ",
        "if (-not $env:RELAY_KUBERNETES_CONTEXT) { throw 'Kubernetes context is missing' }; ",
        "& $env:RELAY_KUBECTL_EXECUTABLE ('--context=' + $env:RELAY_KUBERNETES_CONTEXT) @args ",
        "}; Write-Host ('Kubernetes context: ' + $env:RELAY_KUBERNETES_CONTEXT)"
    );
    let mut env: std::collections::HashMap<String, String> = [
        (CONTEXT_ENV.into(), context.into()),
        (EXECUTABLE_ENV.into(), executable.into()),
    ]
    .into();
    if let Some(files) = kubeconfig {
        env.insert("KUBECONFIG".into(), files.into());
    }
    Profile {
        id: format!("{PROFILE_PREFIX}{context}"),
        name: format!("Kubernetes · {context}"),
        cwd: None,
        env,
        color_scheme: None,
        scrollback: 25_000,
        transport: Transport::Local {
            command: "powershell.exe".into(),
            args: ["-NoLogo", "-NoProfile", "-NoExit", "-Command", script]
                .map(str::to_owned)
                .into(),
        },
    }
}
