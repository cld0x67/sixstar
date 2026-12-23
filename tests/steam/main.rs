//! Adding SixStar to Steam's library, without a window and without a real Steam folder.

#![cfg(any(target_os = "linux", windows))]

mod adding;
mod failures;
mod fixture;
#[cfg(target_os = "linux")]
mod places;
#[cfg(target_os = "linux")]
mod roots;
mod running;
#[cfg(target_os = "linux")]
mod wrapper;
