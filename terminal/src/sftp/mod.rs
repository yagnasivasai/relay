//! SFTP browser and native file integration.

pub(crate) mod browser;
#[cfg(windows)]
pub(crate) mod explorer_drop;
pub mod menu;
