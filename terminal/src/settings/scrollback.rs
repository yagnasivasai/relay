use crate::{App, Global, Workspace, read_json, storage, write_json};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub(crate) const WORKSPACE_FILE: &str = "last-workspace.json";
const PREFERENCE_FILE: &str = "restore-scrollback.json";

#[derive(Clone, Copy, Deserialize, Serialize)]
struct Preference {
    enabled: bool,
    generation: u64,
}

impl Default for Preference {
    fn default() -> Self {
        Self {
            enabled: true,
            generation: 0,
        }
    }
}

impl Preference {
    fn can_capture(self, startup_generation: Option<u64>) -> bool {
        self.enabled && Some(self.generation) == startup_generation
    }
}

pub(crate) struct ScrollbackSettings {
    path: Option<PathBuf>,
    startup_generation: Option<u64>,
    enabled: bool,
}

impl Global for ScrollbackSettings {}

impl ScrollbackSettings {
    pub(crate) fn load(path: Option<PathBuf>) -> Self {
        let preference = path.as_deref().and_then(|path| {
            read_preference(path)
                .inspect_err(|error| eprintln!("Could not read scrollback settings: {error:#}"))
                .ok()
        });
        Self {
            path,
            startup_generation: preference.map(|preference| preference.generation),
            enabled: preference.is_some_and(|preference| preference.enabled),
        }
    }

    pub(crate) fn available(&self) -> bool {
        self.path.is_some()
    }

    pub(crate) fn enabled(&self) -> bool {
        self.enabled
    }

    pub(crate) fn set_enabled(enabled: bool, cx: &mut App) -> gpui_kit::Result<()> {
        let path = Self::path(cx)?;
        let _lock = storage::lock_file(&path.with_extension("lock"))?;
        let mut preference = read_preference(&path)?;
        preference.enabled = enabled;
        write_json(&path.with_file_name(PREFERENCE_FILE), &preference)?;
        cx.global_mut::<Self>().enabled = enabled;
        Ok(())
    }

    pub(crate) fn clear(cx: &mut App) -> gpui_kit::Result<()> {
        let path = Self::path(cx)?;
        let preference = clear_saved_scrollback(&path)?;
        cx.global_mut::<Self>().enabled = preference.enabled;
        Ok(())
    }

    fn path(cx: &App) -> gpui_kit::Result<PathBuf> {
        cx.global::<Self>()
            .path
            .clone()
            .ok_or_else(|| anyhow::anyhow!("Saved workspace path is unavailable"))
    }
}

fn read_preference(path: &Path) -> gpui_kit::Result<Preference> {
    read_json(&path.with_file_name(PREFERENCE_FILE))
}

pub(crate) fn save_workspace(
    path: &Path,
    workspace: &Workspace,
    cx: &mut App,
) -> gpui_kit::Result<()> {
    let _lock = storage::lock_file(&path.with_extension("lock"))?;
    let startup_generation = cx.global::<ScrollbackSettings>().startup_generation;
    let snapshot = if read_preference(path)
        .is_ok_and(|preference| preference.can_capture(startup_generation))
    {
        workspace.snapshot_for_restart(cx)
    } else {
        workspace.snapshot(cx)
    };
    write_json(path, &snapshot)
}

fn clear_saved_scrollback(path: &Path) -> gpui_kit::Result<Preference> {
    let _lock = storage::lock_file(&path.with_extension("lock"))?;
    let mut preference = read_preference(path)?;
    match std::fs::read(path) {
        Ok(bytes) => {
            let mut layout: Value = serde_json::from_slice(&bytes)?;
            if strip_scrollback(&mut layout) {
                write_json(path, &layout)?;
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    // A tab open before Clear can still contain that output. It must not archive it again.
    preference.generation = preference.generation.wrapping_add(1);
    write_json(&path.with_file_name(PREFERENCE_FILE), &preference)?;
    Ok(preference)
}

fn strip_scrollback(value: &mut Value) -> bool {
    let mut changed = false;
    match value {
        Value::Object(fields) => {
            changed = fields.get("panel_name").and_then(Value::as_str)
                == Some(crate::terminal_view::PANEL_NAME)
                && fields
                    .get_mut("info")
                    .and_then(|info| info.get_mut("panel"))
                    .and_then(Value::as_object_mut)
                    .and_then(|panel| panel.remove("scrollback"))
                    .is_some();
            for value in fields.values_mut() {
                changed |= strip_scrollback(value);
            }
        }
        Value::Array(items) => {
            for item in items {
                changed |= strip_scrollback(item);
            }
        }
        _ => {}
    }
    changed
}

#[cfg(test)]
#[path = "../../../tests/unit/saved_scrollback.rs"]
mod tests;
