#[forbid(unsafe_code)]
pub mod engine;
#[forbid(unsafe_code)]
pub mod ui;
/// Brings the window to the front on Wayland through winit's own display and surface. Beside
/// `windows` the one module that may hold `unsafe`, each behind a safe interface.
#[cfg(target_os = "linux")]
mod wayland;
/// The Windows calls `engine` needs.
#[cfg(windows)]
mod windows;
/// Gives a program built without a console the console that started it, when it has one.
#[cfg(windows)]
pub use windows::attach_parent_console;

/// What `build.rs` generates from `ui/*.slint`, and nothing else: the generated code allows
/// `unsafe_code` for itself, which does not compile under a `forbid`.
#[expect(
    clippy::clone_on_ref_ptr,
    clippy::unwrap_used,
    let_underscore_drop,
    missing_debug_implementations,
    unreachable_pub,
    reason = "generated code"
)]
mod markup {
    slint::include_modules!();
}
