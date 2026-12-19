use super::*;

#[test]
fn renaming_and_removing_a_folder_only_changes_folder_membership() -> Result<()> {
    let saved: SavedLogins = toml::from_str(
        r#"
folders = ["Work", "Home"]
hidden_empty_folders = ["Work"]
[[profiles]]
id = "fixture"
name = "Fixture login"
[profiles.transport]
type = "ssh"
host = "fixture.invalid"
user = "example"
[folder_by_login]
fixture = "Work"
"#,
    )?;
    let profile = toml::to_string(&saved.profiles[0])?;
    assert!(saved.with_folder_name(Some("Work"), "home").is_err());

    let renamed = saved.with_folder_name(Some("Work"), "Production")?;
    assert_eq!(renamed.folders, ["Production", "Home"]);
    assert_eq!(renamed.folder_for("fixture"), Some("Production"));
    assert!(renamed.hides_empty_folder("Production"));
    assert!(!renamed.hides_empty_folder("Work"));
    assert_eq!(toml::to_string(&renamed.profiles[0])?, profile);

    let removed = renamed.without_folder("Production");
    assert_eq!(removed.folders, ["Home"]);
    assert_eq!(removed.folder_for("fixture"), None);
    assert!(!removed.hides_empty_folder("Production"));
    assert_eq!(toml::to_string(&removed.profiles[0])?, profile);
    Ok(())
}

#[test]
fn a_legacy_custom_default_merges_into_the_builtin_folder() -> Result<()> {
    let mut saved: SavedLogins = toml::from_str(
        r#"
profiles = []
folders = ["default", "Work"]
hidden_empty_folders = ["default", "Work"]
[folder_by_login]
first = "default"
second = "Work"
"#,
    )?;
    saved.merge_default_folder();
    assert_eq!(saved.folders, ["Work"]);
    assert!(!saved.folder_by_login.contains_key("first"));
    assert_eq!(saved.folder_for("second"), Some("Work"));
    assert_eq!(saved.hidden_empty_folders, BTreeSet::from(["Work".into()]));
    assert!(saved.with_folder_name(None, "Default").is_err());
    Ok(())
}
