//! Which graphics card the game will run on, and what stops it from starting on this computer.
//!
//! [`check`] answers both, and [`pick`] with [`Card::pin`] say how to keep the game on that card.
//! Nothing here changes the computer, so it can be asked again as often as the person likes; on
//! Linux [`check`] has NVIDIA's own `nvidia-modprobe` make a device node of its driver that is
//! missing, and on Windows [`raise_shader_heap`] alone changes a driver setting, after the person
//! said yes to Windows' prompt.

mod cards;
mod check;
#[cfg(target_os = "linux")]
mod display;
#[cfg(target_os = "linux")]
#[path = "hardware/linux.rs"]
mod system;
#[cfg(windows)]
#[path = "hardware/windows.rs"]
mod system;
#[cfg(target_os = "linux")]
mod vulkan;

#[cfg(target_os = "linux")]
pub use cards::cards;
pub use cards::{Card, CardsError, Driver, DriverId, Feature, Kind, Maker, pick};
#[cfg(target_os = "linux")]
pub use check::check;
pub use check::{
    CpuFeature, NamespaceRule, Needs, OldDriver, PYTHON, Problem, Report, SHADER_SPACE,
    SOUND_PROGRAMS, Sandbox, SystemFacts, X86_64_V3,
};
pub use system::Computer;
#[cfg(windows)]
pub use system::{
    Elevated, Facts, HeapError, PageFile, Raised, answer, cards, check, elevate, raise_shader_heap,
};
#[cfg(target_os = "linux")]
pub use vulkan::answer;

/// The argument that makes the launcher's program print [`answer`] and end.
pub const ASK: &str = "ask-graphics-drivers";
