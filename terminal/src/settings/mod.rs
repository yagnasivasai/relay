//! Application settings and on-disk preferences.

mod command_catalog;
mod command_library;

#[cfg(windows)]
pub(crate) mod explorer;
pub(crate) mod preferences;
pub(crate) mod storage;
pub(crate) mod tab;
pub(crate) mod tab_motion;
mod toolbox;
