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

const PROFILE_PREFIX: &str = "builtin-kubernetes:";
const CONTEXT_ENV: &str = "RELAY_KUBERNETES_CONTEXT";
const EXECUTABLE_ENV: &str = "RELAY_KUBECTL_EXECUTABLE";
pub(crate) const DEFAULT_EXECUTABLE: &str = "kubectl.exe";
pub(crate) const EXECUTABLE_PREFERENCE: &str = "kubectl-executable.json";

fn command(executable: &str) -> Command {
    let mut command = Command::new(executable);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command
}

pub(crate) fn contexts(executable: &str) -> Result<Vec<String>> {
    let output = command(executable)
        .args([
            "config",
            "view",
            "-o",
            "go-template={{range .contexts}}{{printf \"%s%c\" .name 0}}{{end}}",
        ])
        .output()
        .with_context(|| {
            format!(
                "Could not start {executable}. Use Choose kubectl.exe to select the executable."
            )
        })?;
    if !output.status.success() {
        bail!("kubectl could not read the kubeconfig ({}).", output.status);
    }
    let names = String::from_utf8(output.stdout).context("kubectl returned invalid UTF-8")?;
    let mut contexts: Vec<_> = names
        .split('\0')
        .filter(|name| valid_context(name))
        .map(str::to_owned)
        .collect();
    contexts.sort_unstable();
    Ok(contexts)
}

#[derive(Clone, Copy)]
pub(crate) enum Preset {
    Api,
    Nodes,
    Deployments,
    Pods,
    Events,
}

impl Preset {
    pub(crate) const ALL: [Self; 5] = [
        Self::Api,
        Self::Nodes,
        Self::Deployments,
        Self::Pods,
        Self::Events,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Api => "API readiness",
            Self::Nodes => "Node readiness",
            Self::Deployments => "Deployment availability",
            Self::Pods => "Pod issues",
            Self::Events => "Warning events",
        }
    }

    pub(crate) fn args(self) -> &'static [&'static str] {
        match self {
            Self::Api => &["get", "--raw=/readyz"],
            Self::Nodes => &["get", "nodes", "-o", "json"],
            Self::Deployments => &["get", "deployments", "-A", "-o", "json"],
            Self::Pods => &["get", "pods", "-A", "-o", "json"],
            Self::Events => &[
                "get",
                "events",
                "-A",
                "--field-selector=type=Warning",
                "-o",
                "json",
            ],
        }
    }

    fn summarize(self, output: &str) -> Result<(String, bool)> {
        if matches!(self, Self::Api) {
            return Ok(("API server is ready".into(), false));
        }
        let response: Value =
            serde_json::from_str(output).context("Could not read kubectl JSON")?;
        let items = response["items"]
            .as_array()
            .context("kubectl response has no item list")?;
        let total = items.len();
        let ready = |item: &Value| {
            item.pointer("/status/conditions")
                .and_then(Value::as_array)
                .is_some_and(|conditions| {
                    conditions.iter().any(|condition| {
                        condition["type"] == "Ready" && condition["status"] == "True"
                    })
                })
        };
        let (summary, issues) = match self {
            Self::Api => unreachable!(),
            Self::Nodes => {
                let ready = items.iter().filter(|item| ready(item)).count();
                (format!("{ready}/{total} nodes ready"), total - ready)
            }
            Self::Deployments => {
                let issues = items
                    .iter()
                    .filter(|item| {
                        item.pointer("/status/availableReplicas")
                            .and_then(Value::as_u64)
                            .unwrap_or(0)
                            < item
                                .pointer("/spec/replicas")
                                .and_then(Value::as_u64)
                                .unwrap_or(1)
                    })
                    .count();
                (
                    format!("{issues}/{total} deployments below desired availability"),
                    issues,
                )
            }
            Self::Pods => {
                let issues = items
                    .iter()
                    .filter(
                        |item| match item.pointer("/status/phase").and_then(Value::as_str) {
                            Some("Succeeded") => false,
                            Some("Running") => !ready(item),
                            _ => true,
                        },
                    )
                    .count();
                (format!("{issues}/{total} pods need attention"), issues)
            }
            Self::Events => (
                format!("{total} warning events retained by the cluster"),
                total,
            ),
        };
        Ok((summary, issues > 0))
    }
}

