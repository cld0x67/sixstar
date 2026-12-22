//! The programs that stand in for others in the tests, built by several tests at once.

use std::fs::{self, File};
use std::io::Write;
use std::process::{self, Command};
use std::sync::Barrier;
use std::thread;
use std::time::Duration;

#[path = "support/stand_in.rs"]
mod stand_in;

/// Two builds of one program that write in turns never write into each other's file: the program
/// both get is whole and one of the two.
#[test]
fn two_builds_at_once_make_one_whole_program() {
    let folder = tempfile::tempdir().expect("a folder");
    let shared = folder.path().join("program.exe");
    let turns = Barrier::new(2);
    thread::scope(|scope| {
        for own in *b"ab" {
            let (shared, turns) = (&shared, &turns);
            scope.spawn(move || {
                stand_in::build_once(shared, |unfinished| {
                    let mut file = File::create(unfinished).expect("create the program");
                    turns.wait();
                    for turn in *b"abba" {
                        if turn == own {
                            file.write_all(&[own; 512]).expect("write a half");
                        }
                        turns.wait();
                    }
                });
            });
        }
    });
    let program = fs::read(&shared).expect("read the program");
    assert!(
        program == [b'a'; 1024] || program == [b'b'; 1024],
        "{} bytes that both builds wrote",
        program.len()
    );
}

/// A finished program whose shared name is refused for a moment takes it as soon as it can. A folder
/// of that name stands in for what refuses it.
#[test]
fn a_finished_program_waits_for_its_name() {
    let folder = tempfile::tempdir().expect("a folder");
    let shared = folder.path().join("program.exe");
    fs::create_dir_all(&shared).expect("take the name");
    thread::scope(|scope| {
        scope.spawn(|| {
            stand_in::build_once(&shared, |unfinished| {
                fs::write(unfinished, b"whole").expect("write the program");
            });
        });
        thread::sleep(Duration::from_millis(200));
        fs::remove_dir(&shared).expect("let the name go");
    });
    assert_eq!(fs::read(&shared).expect("read the program"), b"whole");
}

/// A real program that four tests ask for at once starts in each of them. Building it takes rustc
/// a second or two.
#[test]
fn a_program_asked_for_at_once_starts_everywhere() {
    let name = format!("at-once-{}", process::id());
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let program = stand_in::built("tests/launch/windows_probe.rs", &name, &[]);
                let status = Command::new(&program)
                    .args(["play", "exit-7.exe"])
                    .stdout(process::Stdio::null())
                    .status()
                    .expect("start the program");
                assert_eq!(status.code(), Some(7));
            });
        }
    });
    let program = stand_in::built("tests/launch/windows_probe.rs", &name, &[]);
    // Its name is this run's own: one that cannot go is in nobody's way.
    drop(fs::remove_file(program));
}
