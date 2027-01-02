//! Shared JSON preference reads and atomic writes.

use crate::*;
use serde_json::{Map, Value};
use std::{fs, io, path::Path};

const SETTINGS: &[&str] = &[
    "quick-switcher.json",
    COMPACT_MODE_PREFERENCE,
    MOTION_PREFERENCE,
    TERMINAL_THEME_PREFERENCE,
    TAB_ANIMATION_PREFERENCE,
    "terminal-font.json",
    "terminal-font-size.json",
    "terminal-layout.json",
    "startup-profile.json",
    "session-logging.json",
    "ssh-session.json",
    "wave-settings.json",
    "kubectl-executable.json",
    "kubeconfig-files.json",
    "hide-empty-default-folder.json",
];
const STATE: &[&str] = &[
    SETTINGS_SIDEBAR_PREFERENCE,
    "recent-profiles.json",
    "command-tabs.json",
    "command-library-layout.json",
    "kubernetes-view.json",
];

fn document(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    if SETTINGS.contains(&name) {
        Some(path.with_file_name("settings.json"))
    } else if STATE.contains(&name) {
        Some(path.with_file_name("state.json"))
    } else {
        None
    }
}

pub(crate) fn load_document(path: &Path) -> gpui_kit::Result<Map<String, Value>> {
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Map::new()),
        Err(e) => Err(e.into()),
    }
}

// Serialize read-modify-write across windows and processes, even when the
// destination itself is replaced by an atomic rename.
fn lock_profile(directory: &Path) -> io::Result<fs::File> {
    storage::lock_file(&directory.join(".preferences.lock"))
}

fn save_document(path: &Path, values: &Map<String, Value>) -> gpui_kit::Result<()> {
    if path.try_exists()? {
        let backup = path.with_extension("json.bak");
        let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
        io::copy(&mut fs::File::open(path)?, file.as_file_mut())?;
        file.as_file().sync_all()?;
        file.persist(backup)?;
    }
    atomic_write(path, values)
}

static MIGRATION: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn take_migration_notes() -> Vec<String> {
    std::mem::take(&mut *MIGRATION.lock().unwrap())
}

pub(crate) fn migrate_preferences(directory: &Path) -> gpui_kit::Result<()> {
    let mut notes = MIGRATION.lock().unwrap();
    if let Err(error) = migrate(directory, &mut notes) {
        notes.push(format!("Migration incomplete: {error}"));
        return Err(error);
    }
    Ok(())
}

const VISIBILITY: &str = "hide-empty-default-folder";
const OLD_FLAGS: &str = "connection-folder-visibility";
const OLD_HIDE: &str = "hide-empty-connection-folders";