#[derive(Clone)]
pub(crate) enum RunPlan {
    Health,
    Preset(Preset),
    Custom { args: Vec<String>, scope: String },
}

impl RunPlan {
    pub(crate) fn label(&self) -> &str {
        match self {
            Self::Health => "Quick health",
            Self::Preset(preset) => preset.label(),
            Self::Custom { .. } => "Custom command",
        }
    }

    pub(crate) fn scope(&self) -> &str {
        match self {
            Self::Health | Self::Preset(Preset::Deployments | Preset::Pods | Preset::Events) => {
                "All namespaces for namespaced resources"
            }
            Self::Preset(_) => "Cluster-wide",
            Self::Custom { scope, .. } => scope,
        }
    }
}

pub(crate) const CUSTOM_SYNTAX: &str = "Use get or describe with a resource and optional name, -A or -n NAMESPACE, and for get, -o wide|json|yaml|name.";

pub(crate) fn custom_plan(input: &str) -> Result<RunPlan> {
    let mut tokens = input.split_whitespace().peekable();
    if matches!(tokens.peek(), Some(&"kubectl" | &"kubectl.exe")) {
        tokens.next();
    }
    let Some(verb @ ("get" | "describe")) = tokens.next() else {
        bail!("{CUSTOM_SYNTAX}");
    };
    let word = |value: &str| {
        value.starts_with(|c: char| c.is_ascii_alphanumeric())
            && value
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
    };
    let Some(resource) = tokens.next().filter(|resource| {
        resource
            .split_once('/')
            .map_or_else(|| word(resource), |(kind, name)| word(kind) && word(name))
    }) else {
        bail!("{CUSTOM_SYNTAX}");
    };
    let mut args = vec![verb.to_owned(), resource.to_owned()];
    if !resource.contains('/') && tokens.peek().is_some_and(|name| word(name)) {
        args.push(tokens.next().unwrap().to_owned());
    }
    let mut scope = None;
    let mut output = false;
    while let Some(flag) = tokens.next() {
        match flag {
            "-A" | "--all-namespaces" if scope.is_none() => {
                args.push("-A".into());
                scope = Some("All namespaces for namespaced resources".into());
            }
            "-n" | "--namespace" if scope.is_none() => {
                let namespace = tokens
                    .next()
                    .filter(|namespace| word(namespace))
                    .context(CUSTOM_SYNTAX)?;
                args.push(format!("--namespace={namespace}"));
                scope = Some(format!("Namespace {namespace}"));
            }
            "-o" | "--output" if verb == "get" && !output => {
                let format = tokens
                    .next()
                    .filter(|value| matches!(*value, "wide" | "json" | "yaml" | "name"))
                    .context(CUSTOM_SYNTAX)?;
                args.push(format!("--output={format}"));
                output = true;
            }
            _ => bail!("{CUSTOM_SYNTAX}"),
        }
    }
    Ok(RunPlan::Custom {
        args,
        scope: scope.unwrap_or_else(|| "Each context’s default namespace".into()),
    })
}

pub(crate) struct CheckResult {
    pub(crate) label: &'static str,
    pub(crate) command: String,
    pub(crate) summary: String,
    pub(crate) output: String,
    pub(crate) failed: bool,
    pub(crate) issues: bool,
}

pub(crate) fn run(executable: &str, context: &str, plan: &RunPlan) -> Vec<CheckResult> {
    let run_preset = |preset: Preset| run_check(executable, context, preset.args(), Some(preset));
    match plan {
        RunPlan::Health => Preset::ALL.into_iter().map(run_preset).collect(),
        RunPlan::Preset(preset) => vec![run_preset(*preset)],
        RunPlan::Custom { args, .. } => {
            let args: Vec<_> = args.iter().map(String::as_str).collect();
            vec![run_check(executable, context, &args, None)]
        }
    }
}

