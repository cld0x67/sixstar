//! The window's connection to the engine, driven without a window: each test hands in its own
//! folders, its own system check and its own window to choose in, and reads the screens it gets.
//!
//! `systems` runs on Linux, Windows and macOS alike. The other modules hold what Linux alone has:
//! the desktop portal, the sandbox, Proton and the Linux setup, or paths only Linux spells as they
//! assert them.

#[cfg(target_os = "linux")]
mod check;
#[cfg(target_os = "linux")]
mod chooser;
#[cfg(target_os = "linux")]
#[path = "../hardware/compositor.rs"]
#[expect(
    dead_code,
    reason = "the launcher needs a working socket but never changes the display mode"
)]
mod compositor;
#[cfg(target_os = "linux")]
#[path = "../hardware/desk.rs"]
#[expect(
    dead_code,
    reason = "the system check's computer in a folder, of which the launcher's tests use a part"
)]
mod desk;
mod harness;
#[cfg(target_os = "linux")]
mod history;
#[cfg(target_os = "linux")]
mod kept;
#[cfg(target_os = "linux")]
mod lists;
#[cfg(target_os = "linux")]
mod more;
#[cfg(target_os = "linux")]
mod move_in;
#[cfg(windows)]
#[path = "../support/official.rs"]
#[expect(
    dead_code,
    reason = "the worker's own tests take back a request too, which these tests never do"
)]
mod official;
#[cfg(target_os = "linux")]
mod places;
#[cfg(target_os = "linux")]
mod play;
#[cfg(target_os = "linux")]
mod presets;
#[cfg(target_os = "linux")]
mod real_run;
mod request;
#[cfg(target_os = "linux")]
mod rest;
#[cfg(target_os = "linux")]
mod search;
mod selfupdate;
#[cfg(target_os = "linux")]
mod settings;
#[cfg(target_os = "linux")]
mod sources;
#[cfg(windows)]
#[path = "../support/stand_in.rs"]
mod stand_in;
#[cfg(target_os = "linux")]
mod steam;
#[cfg(target_os = "linux")]
mod storage;
mod systems;
#[cfg(target_os = "linux")]
#[path = "../sandbox/trees.rs"]
#[expect(
    dead_code,
    reason = "the sandbox tests' device trees, of which the launcher's tests use a part"
)]
mod trees;

#[cfg(target_os = "linux")]
pub(crate) use harness::{CONFIG, EXE};
pub(crate) use harness::{FakeCheck, Home, Run, Setup};
#[cfg(windows)]
use sixstar::engine;
