//! Shared JSON preference reads and atomic writes.

use crate::*;

pub(crate) const MOTION_PREFERENCE: &str = "reduce-motion.json";
pub(crate) const TAB_ANIMATION_PREFERENCE: &str = "tab-animation.json";

pub(crate) fn preference_path(file: &str) -> gpui_kit::Result<PathBuf> {
    Ok(storage::directory()?.join(file))
}

pub(crate) fn read_json<T: serde::de::DeserializeOwned + Default>(
    path: &std::path::Path,
) -> gpui_kit::Result<T> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(serde_json::from_str(&text)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn write_json(
    path: &std::path::Path,
    state: &impl serde::Serialize,
) -> gpui_kit::Result<()> {
    let parent = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(file.as_file_mut(), state)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}
