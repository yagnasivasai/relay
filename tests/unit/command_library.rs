use super::{MY_COMMANDS, entries, expand, matches, parameters, powershell_payload};
use base64::{Engine, engine::general_purpose::STANDARD};

#[test]
fn command_library_filters_built_ins_and_saved_commands() {
    let saved = ["docker inspect web".to_owned(), "Get-Date".to_owned()];
    let commands: Vec<_> = entries(&saved).collect();
    let filtered: Vec<_> = commands
        .iter()
        .filter(|entry| matches(entry, "DOCKER logs", Some("Docker")))
        .collect();
    assert_eq!(filtered.len(), 1);
    assert_eq!(
        filtered[0].template,
        "docker logs -f --tail 100 {{container}}"
    );
    assert_eq!(
        commands
            .iter()
            .filter(|entry| matches(entry, "", Some(MY_COMMANDS)))
            .count(),
        saved.len()
    );
    assert!(
        !commands
            .iter()
            .any(|entry| matches(entry, "docker", Some("Git")))
    );
}

#[test]
fn command_library_requires_safe_values_for_each_distinct_parameter() {
    let template = "docker inspect {{container}} {{other}} {{container}}";
    assert_eq!(parameters(template).unwrap(), ["container", "other"]);
    assert_eq!(
        expand(template, |name| match name {
            "container" => Some("web-1"),
            "other" => Some("my-app:latest"),
            _ => None,
        })
        .unwrap(),
        "docker inspect web-1 my-app:latest web-1"
    );
    for value in ["", "--help", "a; whoami", "$(whoami)", "a\r\nwhoami", "x y"] {
        assert!(expand("docker inspect {{container}}", |_| Some(value)).is_err());
    }
    assert!(expand("docker inspect {{container}}", |_| None).is_err());
    assert!(parameters("docker inspect {{container").is_err());
    assert!(parameters("whoami\nwhoami").is_err());
}

#[test]
fn command_library_encodes_local_powershell_commands_without_argument_splitting() {
    let command = "Write-Output 'Résumé and \"quotes\"'";
    let payload = STANDARD.decode(powershell_payload(command)).unwrap();
    let (pairs, remainder) = payload.as_chunks::<2>();
    assert!(
        remainder.is_empty(),
        "UTF-16 payload must contain complete code units"
    );
    let decoded = String::from_utf16(
        &pairs
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect::<Vec<_>>(),
    )
    .unwrap();
    assert_eq!(decoded, command);
}

#[test]
fn command_library_edits_and_deletes_saved_commands_on_disk() {
    use crate::terminal_view::commands::change_saved_snippet;

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("snippets.json");
    crate::write_json(&path, &vec!["Get-Date", "whoami", "git status"]).unwrap();

    let edited = change_saved_snippet(&path, "whoami", Some("hostname")).unwrap();
    assert_eq!(edited, ["Get-Date", "hostname", "git status"]);
    let on_disk: Vec<String> = crate::read_json(&path).unwrap();
    assert_eq!(on_disk, edited);

    let remaining = change_saved_snippet(&path, "hostname", None).unwrap();
    assert_eq!(remaining, ["Get-Date", "git status"]);
    let on_disk: Vec<String> = crate::read_json(&path).unwrap();
    assert_eq!(on_disk, remaining);
}

#[test]
fn command_library_keeps_saved_commands_when_an_edit_is_rejected() {
    use crate::terminal_view::commands::change_saved_snippet;

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("snippets.json");
    let original = vec!["Get-Date", "whoami"];
    crate::write_json(&path, &original).unwrap();

    assert!(change_saved_snippet(&path, "whoami", Some("Get-Date")).is_err());
    assert!(change_saved_snippet(&path, "whoami", Some("hostname\nwhoami")).is_err());
    assert!(change_saved_snippet(&path, "missing", None).is_err());
    assert_eq!(
        change_saved_snippet(&path, "whoami", Some("whoami")).unwrap(),
        original
    );
    assert_eq!(crate::read_json::<Vec<String>>(&path).unwrap(), original);
}
