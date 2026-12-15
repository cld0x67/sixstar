//! The cards on Windows and macOS are read by another engine than Linux's Vulkan one; their tests
//! come with that engine.

#![cfg(target_os = "linux")]

mod asking;
mod desk;
mod picking;
mod problems;
mod program;
