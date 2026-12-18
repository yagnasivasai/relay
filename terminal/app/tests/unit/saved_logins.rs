use super::*;

#[test]
fn renaming_and_removing_a_folder_only_changes_folder_membership() -> Result<()> {
    let saved: SavedLogins = toml::from_str(
        r#"
folders = ["Work", "Home"]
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
    assert_eq!(toml::to_string(&renamed.profiles[0])?, profile);

    let removed = renamed.without_folder("Production");
    assert_eq!(removed.folders, ["Home"]);
    assert_eq!(removed.folder_for("fixture"), None);
    assert_eq!(toml::to_string(&removed.profiles[0])?, profile);
    Ok(())
}
