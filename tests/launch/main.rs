//! Drives `engine::launch`: what larp is started with, and starts of a stand-in for umu in the
//! sandbox and without it. The tests named `real_*` start Proton, so they run only by name.

#![cfg(target_os = "linux")]

mod awake;
mod bench;
#[path = "../audio/computer.rs"]
#[expect(
    dead_code,
    reason = "the sound tests' computer, of which these tests use a part"
)]
mod computer;
mod fixture;
mod pads;
mod plan;
mod play;
mod real;
#[path = "../audio/recording.rs"]
#[expect(
    dead_code,
    reason = "the sound tests' recorder, of which these tests use a part"
)]
mod recording;
mod signals;
mod sound;
mod start;
#[path = "../sandbox/trees.rs"]
#[expect(
    dead_code,
    reason = "the sandbox tests' device trees, of which these tests use a part"
)]
mod trees;
