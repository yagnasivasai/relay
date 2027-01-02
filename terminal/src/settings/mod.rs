//! Application settings and on-disk preferences.

mod command_catalog;
pub(crate) mod command_library;
mod updates;

#[cfg(windows)]
pub(crate) mod explorer;
pub(crate) mod preferences;
pub(crate) mod scrollback;
pub(crate) mod storage;
pub(crate) mod tab;
pub(crate) mod tab_motion;
mod toolbox;
