//! The window's connection to the engine, driven without a window: each test hands in its own
//! folders, its own system check and its own desktop portal, and reads the screens it gets.
//!
//! The connection of the window on Windows and macOS is row P10's; until then these tests run
//! where the connected launcher exists.

#![cfg(target_os = "linux")]

mod check;
mod chooser;
#[path = "../hardware/desk.rs"]
#[expect(
    dead_code,
    reason = "the system check's computer in a folder, of which the launcher's tests use a part"
)]
mod desk;
mod harness;
mod kept;
mod more;
mod places;
mod play;
mod search;
mod settings;
#[path = "../sandbox/trees.rs"]
#[expect(
    dead_code,
    reason = "the sandbox tests' device trees, of which the launcher's tests use a part"
)]
mod trees;

pub(crate) use harness::{CONFIG, EXE, FakeCheck, Home, Run, Setup};
