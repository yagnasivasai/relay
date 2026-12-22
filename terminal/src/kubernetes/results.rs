//! Kubernetes check results, status, and pod table projection.

use super::presets::{POD_ERROR_REASONS, container_statuses};
use serde_json::Value;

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

pub(super) fn pod_rows(items: &[Value]) -> Vec<PodRow> {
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
