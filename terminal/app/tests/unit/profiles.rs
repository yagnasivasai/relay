use super::*;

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
