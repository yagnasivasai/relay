use super::*;

#[test]
fn yaml_profiles_resolve_a_relative_palette() {
    let dir = tempfile::tempdir().unwrap();
    let profile_path = dir.path().join("profiles.yaml");
    let scheme_path = dir.path().join("scheme.json");
    let scheme = serde_json::json!({
        "name": "Sample",
        "background": "#001122",
        "foreground": "#ddeeff",
        "cursor": "#ff0000",
        "colors": vec!["#123456"; 16],
    });
    std::fs::write(scheme_path, scheme.to_string()).unwrap();
    std::fs::write(
        &profile_path,
        r#"
default_profile: local
profiles:
  - id: local
    name: Local
    color_scheme: scheme.json
    transport:
      type: local
      command: cmd.exe
"#,
    )
    .unwrap();
    let profiles = Profiles::load(&profile_path).unwrap();
    let palette = profiles.default_profile().palette().unwrap();
    assert_eq!(palette.background, Some(0x001122));
    assert_eq!(palette.ansi, [Some(0x123456); 16]);
}

#[test]
fn toml_profiles_support_ssh_and_reject_option_like_hosts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profiles.toml");
    let source = r#"
default_profile = "remote"
[[profiles]]
id = "remote"
name = "Remote"
[profiles.transport]
type = "ssh"
host = "host.example"
user = "tester"
port = 2222
host_key_sha256 = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
identity_file = "id_ed25519"
"#;
    std::fs::write(&path, source).unwrap();
    let profiles = Profiles::load(&path).unwrap();
    let Transport::Ssh(profile) = &profiles.default_profile().transport else {
        panic!("Expected SSH profile")
    };
    assert_eq!(profile.options("test").port, 2222);
    assert_eq!(profile.options("test").user, "tester");
    assert_eq!(
        profile.options("test").identity_file,
        Some(dir.path().join("id_ed25519"))
    );
    std::fs::write(
        &path,
        source.replace("host.example", "-oProxyCommand=invalid"),
    )
    .unwrap();
    assert!(Profiles::load(&path).is_err());
}

const LOCAL_PROFILE: &str = r#"
[[profiles]]
id = "local"
name = "Local"
scrollback = 25000
[profiles.transport]
type = "local"
command = "cmd.exe"
"#;

#[test]
fn profile_loader_rejects_duplicate_ids() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profiles.toml");
    std::fs::write(
        &path,
        format!("default_profile = \"local\"\n{LOCAL_PROFILE}{LOCAL_PROFILE}"),
    )
    .unwrap();
    let error = Profiles::load(&path).err().unwrap();
    assert!(error.to_string().contains("Profile ids must be unique"));
}

#[test]
fn profile_loader_rejects_a_missing_default_profile() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profiles.toml");
    std::fs::write(
        &path,
        format!("default_profile = \"missing\"\n{LOCAL_PROFILE}"),
    )
    .unwrap();
    let error = Profiles::load(&path).err().unwrap();
    assert!(
        error
            .to_string()
            .contains("default_profile must name a configured profile")
    );
}

#[test]
fn profile_loader_enforces_the_scrollback_limit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profiles.toml");
    let source = format!("default_profile = \"local\"\n{LOCAL_PROFILE}");
    std::fs::write(&path, &source).unwrap();
    assert_eq!(
        Profiles::load(&path).unwrap().default_profile().scrollback,
        25_000
    );

    std::fs::write(&path, source.replace("25000", "25001")).unwrap();
    let error = Profiles::load(&path).err().unwrap();
    assert!(error.to_string().contains("25,000-line scrollback limit"));
}
