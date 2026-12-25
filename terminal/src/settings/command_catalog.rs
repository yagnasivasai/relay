use anyhow::{Result, ensure};
use regex::Regex;
use std::sync::LazyLock;

use crate::terminal_view::commands::valid_snippet;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Entry {
    pub name: String,
    pub template: String,
    pub group: &'static str,
}

pub(super) const MY_COMMANDS: &str = "My commands";
pub(super) const GROUPS: [&str; 9] = [
    "System",
    "Files and disk",
    "Services",
    "Network",
    "Users",
    "Web server",
    "Docker",
    "Git",
    MY_COMMANDS,
];

const BUILT_INS: &[(&str, &str, &str)] = &[
    ("System", "System information", "systeminfo"),
    ("System", "Running processes", "tasklist"),
    ("Files and disk", "List files", "Get-ChildItem"),
    (
        "Files and disk",
        "File system drives",
        "Get-PSDrive -PSProvider FileSystem",
    ),
    ("Services", "List services", "Get-Service"),
    (
        "Services",
        "Show a service",
        "Get-Service -Name {{service}}",
    ),
    ("Network", "Network configuration", "ipconfig /all"),
    ("Network", "Resolve a hostname", "nslookup {{hostname}}"),
    ("Users", "Current user", "whoami"),
    ("Users", "Local accounts", "net user"),
    (
        "Web server",
        "Fetch response headers",
        "curl.exe --head https://{{hostname}}",
    ),
    ("Docker", "All containers", "docker ps -a"),
    (
        "Docker",
        "Live logs",
        "docker logs -f --tail 100 {{container}}",
    ),
    (
        "Docker",
        "Shell in a container",
        "docker exec -it {{container}} sh",
    ),
    (
        "Docker",
        "Start or update with Compose",
        "docker compose up -d",
    ),
    ("Docker", "Space used by Docker", "docker system df"),
    ("Git", "Working tree status", "git status --short"),
    ("Git", "Recent commits", "git log -10 --oneline"),
    ("Git", "Local branches", "git branch --list"),
];

pub(super) fn entries(saved: &[String]) -> impl Iterator<Item = Entry> + '_ {
    BUILT_INS
        .iter()
        .map(|&(group, name, template)| Entry {
            name: name.into(),
            template: template.into(),
            group,
        })
        .chain(saved.iter().map(|command| Entry {
            name: command.clone(),
            template: command.clone(),
            group: MY_COMMANDS,
        }))
}

pub(super) fn matches(entry: &Entry, query: &str, group: Option<&str>) -> bool {
    if group.is_some_and(|group| entry.group != group) {
        return false;
    }
    let searchable = format!("{} {} {}", entry.name, entry.template, entry.group).to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|term| searchable.contains(term))
}

static VARIABLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\{\{([a-zA-Z][a-zA-Z0-9_]{0,31})\}\}").expect("valid command parameter grammar")
});

pub(super) fn parameters(template: &str) -> Result<Vec<&str>> {
    ensure!(
        valid_snippet(template),
        "Enter a non-empty, single-line command"
    );
    let mut names = Vec::new();
    let mut end = 0;
    for capture in VARIABLE.captures_iter(template) {
        let full = capture.get(0).expect("whole parameter match");
        let name = capture.get(1).expect("parameter name").as_str();
        ensure!(
            !has_braces(&template[end..full.start()]),
            "Use parameters like {{name}}"
        );
        if !names.contains(&name) {
            names.push(name);
        }
        end = full.end();
    }
    ensure!(
        !has_braces(&template[end..]),
        "Use parameters like {{name}}"
    );
    ensure!(names.len() <= 8, "Use up to eight parameters");
    Ok(names)
}

pub(super) fn expand<'a>(
    template: &str,
    value: impl Fn(&str) -> Option<&'a str>,
) -> Result<String> {
    let names = parameters(template)?;
    for name in names {
        let value = value(name).unwrap_or_default();
        ensure!(
            value.len() <= 255
                && value
                    .as_bytes()
                    .first()
                    .is_some_and(|byte| byte.is_ascii_alphanumeric() || b"._/".contains(byte))
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._/:-".contains(&byte)),
            "Enter a value for {name} using letters, digits, dots, underscores, slashes, colons, or hyphens. A value cannot begin with a hyphen."
        );
    }
    let expanded = VARIABLE.replace_all(template, |capture: &regex::Captures<'_>| {
        value(&capture[1]).unwrap_or_default().to_owned()
    });
    ensure!(
        valid_snippet(&expanded),
        "Expanded command exceeds the input limit"
    );
    Ok(expanded.into_owned())
}

pub(super) fn powershell_payload(command: &str) -> String {
    use base64::{Engine, engine::general_purpose::STANDARD};
    STANDARD.encode(
        command
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>(),
    )
}

fn has_braces(text: &str) -> bool {
    text.contains("{{") || text.contains("}}")
}

#[cfg(test)]
#[path = "../../../tests/unit/command_library.rs"]
mod tests;