fn convert_visibility(dir: &Path, notes: &mut Vec<String>) -> gpui_kit::Result<()> {
    let settings = dir.join("settings.json");
    let state = dir.join("state.json");
    let mut workspace = load_document(&state)?;
    let mut prefs = load_document(&settings)?;
    let archive = dir.join("legacy-preferences");
    for key in [OLD_FLAGS, OLD_HIDE] {
        let name = format!("{key}.json");
        let source = dir.join(&name);
        let mut candidates = Vec::new();
        if let Some(value) = workspace.get(key) {
            candidates.push((false, value.clone()));
        }
        if source.is_file() {
            match serde_json::from_slice(&fs::read(&source)?) {
                Ok(value) => candidates.push((true, value)),
                Err(_) => notes.push(format!("{name}: invalid JSON, left in place.")),
            }
        }
        for (standalone, value) in candidates {
            let hidden = if key == OLD_FLAGS && value.is_object() {
                let flag = |field: &str| value.get(field).map_or(Some(false), Value::as_bool);
                flag("hide_empty_ssh")
                    .zip(flag("hide_empty_ec2"))
                    .map(|(ssh, ec2)| ssh && ec2)
            } else if key == OLD_HIDE {
                value.as_bool()
            } else {
                None
            };
            let Some(hidden) = hidden else {
                notes.push(format!("{name}: invalid visibility value, kept original."));
                continue;
            };
            match prefs.get(VISIBILITY) {
                None if !dir.join("hide-empty-default-folder.json").exists() => {
                    prefs.insert(VISIBILITY.into(), Value::Bool(hidden));
                    save_document(&settings, &prefs)?;
                    notes.push(format!(
                        "Converted {name} to {VISIBILITY} in settings.json."
                    ));
                }
                Some(Value::Bool(current)) => {
                    if *current != hidden {
                        notes.push(format!("{name}: settings.json takes precedence. Original preserved in legacy-preferences."));
                    }
                }
                _ => continue,
            }
            fs::create_dir_all(&archive)?;
            let dest = archive.join(&name);
            if standalone {
                if !dest.try_exists()? {
                    fs::rename(&source, dest)?;
                }
            } else {
                if !dest.try_exists()? {
                    atomic_write(&dest, &value)?;
                }
                if serde_json::from_slice::<Value>(&fs::read(dest)?)? == value {
                    workspace.remove(key);
                    save_document(&state, &workspace)?;
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn restore(directory: &Path, name: &str) -> gpui_kit::Result<()> {
    let _lock = lock_profile(directory)?;
    let path = directory.join(name);
    let damaged = fs::read(&path)?;
    if serde_json::from_slice::<Map<String, Value>>(&damaged).is_ok() {
        return Err(io::Error::other("File is readable again. Reopen Settings.").into());
    }
    let backup: Map<String, Value> =
        serde_json::from_slice(&fs::read(path.with_extension("json.bak"))?)?;
    let mut copy = tempfile::NamedTempFile::new_in(directory)?;
    use io::Write;
    copy.write_all(&damaged)?;
    copy.as_file().sync_all()?;
    copy.persist_noclobber(directory.join(format!(
            "{name}.damaged-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        )))?;
    atomic_write(&path, &backup)
}

fn migrate(directory: &Path, notes: &mut Vec<String>) -> gpui_kit::Result<()> {
    if !directory.try_exists()? {
        return Ok(());
    }
    let _lock = lock_profile(directory)?;
    for names in [SETTINGS, STATE] {
        let path = document(&directory.join(names[0])).unwrap();
        let mut values = match load_document(&path) {
            Ok(values) => values,
            Err(error) => {
                notes.push(format!(
                    "{} could not be read: {error}",
                    path.file_name().unwrap().to_string_lossy()
                ));
                continue;
            }
        };
        let mut imported = Vec::new();
        for name in names {
            let source = directory.join(name);
            if !source.is_file() {
                continue;
            }
            let key = source.file_stem().unwrap().to_str().unwrap();
            let bytes = fs::read(&source)?;
            let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
                notes.push(format!("{name}: invalid JSON, left in place."));
                continue;
            };
            if let Some(existing) = values.get(key) {
                if existing != &value {
                    notes.push(format!(
                        "{name}: kept the consolidated value and left the original in place."
                    ));
                    continue;
                }
            } else {
                values.insert(key.to_owned(), value);
            }
            imported.push(source);
        }
        if !imported.is_empty() {
            save_document(&path, &values)?;
            notes.push(format!(
                "Imported {} into {}.",
                imported.len(),
                path.file_name().unwrap().to_string_lossy()
            ));
            let archive = directory.join("legacy-preferences");
            fs::create_dir_all(&archive)?;
            for source in imported {
                let dest = archive.join(source.file_name().unwrap());
                if !dest.try_exists()? {
                    fs::rename(source, dest)?;
                }
            }
        }
    }
    convert_visibility(directory, notes)
}

pub(crate) const COMPACT_MODE_PREFERENCE: &str = "compact-mode.json";
pub(crate) const MOTION_PREFERENCE: &str = "reduce-motion.json";
pub(crate) const TERMINAL_THEME_PREFERENCE: &str = "terminal-theme.json";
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
    write_json(path, &f32::from(width))
}

pub(crate) fn preference_path(file: &str) -> gpui_kit::Result<PathBuf> {
    Ok(storage::directory()?.join(file))
}

pub(crate) fn read_json<T: serde::de::DeserializeOwned + Default>(
    path: &std::path::Path,
) -> gpui_kit::Result<T> {
    if let Some(file) = document(path) {
        let mut values = load_document(&file)?;
        if let Some(value) = values.remove(path.file_stem().unwrap().to_str().unwrap()) {
            return Ok(serde_json::from_value(value)?);
        }
    }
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
    if let Some(file) = document(path) {
        let _lock = lock_profile(file.parent().unwrap())?;
        let mut values = load_document(&file)?;
        values.insert(
            path.file_stem().unwrap().to_str().unwrap().to_owned(),
            serde_json::to_value(state)?,
        );
        return save_document(&file, &values);
    }
    atomic_write(path, state)
}

fn atomic_write(path: &Path, state: &impl serde::Serialize) -> gpui_kit::Result<()> {
    storage::replace_file(path, |file| {
        use std::io::{BufWriter, Write};
        let mut writer = BufWriter::new(file);
        serde_json::to_writer_pretty(&mut writer, state)?;
        writer.flush()?;
        Ok(())
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/preferences.rs"]
mod tests;
