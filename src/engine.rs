//! Everything that works without a window: nothing in here may use [`crate::ui`] or Slint.

pub mod fetch;
pub mod find;
#[cfg(target_os = "linux")]
pub mod hardware;
#[cfg(target_os = "linux")]
pub mod sandbox;
pub mod state;
