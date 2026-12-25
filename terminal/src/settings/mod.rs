//! Application settings and on-disk preferences.

#[cfg(windows)]
pub(crate) mod explorer;
pub(crate) mod preferences;
pub(crate) mod storage;
pub(crate) mod tab;
pub(crate) mod tab_motion;
