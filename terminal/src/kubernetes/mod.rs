//! Kubernetes command execution, dashboard, resources, and log streams.

mod client;
pub(crate) mod dashboard;
pub(crate) mod logs;
mod plan;
mod presets;
pub(crate) mod refresh;
pub(crate) mod resources;
mod results;

pub(crate) use client::{
    CUSTOM_PRESETS_PREFERENCE, DEFAULT_EXECUTABLE, EXECUTABLE_PREFERENCE, KUBECONFIG_PREFERENCE,
    PROFILE_PREFIX, capture, command, contexts, join_kubeconfigs, profile, run_check,
    saved_profile,
};
pub(crate) use plan::{CustomPreset, RunPlan, command_suggestion, custom_plan};
pub(crate) use presets::Preset;
pub(crate) use results::{CheckResult, PodRow, Status};

#[cfg(test)]
use client::command_output;
#[cfg(test)]
use results::pod_rows;
#[cfg(test)]
#[path = "../../../tests/unit/app/kubernetes.rs"]
mod tests;
