use super::*;

#[test]
fn profile_round_trip_keeps_defaults_and_explicit_transport_settings() -> gpui_kit::Result<()> {
    let profile: Profile = toml::from_str(
        r#"
id = "fixture"
name = "Fixture terminal"
cwd = "fixtures"
[env]
TERM = "xterm-256color"
[transport]
type = "local"
command = "cmd.exe"
args = ["/d", "/k"]
"#,
    )?;
    assert_eq!(profile.scrollback, 5_000);
    let serialized = toml::to_string(&profile)?;
    let restored: Profile = toml::from_str(&serialized)?;
    assert_eq!(restored.id, "fixture");
    assert_eq!(restored.name, "Fixture terminal");
    assert_eq!(restored.cwd, Some(PathBuf::from("fixtures")));
    assert_eq!(
        restored.env.get("TERM").map(String::as_str),
        Some("xterm-256color")
    );
    assert_eq!(restored.scrollback, 5_000);
    let (command, args) = restored.command()?;
    assert_eq!(command, "cmd.exe");
    assert_eq!(args, ["/d", "/k"]);
    Ok(())
}

#[test]
fn legacy_profile_loads_its_custom_palette() {
    let dir = tempfile::tempdir().unwrap();
    let scheme_path = dir.path().join("scheme.yaml");
    let scheme = serde_json::json!({
        "foreground": "#ddeeff",
        "background": "#001122",
        "colors": vec!["#123456"; 16],
    });
    std::fs::write(&scheme_path, scheme.to_string()).unwrap();
    let mut profile = Profiles::default().default_profile().clone();
    profile.color_scheme = Some(scheme_path);

    let palette = profile.palette().unwrap();
    assert_eq!(palette.background, Some(0x001122));
    assert_eq!(palette.ansi, [Some(0x123456); 16]);
}

#[test]
fn saved_ssh_profile_rejects_option_like_hosts() {
    let source = r#"
id = "remote"
name = "Remote"
[transport]
type = "ssh"
host = "host.example"
user = "tester"
port = 2222
host_key_sha256 = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
identity_file = "id_ed25519"
"#;
    let parse_ssh = |source: &str| {
        let profile = toml::from_str::<Profile>(source).unwrap();
        let Transport::Ssh(ssh) = profile.transport else {
            panic!("Expected SSH profile")
        };
        ssh
    };
    let ssh = parse_ssh(source);
    ssh.validate().unwrap();
    let options = ssh.options("test");
    assert_eq!(options.port, 2222);
    assert_eq!(options.user, "tester");
    assert_eq!(options.identity_file, Some(PathBuf::from("id_ed25519")));

    let invalid = parse_ssh(&source.replace("host.example", "-oProxyCommand=invalid"));
    assert!(invalid.validate().is_err());
}
