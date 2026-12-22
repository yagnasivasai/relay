use super::*;

#[test]
fn migration_preserves_existing_data_and_copies_host_pins() -> io::Result<()> {
    let fixture = tempfile::tempdir()?;
    let legacy = fixture.path().join("old");
    let current = fixture.path().join("Relay");
    fs::create_dir_all(legacy.join("ec2-host-keys"))?;
    fs::create_dir_all(&current)?;
    fs::write(legacy.join("ssh-logins.toml"), "old profiles")?;
    fs::write(current.join("ssh-logins.toml"), "current profiles")?;
    fs::write(legacy.join("startup-profile.json"), "startup")?;
    fs::write(legacy.join("ec2-host-keys/host.pin"), "host fingerprint")?;

    migrate_from(&legacy, &current)?;
    migrate_from(&legacy, &current)?;

    assert_eq!(
        fs::read_to_string(current.join("ssh-logins.toml"))?,
        "current profiles"
    );
    assert_eq!(
        fs::read_to_string(legacy.join("ssh-logins.toml"))?,
        "old profiles"
    );
    assert_eq!(
        fs::read_to_string(current.join("startup-profile.json"))?,
        "startup"
    );
    assert_eq!(
        fs::read_to_string(current.join("ec2-host-keys/host.pin"))?,
        "host fingerprint"
    );
    Ok(())
}
