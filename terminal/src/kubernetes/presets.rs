//! Built-in Kubernetes checks and their output summaries.

use anyhow::{Context, Result, bail};
use serde_json::Value;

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

pub(super) const POD_ERROR_REASONS: [&str; 6] = [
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

    pub(super) fn summarize(self, output: &str) -> Result<(String, bool)> {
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

    pub(super) fn summarize_json(self, response: &Value) -> Result<(String, bool)> {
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

pub(super) fn container_statuses(pod: &Value) -> impl Iterator<Item = &Value> {
    ["initContainerStatuses", "containerStatuses"]
        .into_iter()
        .filter_map(|key| {
            pod.pointer(&format!("/status/{key}"))
                .and_then(Value::as_array)
        })
        .flatten()
}
