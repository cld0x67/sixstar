//! Which graphics card the game will run on, and what stops it from starting on this computer.
//!
//! [`check`] answers both, and [`pick`] with [`Card::pin`] say how to keep the game on that card.
//! Nothing here changes the computer, so it can be asked again as often as the person likes.

mod cards;
mod check;
#[cfg(target_os = "linux")]
#[path = "hardware/linux.rs"]
mod system;
mod vulkan;

pub use cards::{Card, CardsError, Driver, DriverId, Feature, Kind, Maker, cards, pick};
pub use check::{
    NamespaceRule, Needs, OldDriver, PYTHON, Problem, Report, SHADER_SPACE, SOUND_PROGRAMS,
    Sandbox, check,
};
pub use system::Computer;
pub use vulkan::answer;

/// The argument that makes the launcher's program print [`answer`] and end.
pub const ASK: &str = "ask-graphics-drivers";
