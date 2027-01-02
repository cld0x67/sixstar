//! The main screen and the places beside it, drawn without a display. `systems` draws the window of
//! each system, Windows' and macOS's permanent lines among it, and runs on every system; the other
//! modules measure Linux's window, the one whose layout they pin.

#[path = "../common/mod.rs"]
mod common;
#[path = "../launcher/harness.rs"]
mod harness;

#[cfg(any(target_os = "linux", windows))]
mod builds;
#[cfg(target_os = "linux")]
mod connected;
#[cfg(target_os = "linux")]
mod controls;
#[cfg(target_os = "linux")]
mod finished;
mod fit;
#[cfg(target_os = "linux")]
mod graphics;
#[cfg(target_os = "linux")]
mod history;
#[cfg(target_os = "linux")]
mod hover;
#[cfg(target_os = "linux")]
mod layout;
#[cfg(target_os = "linux")]
mod lists;
#[cfg(target_os = "linux")]
mod logs;
mod look;
#[cfg(target_os = "linux")]
mod mods;
#[cfg(target_os = "linux")]
mod move_in;
#[cfg_attr(
    not(target_os = "linux"),
    expect(
        dead_code,
        reason = "the window's helpers, of which `systems` uses a part"
    )
)]
mod opened;
#[cfg(target_os = "linux")]
mod paths;
#[cfg(target_os = "linux")]
mod picture;
#[cfg(target_os = "linux")]
mod places;
#[cfg(target_os = "linux")]
mod playing;
#[cfg(target_os = "linux")]
mod polish;
#[cfg(target_os = "linux")]
mod presets;
#[cfg(target_os = "linux")]
mod real_run;
#[cfg(target_os = "linux")]
mod rest;
#[cfg(target_os = "linux")]
mod saves;
#[cfg(target_os = "linux")]
mod selfupdate;
#[cfg(target_os = "linux")]
mod settings;
#[cfg(target_os = "linux")]
mod sizes;
#[cfg(target_os = "linux")]
mod sources;
#[cfg(target_os = "linux")]
mod stars;
#[cfg(target_os = "linux")]
mod steam;
#[cfg(target_os = "linux")]
mod storage;
mod systems;
#[cfg(target_os = "linux")]
mod tour;
#[cfg(target_os = "linux")]
mod typing;
#[cfg(target_os = "linux")]
mod words;
