//! The cards and the system check: Linux's through the Vulkan engine and the system's files,
//! Windows' through DXGI and Direct3D 12 and a stand-in asker of the tests' own. macOS's tests come
//! with its engine.

#[cfg(target_os = "linux")]
mod asking;
#[cfg(target_os = "linux")]
mod compositor;
#[cfg(target_os = "linux")]
mod desk;
#[cfg(target_os = "linux")]
mod nvidia;
#[cfg(target_os = "linux")]
mod picking;
#[cfg(target_os = "linux")]
mod problems;
#[cfg(target_os = "linux")]
mod program;
#[cfg(target_os = "linux")]
mod specs;
#[cfg(windows)]
#[path = "../support/stand_in.rs"]
mod stand_in;
#[cfg(windows)]
mod windows;
