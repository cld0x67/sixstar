//! Drives `engine::launch`: what larp is started with, and starts of a stand-in for umu in the
//! sandbox and without it. The tests named `real_*` start Proton, so they run only by name. On
//! Windows a stand-in for `larp.exe` is started in its job.

#[cfg(target_os = "linux")]
mod awake;
#[cfg(target_os = "linux")]
mod bench;
#[cfg(any(target_os = "linux", windows))]
#[path = "../support/clock.rs"]
mod clock;
#[cfg(target_os = "linux")]
#[path = "../audio/computer.rs"]
#[expect(
    dead_code,
    reason = "the sound tests' computer, of which these tests use a part"
)]
mod computer;
#[cfg(target_os = "linux")]
mod fixture;
#[cfg(target_os = "linux")]
#[path = "../support/flatpak.rs"]
mod flatpak;
#[cfg(target_os = "linux")]
mod graphics;
#[cfg(target_os = "linux")]
mod pads;
#[cfg(target_os = "linux")]
mod plan;
#[cfg(target_os = "linux")]
mod play;
#[cfg(target_os = "linux")]
mod real;
#[cfg(target_os = "linux")]
#[path = "../audio/recording.rs"]
#[expect(
    dead_code,
    reason = "the sound tests' recorder, of which these tests use a part"
)]
mod recording;
#[cfg(target_os = "linux")]
mod signals;
#[cfg(target_os = "linux")]
mod sound;
#[cfg(windows)]
#[path = "../support/stand_in.rs"]
mod stand_in;
#[cfg(target_os = "linux")]
mod start;
#[cfg(target_os = "linux")]
#[path = "../sandbox/trees.rs"]
#[expect(
    dead_code,
    reason = "the sandbox tests' device trees, of which these tests use a part"
)]
mod trees;
#[cfg(target_os = "linux")]
mod victory;
#[cfg(windows)]
mod windows;
