use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub fn directory() -> io::Result<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(|directory| PathBuf::from(directory).join("Relay"))
        .ok_or_else(|| io::Error::other("Windows local application data path is unavailable"))
}

pub fn migrate() -> io::Result<()> {
    let current = directory()?;
    let legacy = current.with_file_name("Tabby Native");
    migrate_from(&legacy, &current)
}

fn migrate_from(legacy: &Path, current: &Path) -> io::Result<()> {
    for name in [
        "ssh-logins.toml",
        "startup-profile.json",
        "recent-profiles.json",
    ] {
        copy_if_missing(&legacy.join(name), &current.join(name))?;
    }
    let legacy_pins = legacy.join("ec2-host-keys");
    match fs::read_dir(legacy_pins) {
        Ok(entries) => {
            let current_pins = current.join("ec2-host-keys");
            for entry in entries {
                let entry = entry?;
                if entry.file_type()?.is_file()
                    && entry.path().extension().is_some_and(|ext| ext == "pin")
                {
                    copy_if_missing(&entry.path(), &current_pins.join(entry.file_name()))?;
                }
            }
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn copy_if_missing(source: &Path, destination: &Path) -> io::Result<()> {
    if destination.try_exists()? {
        return Ok(());
    }
    match fs::symlink_metadata(source) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    }

    let parent = destination
        .parent()
        .expect("migration destinations have a parent");
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    io::copy(&mut fs::File::open(source)?, file.as_file_mut())?;
    match file.persist_noclobber(destination) {
        Ok(_) => Ok(()),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error.error),
    }
}

#[cfg(test)]
mod tests {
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
}
