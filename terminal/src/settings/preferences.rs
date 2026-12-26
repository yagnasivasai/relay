//! Shared JSON preference reads and atomic writes.

use crate::*;

pub(crate) const COMPACT_MODE_PREFERENCE: &str = "compact-mode.json";
pub(crate) const MOTION_PREFERENCE: &str = "reduce-motion.json";
pub(crate) const TAB_ANIMATION_PREFERENCE: &str = "tab-animation.json";
pub(crate) const SETTINGS_SIDEBAR_PREFERENCE: &str = "settings-sidebar-width.json";
pub(crate) const SETTINGS_SIDEBAR_MIN: f32 = 256.;
pub(crate) const SETTINGS_SIDEBAR_MAX: f32 = 380.;

pub(crate) fn load_settings_sidebar_width(path: Option<&std::path::Path>) -> Pixels {
    let width = path
        .and_then(|path| read_json::<Option<f32>>(path).ok().flatten())
        .unwrap_or(SETTINGS_SIDEBAR_MIN);
    px(width.clamp(SETTINGS_SIDEBAR_MIN, SETTINGS_SIDEBAR_MAX))
}

pub(crate) fn save_settings_sidebar_width(
    path: &std::path::Path,
    width: Pixels,
) -> gpui_kit::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    write_json(path, &f32::from(width))
}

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
