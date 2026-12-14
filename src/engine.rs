//! Everything that works without a window: nothing in here may use [`crate::ui`] or Slint.

#[cfg(target_os = "linux")]
pub mod audio;
pub mod fetch;
pub mod find;
#[cfg(target_os = "linux")]
pub mod hardware;
pub mod host_environment;
#[cfg(target_os = "linux")]
pub mod launch;
pub mod list;
pub mod preset;
#[cfg(target_os = "linux")]
pub mod sandbox;
#[cfg(target_os = "linux")]
pub mod setup;
pub mod state;

#[cfg(test)]
#[path = "../tests/unit/fetch/server.rs"]
/// The local HTTP server of the tests that download.
mod test_server;
pub mod update;
pub mod watch;