fn run_check(
    executable: &str,
    context: &str,
    args: &[&str],
    preset: Option<Preset>,
) -> CheckResult {
    let mut result = CheckResult {
        label: preset.map_or("Custom command", Preset::label),
        command: format!(
            "kubectl --context={context:?} --request-timeout=15s {}",
            args.join(" ")
        ),
        summary: String::new(),
        output: String::new(),
        failed: true,
        issues: false,
    };
    let (success, stdout, stderr) = match capture(executable, context, args) {
        Ok(output) => output,
        Err(error) => {
            result.summary = error.to_string();
            return result;
        }
    };
    if success {
        let summary = preset.map_or_else(
            || Ok(("Completed".into(), false)),
            |preset| preset.summarize(&stdout),
        );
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
        } else if diagnostic.contains("timeout") || diagnostic.contains("deadline exceeded") {
            "Request timed out"
        } else {
            "kubectl failed"
        }
        .into();
    }
    for text in [&stdout, &stderr] {
        if !text.is_empty() {
            result.output.extend(
                text.chars()
                    .take(8000)
                    .filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t')),
            );
            if text.chars().nth(8000).is_some() {
                result.output.push_str("\n… output truncated");
            }
            result.output.push('\n');
        }
    }
    result
}

fn capture(executable: &str, context: &str, args: &[&str]) -> Result<(bool, String, String)> {
    let mut stdout = tempfile::tempfile()?;
    let mut stderr = tempfile::tempfile()?;
    let mut child = command(executable)
        .arg(format!("--context={context}"))
        .arg("--request-timeout=15s")
        .args(args)
        .stdin(Stdio::null())
        .stdout(stdout.try_clone()?)
        .stderr(stderr.try_clone()?)
        .spawn()
        .context("Could not start kubectl")?;
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < Duration::from_secs(25) => {
                thread::sleep(Duration::from_millis(50));
            }
            wait => {
                let _ = child.kill();
                let _ = child.wait();
                wait.context("Could not wait for kubectl")?;
                bail!("kubectl timed out after 25 seconds");
            }
        }
    };
    fn read_capture(file: &mut File, limit: u64) -> Result<String> {
        file.rewind()?;
        let mut bytes = Vec::new();
        file.take(limit).read_to_end(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
    Ok((
        status.success(),
        read_capture(&mut stdout, 16 * 1024 * 1024)?,
        read_capture(&mut stderr, 32 * 1024)?,
    ))
}

fn valid_context(name: &str) -> bool {
    !name.is_empty()
        && !name.chars().any(char::is_control)
        && !name.contains('"')
        && !name.ends_with('\\')
}

pub(crate) fn saved_profile(id: &str, executable: &str) -> Option<Profile> {
    let context = id.strip_prefix(PROFILE_PREFIX)?;
    valid_context(context).then(|| profile(context, executable))
}

pub(crate) fn profile(context: &str, executable: &str) -> Profile {
    let script = concat!(
        "function global:kubectl { ",
        "if (-not $env:RELAY_KUBERNETES_CONTEXT) { throw 'Kubernetes context is missing' }; ",
        "& $env:RELAY_KUBECTL_EXECUTABLE ('--context=' + $env:RELAY_KUBERNETES_CONTEXT) @args ",
        "}; Write-Host ('Kubernetes context: ' + $env:RELAY_KUBERNETES_CONTEXT)"
    );
    Profile {
        id: format!("{PROFILE_PREFIX}{context}"),
        name: format!("Kubernetes · {context}"),
        cwd: None,
        env: [
            (CONTEXT_ENV.into(), context.into()),
            (EXECUTABLE_ENV.into(), executable.into()),
        ]
        .into(),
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

#[cfg(test)]
#[path = "../tests/unit/kubernetes.rs"]
mod tests;
