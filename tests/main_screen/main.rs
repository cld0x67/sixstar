//! The window on Windows and macOS is row P10's; until then these tests run where the window is
//! connected to the engine.

#![cfg(target_os = "linux")]

#[path = "../common/mod.rs"]
mod common;
#[path = "../launcher/harness.rs"]
mod harness;

mod builds;
mod connected;
mod controls;
mod finished;
mod layout;
mod logs;
mod look;
mod opened;
mod paths;
mod picture;
mod places;
mod playing;
mod saves;
mod settings;
mod sizes;
mod stars;
mod words;
