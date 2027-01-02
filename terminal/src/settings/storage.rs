use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
};

pub fn directory() -> io::Result<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(|directory| PathBuf::from(directory).join("Relay"))
        .ok_or_else(|| io::Error::other("Windows local application data path is unavailable"))
}

pub fn migrate() -> io::Result<()> {
    let current = directory()?;
    migrate_preferences(&current);
    Ok(())
}

fn migrate_preferences(directory: &std::path::Path) {
    if let Err(error) = crate::preferences::migrate_preferences(directory) {
        eprintln!("Preference migration failed: {error}");
    }
}

pub(crate) fn lock_file(path: &Path) -> io::Result<File> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    let file = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?;
    file.lock()?;
    Ok(file)
}

pub(crate) fn replace_file(
    path: &Path,
    write: impl FnOnce(&mut File) -> gpui_kit::Result<()>,
) -> gpui_kit::Result<()> {
    let parent = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    write(file.as_file_mut())?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

#[cfg(test)]
#[path = "../../../tests/unit/storage.rs"]
mod tests;
