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

#[derive(Clone, Copy)]
pub(crate) enum Preset {
    Api,
    Nodes,
    Deployments,
    Pods,
    Events,
    Version,
    PodErrors,
    Restarts,
    Volumes,
    Jobs,
    NodeUsage,
}

const POD_ERROR_REASONS: [&str; 6] = [
    "CrashLoopBackOff",
    "ImagePullBackOff",
    "ErrImagePull",
    "CreateContainerConfigError",
    "CreateContainerError",
    "InvalidImageName",
];
const RESTART_THRESHOLD: u64 = 5;

impl Preset {
    pub(crate) const ALL: [Self; 11] = [
        Self::Api,
        Self::Nodes,
        Self::Deployments,
        Self::Pods,
        Self::Events,
        Self::Version,
        Self::PodErrors,
        Self::Restarts,
        Self::Volumes,
        Self::Jobs,
        Self::NodeUsage,
    ];
    pub(crate) const QUICK: [Self; 5] = [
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
            Self::Version => "Cluster version",
            Self::PodErrors => "Crash and image-pull errors",
            Self::Restarts => "Frequent restarts",
            Self::Volumes => "Unbound volume claims",
            Self::Jobs => "Failed jobs",
            Self::NodeUsage => "Node CPU and memory",
        }
    }

    pub(crate) fn args(self) -> &'static [&'static str] {
        match self {
            Self::NodeUsage => &["top", "nodes", "--no-headers"],
            Self::Version => &["version", "--output=json"],
            Self::PodErrors | Self::Restarts => &["get", "pods", "-A", "-o", "json"],
            Self::Volumes => &["get", "pvc", "-A", "-o", "json"],
            Self::Jobs => &["get", "jobs", "-A", "-o", "json"],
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
        if matches!(self, Self::NodeUsage) {
            return summarize_usage(output);
        }
        let response: Value =
            serde_json::from_str(output).context("Could not read kubectl JSON")?;
        self.summarize_json(&response)
    }

    fn summarize_json(self, response: &Value) -> Result<(String, bool)> {
        if matches!(self, Self::Version) {
            let version = response
                .pointer("/serverVersion/gitVersion")
                .and_then(Value::as_str)
                .context("kubectl response has no server version")?;
            return Ok((format!("Server {version}"), false));
        }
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
            Self::Api | Self::Version | Self::NodeUsage => unreachable!(),
            Self::PodErrors => {
                let issues = items
                    .iter()
                    .filter(|pod| {
                        container_statuses(pod).any(|status| {
                            status
                                .pointer("/state/waiting/reason")
                                .and_then(Value::as_str)
                                .is_some_and(|reason| POD_ERROR_REASONS.contains(&reason))
                        })
                    })
                    .count();
                (
                    format!("{issues}/{total} pods have container start errors"),
                    issues,
                )
            }
            Self::Restarts => {
                let issues = items
                    .iter()
                    .filter(|pod| {
                        container_statuses(pod).any(|status| {
                            status
                                .get("restartCount")
                                .and_then(Value::as_u64)
                                .unwrap_or(0)
                                >= RESTART_THRESHOLD
                        })
                    })
                    .count();
                (
                    format!(
                        "{issues}/{total} pods have a container restarted {RESTART_THRESHOLD}+ times"
                    ),
                    issues,
                )
            }
            Self::Volumes => {
                let issues = items
                    .iter()
                    .filter(|claim| {
                        claim.pointer("/status/phase").and_then(Value::as_str) != Some("Bound")
                    })
                    .count();
                (format!("{issues}/{total} volume claims not bound"), issues)
            }
            Self::Jobs => {
                let issues = items
                    .iter()
                    .filter(|job| {
                        job.pointer("/status/conditions")
                            .and_then(Value::as_array)
                            .is_some_and(|conditions| {
                                conditions.iter().any(|condition| {
                                    condition["type"] == "Failed" && condition["status"] == "True"
                                })
                            })
                    })
                    .count();
                (format!("{issues}/{total} jobs failed"), issues)
            }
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

const USAGE_THRESHOLD: u64 = 85;

fn summarize_usage(output: &str) -> Result<(String, bool)> {
    let percent = |value: &str| {
        value
            .strip_suffix('%')
            .and_then(|number| number.parse::<u64>().ok())
    };
    let (mut nodes, mut unknown) = (0, 0);
    let (mut cpu, mut memory) = ((0, ""), (0, ""));
    for line in output.lines().filter(|line| !line.trim().is_empty()) {
        let columns: Vec<&str> = line.split_whitespace().collect();
        let &[name, _, cpu_percent, _, memory_percent] = columns.as_slice() else {
            bail!("Unexpected kubectl top output");
        };
        nodes += 1;
        match (percent(cpu_percent), percent(memory_percent)) {
            (Some(c), Some(m)) => {
                if c > cpu.0 || cpu.1.is_empty() {
                    cpu = (c, name);
                }
                if m > memory.0 || memory.1.is_empty() {
                    memory = (m, name);
                }
            }
            _ => unknown += 1,
        }
    }
    if nodes == 0 {
        bail!("kubectl top returned no nodes");
    }
    let mut summary = format!("{nodes} nodes");
    if !cpu.1.is_empty() {
        summary.push_str(&format!(
            " · highest CPU {}% ({}) · highest memory {}% ({})",
            cpu.0, cpu.1, memory.0, memory.1
        ));
    }
    if unknown > 0 {
        summary.push_str(&format!(" · {unknown} without metrics"));
    }
    let busy = cpu.0 >= USAGE_THRESHOLD || memory.0 >= USAGE_THRESHOLD;
    Ok((summary, busy || unknown > 0))
}

fn container_statuses(pod: &Value) -> impl Iterator<Item = &Value> {
    ["initContainerStatuses", "containerStatuses"]
        .into_iter()
        .filter_map(|key| {
            pod.pointer(&format!("/status/{key}"))
                .and_then(Value::as_array)
        })
        .flatten()
}

#[derive(Clone)]
pub(crate) enum RunPlan {
    Health,
    Preset(Preset),
    Custom {
        name: Option<String>,
        args: Vec<String>,
        scope: String,
    },
}

impl RunPlan {
    pub(crate) fn check_count(&self) -> usize {
        match self {
            Self::Health => Preset::QUICK.len(),
            Self::Preset(_) | Self::Custom { .. } => 1,
        }
    }

    pub(crate) fn label(&self) -> &str {
        match self {
            Self::Health => "Quick health",
            Self::Preset(preset) => preset.label(),
            Self::Custom { name, .. } => name.as_deref().unwrap_or("Custom command"),
        }
    }

    pub(crate) fn scope(&self) -> &str {
        match self {
            Self::Health
            | Self::Preset(
                Preset::Deployments
                | Preset::Pods
                | Preset::Events
                | Preset::PodErrors
                | Preset::Restarts
                | Preset::Volumes
                | Preset::Jobs,
            ) => "All namespaces for namespaced resources",
            Self::Preset(_) => "Cluster-wide",
            Self::Custom { scope, .. } => scope,
        }
    }
}

#[derive(Clone, serde::Deserialize, serde::Serialize)]
pub(crate) struct CustomPreset {
    pub(crate) name: String,
    pub(crate) command: String,
}

impl CustomPreset {
    pub(crate) fn plan(&self) -> Result<RunPlan> {
        let mut plan = custom_plan(&self.command)?;
        if let RunPlan::Custom { name, .. } = &mut plan {
            *name = Some(self.name.clone());
        }
        Ok(plan)
    }
}

pub(crate) const CUSTOM_SYNTAX: &str = "Use get or describe with a resource and optional name, -A or -n NAMESPACE, and for get, -o wide|json|yaml|name. Or use top nodes, or top pods with optional -A or -n NAMESPACE.";

pub(crate) fn command_suggestion(input: &str) -> Option<String> {
    const VERBS: &[&str] = &["get", "describe", "top"];
    const RESOURCES: &[&str] = &[
        "pods",
        "nodes",
        "namespaces",
        "services",
        "deployments",
        "replicasets",
        "statefulsets",
        "daemonsets",
        "jobs",
        "cronjobs",
        "configmaps",
        "events",
        "secrets",
        "ingresses",
        "persistentvolumes",
        "persistentvolumeclaims",
    ];
    const ALIASES: &[&str] = &[
        "po", "no", "ns", "svc", "deploy", "rs", "sts", "ds", "cj", "cm", "ev", "ing", "pv", "pvc",
    ];
    let mut tokens: Vec<_> = input.split_whitespace().collect();
    let start = usize::from(matches!(tokens.first(), Some(&"kubectl" | &"kubectl.exe")));
    let verb = *tokens.get(start)?;
    let resource = *tokens.get(start + 1)?;
    let replacement;
    if VERBS.contains(&verb) {
        let (kind, name) = resource.split_once('/').unwrap_or((resource, ""));
        if !kind.bytes().all(|byte| byte.is_ascii_alphanumeric())
            || (resource.contains('/') && name.is_empty())
            || ALIASES.contains(&kind)
            || RESOURCES
                .iter()
                .any(|plural| *plural == kind || plural.strip_suffix('s') == Some(kind))
            || matches!(kind, "ingress" | "namespace" | "endpoints" | "endpoint")
        {
            return None;
        }
        let candidates = if verb == "top" {
            &RESOURCES[..2]
        } else {
            RESOURCES
        };
        let corrected = unique_typo(kind, candidates)?;
        replacement = if name.is_empty() {
            corrected.to_owned()
        } else {
            format!("{corrected}/{name}")
        };
        tokens[start + 1] = &replacement;
    } else {
        tokens[start] = unique_typo(verb, VERBS)?;
    }
    let suggestion = tokens.join(" ");
    custom_plan(&suggestion).ok().map(|_| suggestion)
}

fn unique_typo<'a>(word: &str, candidates: &'a [&str]) -> Option<&'a str> {
    let mut matches = candidates.iter().copied().filter(|candidate| {
        let left = word.as_bytes();
        let right = candidate.as_bytes();
        let prefix = left.iter().zip(right).take_while(|(a, b)| a == b).count();
        match (&left[prefix..], &right[prefix..]) {
            ([a, b, tail_a @ ..], [c, d, tail_b @ ..]) if a == d && b == c && tail_a == tail_b => {
                true
            }
            ([_, tail_a @ ..], [_, tail_b @ ..]) if tail_a == tail_b => true,
            (a, [_, tail @ ..]) | ([_, tail @ ..], a) => a == tail,
            _ => false,
        }
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

pub(crate) fn custom_plan(input: &str) -> Result<RunPlan> {
    let mut tokens = input.split_whitespace().peekable();
    if matches!(tokens.peek(), Some(&"kubectl" | &"kubectl.exe")) {
        tokens.next();
    }
    let Some(verb @ ("get" | "describe" | "top")) = tokens.next() else {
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
    let top_nodes = verb == "top" && matches!(resource, "node" | "nodes" | "no");
    if verb == "top" && !(top_nodes || matches!(resource, "pod" | "pods" | "po")) {
        bail!("{CUSTOM_SYNTAX}");
    }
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
    if top_nodes && scope.is_some() {
        bail!("{CUSTOM_SYNTAX}");
    }
    let default_scope = if top_nodes {
        "Cluster-wide"
    } else {
        "Each context’s default namespace"
    };
    Ok(RunPlan::Custom {
        name: None,
        args,
        scope: scope.unwrap_or_else(|| default_scope.into()),
    })
}

pub(crate) struct CheckResult {
    pub(crate) index: usize,
    pub(crate) label: &'static str,
    pub(crate) command: String,
    pub(crate) summary: String,
    pub(crate) output: gpui_kit::SharedString,
    pub(crate) failed: bool,
    pub(crate) issues: bool,
    pub(crate) pods: Option<Vec<PodRow>>,
}

pub(crate) struct PodRow {
    pub(crate) namespace: String,
    pub(crate) name: String,
    pub(crate) ready: String,
    pub(crate) status: String,
    pub(crate) restarts: u64,
    pub(crate) age: String,
    pub(crate) state: Status,
}

fn pod_rows(items: &[Value]) -> Vec<PodRow> {
    let now = time::OffsetDateTime::now_utc();
    items
        .iter()
        .map(|pod| {
            let metadata = &pod["metadata"];
            let status = &pod["status"];
            let containers = status["containerStatuses"].as_array();
            let ready = containers
                .into_iter()
                .flatten()
                .filter(|container| container["ready"] == true)
                .count();
            let total = pod["spec"]["containers"].as_array().map_or(0, Vec::len);
            let phase = status["phase"].as_str().unwrap_or("Unknown");
            let reason = container_statuses(pod).find_map(|container| {
                container
                    .pointer("/state/waiting/reason")
                    .and_then(Value::as_str)
            });
            let display = if metadata["deletionTimestamp"].is_string() {
                "Terminating"
            } else {
                reason
                    .or_else(|| status["reason"].as_str())
                    .unwrap_or(phase)
            };
            let state = match display {
                "Succeeded" | "Completed" => Status::Ok,
                "Running" if ready == total && total > 0 => Status::Ok,
                "Failed" | "Evicted" | "Error" => Status::Failed,
                reason if POD_ERROR_REASONS.contains(&reason) => Status::Failed,
                _ => Status::Attention,
            };
            let age = metadata["creationTimestamp"]
                .as_str()
                .and_then(|value| {
                    time::OffsetDateTime::parse(
                        value,
                        &time::format_description::well_known::Rfc3339,
                    )
                    .ok()
                })
                .map_or_else(
                    || "—".into(),
                    |created| {
                        let elapsed = (now - created).whole_seconds().max(0);
                        match elapsed {
                            0..60 => format!("{elapsed}s"),
                            60..3600 => format!("{}m", elapsed / 60),
                            3600..86400 => format!("{}h", elapsed / 3600),
                            _ => format!("{}d", elapsed / 86400),
                        }
                    },
                );
            PodRow {
                namespace: metadata["namespace"].as_str().unwrap_or("—").into(),
                name: metadata["name"].as_str().unwrap_or("—").into(),
                ready: format!("{ready}/{total}"),
                status: display.into(),
                restarts: container_statuses(pod)
                    .filter_map(|container| container["restartCount"].as_u64())
                    .sum(),
                age,
                state,
            }
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    Pending,
    Failed,
    Attention,
    Ok,
}

impl Status {
    pub(crate) fn of(checks: Option<&[CheckResult]>) -> Self {
        match checks {
            None => Self::Pending,
            Some(checks) if checks.iter().any(|check| check.failed) => Self::Failed,
            Some(checks) if checks.iter().any(|check| check.issues) => Self::Attention,
            Some(_) => Self::Ok,
        }
    }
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

fn command_output(stdout: &str, stderr: &str) -> String {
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

#[cfg(test)]
#[path = "../tests/unit/kubernetes.rs"]
mod tests;
