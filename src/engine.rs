//! Everything that works without a window: nothing in here may use [`crate::ui`] or Slint.

#[cfg(target_os = "linux")]
pub mod audio;
pub mod fetch;
pub mod find;
#[cfg(target_os = "linux")]
pub mod hardware;
pub mod host_environment;
pub mod list;
#[cfg(target_os = "linux")]
pub mod sandbox;
pub mod state;
pub mod watch;
