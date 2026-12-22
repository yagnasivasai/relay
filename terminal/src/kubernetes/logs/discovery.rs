//! Pod discovery and the scoped command for a selected container.

use super::worker::clean;
use crate::kubernetes;
use std::{
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Pod {
    pub(super) context: String,
    pub(super) namespace: String,
    pub(super) name: String,
    pub(super) container: String,
}

impl Pod {
    pub(super) fn label(&self) -> String {
        format!(
            "{} / {}/{} / {}",
            self.context, self.namespace, self.name, self.container
        )
    }

    pub(super) fn command(&self, exe: &str, kubeconfig: Option<&str>) -> Command {
        let mut command = kubernetes::command(exe, kubeconfig);
        command.args([
            &format!("--context={}", self.context),
            &format!("--namespace={}", self.namespace),
            "logs",
            "--follow",
            "--tail=100",
            "--timestamps",
            &format!("--container={}", self.container),
            &format!("pod/{}", self.name),
        ]);
        command
    }
}

pub(super) fn valid_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 253
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
}

pub(super) fn parse_pods(context: &str, bytes: &[u8]) -> Vec<Pod> {
    String::from_utf8_lossy(bytes)
        .lines()
        .flat_map(|line| {
            let mut fields = line.split('\t');
            let Some(namespace) = fields.next().filter(|name| valid_name(name)) else {
                return Vec::new();
            };
            let Some(name) = fields.next().filter(|name| valid_name(name)) else {
                return Vec::new();
            };
            fields
                .next()
                .unwrap_or_default()
                .split_ascii_whitespace()
                .filter(|name| valid_name(name))
                .map(|container| Pod {
                    context: context.into(),
                    namespace: namespace.into(),
                    name: name.into(),
                    container: container.into(),
                })
                .collect::<Vec<_>>()
        })
        .take(2000)
        .collect()
}

pub(super) fn discover(
    exe: &str,
    kubeconfig: Option<&str>,
    context: &str,
    namespace: &str,
    cancel: &AtomicBool,
) -> anyhow::Result<Vec<Pod>> {
    let mut command = kubernetes::command(exe, kubeconfig);
    command.args([
        &format!("--context={context}"),
        "--request-timeout=10s",
        "get",
        "pods",
    ]);
    if namespace.is_empty() {
        command.arg("--all-namespaces");
    } else {
        command.arg(format!("--namespace={namespace}"));
    }
    command.args(["-o",r#"jsonpath={range .items[*]}{.metadata.namespace}{"\t"}{.metadata.name}{"\t"}{range .spec.containers[*]}{.name}{" "}{end}{"\n"}{end}"#]);
    let (success, stdout, stderr) =
        kubernetes::capture(&mut command, Duration::from_secs(12), || {
            cancel.load(Ordering::Relaxed)
        })?;
    anyhow::ensure!(
        success,
        "{}",
        clean(&stderr).chars().take(300).collect::<String>()
    );
    Ok(parse_pods(context, &stdout))
}
