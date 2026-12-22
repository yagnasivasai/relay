//! Read-only Kubernetes command parsing and typo suggestions.

use super::Preset;
use anyhow::{Context, Result, bail};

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
