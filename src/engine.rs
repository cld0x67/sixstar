//! Everything that works without a window: nothing in here may use [`crate::ui`] or Slint.

#[cfg(target_os = "linux")]
pub mod audio;
pub mod builds;
pub mod fetch;
pub mod find;
#[cfg(any(target_os = "linux", windows))]
pub mod hardware;
pub mod host_environment;
#[cfg(any(target_os = "linux", windows))]
pub mod launch;
pub mod list;
#[cfg(any(target_os = "linux", windows))]
#[cfg_attr(
    windows,
    expect(
        dead_code,
        reason = "the start folder and the window will call the rest"
    )
)]
pub mod mods;
pub mod preset;
pub mod request;
#[cfg(target_os = "linux")]
pub mod sandbox;
#[cfg(any(target_os = "linux", windows))]
pub mod saves;
#[cfg(target_os = "linux")]
pub mod setup;
/// larp's official Windows package and `SDL3.dll`, under the same name as Linux's setup.
#[cfg(windows)]
#[path = "engine/setup/windows.rs"]
pub mod setup;
pub mod state;
#[cfg(any(target_os = "linux", windows))]
pub mod steam;
#[cfg(any(target_os = "linux", windows))]
pub mod storage;

#[cfg(test)]
#[path = "../tests/unit/fetch/server.rs"]
/// The local HTTP server of the tests that download, the window's among them.
pub(crate) mod test_server;
pub mod update;
pub mod watch;
