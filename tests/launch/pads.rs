//! A sandboxed start's pads and the watch over them, on fake device trees: the watch runs exactly
//! while a game with pads runs, stops it as Stop does when a keyboard takes a pad's number, and a
//! watch that cannot begin leaves the pads out.

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rustix::fs::{major, minor};
use sixstar::engine::launch::{self, Isolation, Start};
use sixstar::engine::sandbox::{self, Breach, InputNode, PadWatch, SteamLists};
use sixstar::engine::watch::{About, Person, Verdict};

use crate::fixture::{Fixture, wait_until};
use crate::start::{in_namespace, sandbox_of};
use crate::trees::{Kind, Trees};

const JOYSTICK: [&str; 1] = ["ID_INPUT_JOYSTICK=1"];
const KEYBOARD: [&str; 2] = ["ID_INPUT_KEY=1", "ID_INPUT_KEYBOARD=1"];
const PAD: &str = "pci0000:00/usb1/1-2/1-2:1.0/input/input20";
const PAD_ID: (&str, &str) = ("045e", "02ea");
const KEYBOARD_DEVICE: &str = "pci0000:00/usb1/1-3/1-3:1.0/input/input31";
const KEYBOARD_ID: (&str, &str) = ("046d", "c31c");
/// The name the watch's thread carries.
const WATCH_THREAD: &str = "pad watch\n";
const BEST_EFFORT: &str = "Sixstar's report of a game. The user name, the host name and the home \
                           folder are taken out where they were found; that is best effort, so read \
                           it before you share it.";

fn about() -> About<'static> {
    About {
        larp: "v1.3.0",
        proton: "GE-Proton10-25",
        card: None,
    }
}

fn zebra() -> Person {
    Person {
        user: "zebra".into(),
        host: "zebra-desk".into(),
        home: PathBuf::from("/home/zebra"),
    }
}

/// Fake trees with one pad at `event20`.
fn one_pad() -> Trees {
    let trees = Trees::new();
    trees.arrive("event20", 80, PAD, PAD_ID, Kind::Pad);
    trees.entry(80, 1001, &JOYSTICK);
    trees
}

/// A start with the sandbox and its sound off, whose pads come from `trees`.
fn with_pads_of(fixture: &Fixture, trees: &Trees) -> Start {
    let mut start = fixture.silent();
    let Isolation::Sandbox(fence) = &mut start.isolation else {
        panic!("a sandbox");
    };
    fence.controllers = Some(trees.devices());
    start
}

/// How many inotify watches of this process follow `folder`, from the kernel's account of each
/// open file: `ino` and `sdev` in hexadecimal, the device as the kernel writes it.
fn watches_on(folder: &Path) -> usize {
    let found = fs::metadata(folder).unwrap();
    let device = (u64::from(major(found.dev())) << 20) | u64::from(minor(found.dev()));
    let wanted = format!("ino:{:x} sdev:{device:x} ", found.ino());
    fs::read_dir("/proc/self/fdinfo")
        .unwrap()
        .filter_map(Result::ok)
        .filter_map(|entry| fs::read_to_string(entry.path()).ok())
        .map(|info| {
            info.lines()
                .filter(|line| line.starts_with("inotify ") && line.contains(&wanted))
                .count()
        })
        .sum()
}

/// How many threads of this process carry the watch's name: nextest runs each test in a process
/// of its own.
fn watch_threads() -> usize {
    fs::read_dir("/proc/self/task")
        .unwrap()
        .filter_map(Result::ok)
        .filter(|task| {
            fs::read_to_string(task.path().join("comm")).is_ok_and(|name| name == WATCH_THREAD)
        })
        .count()
}

#[test]
fn a_keyboard_that_takes_a_passed_pads_number_stops_the_game_as_stop_does_and_says_why() {
    let trees = one_pad();
    let fixture = Fixture::new();
    fixture.umu("trap '' TERM INT HUP; sleep 1000");
    let game = launch::start(&with_pads_of(&fixture, &trees), &fixture.desktop(), |_| {})
        .expect("the start");
    assert!(game.pads_withheld().is_none());
    let namespace = sandbox_of(&fixture);

    trees.leave("event20", 80);
    let appeared = Instant::now();
    let node = trees.arrive("event20", 80, KEYBOARD_DEVICE, KEYBOARD_ID, Kind::Keyboard);
    wait_until("the game is stopped", || game.has_ended());
    let took = appeared.elapsed();
    let outcome = game.wait();
    assert!(took < Duration::from_secs(2), "{took:?}");
    assert_eq!(outcome.ending.verdict, Verdict::Stopped);
    assert_eq!(outcome.breach, Some(Breach::Taken { node }));
    assert_eq!(
        outcome.report(&about(), &zebra()),
        format!(
            "{BEST_EFFORT}\nlauncher: sixstar {}\nlarp: v1.3.0\nProton: GE-Proton10-25\ncard: \
             unknown\nverdict: stopped by Sixstar's controller watch\nthe last lines of the \
             log:\n",
            env!("CARGO_PKG_VERSION")
        )
    );
    assert_eq!(in_namespace(&namespace), Vec::<u32>::new());
}

#[test]
fn a_watch_that_cannot_begin_leaves_the_pads_out_and_says_so() {
    let trees = one_pad();
    // The kernel's class folder can be entered but not read: its entries open by name, and no
    // watch follows it.
    let class = trees.sys.join("class/input");
    fs::set_permissions(&class, fs::Permissions::from_mode(0o100)).unwrap();
    let refused = PadWatch::begin(&trees.devices());
    let chosen =
        sandbox::select_controllers(&trees.dev, &trees.udev, &trees.sys, SteamLists::Absent);
    let fixture = Fixture::new();
    fixture.umu(
        "if [ -e /dev/input ]; then echo 'pads: shown'; else echo 'pads: none'; fi; \
         echo '[larp exited with code 0]'",
    );
    let game = launch::start(&with_pads_of(&fixture, &trees), &fixture.desktop(), |_| {})
        .expect("the start");
    let withheld = game.pads_withheld().map(ToString::to_string);
    wait_until("the game ends", || game.has_ended());
    let outcome = game.wait();
    fs::set_permissions(&class, fs::Permissions::from_mode(0o755)).unwrap();

    assert!(
        refused.is_err(),
        "a watch began on a folder its user may not read, so this test proves nothing"
    );
    assert_eq!(
        chosen,
        [InputNode {
            host: trees.dev.join("input/event20"),
            inside: PathBuf::from("/dev/input/event20"),
            sysfs: None,
        }]
    );
    assert_eq!(
        withheld.as_deref(),
        Some("the input devices cannot be watched: Permission denied (os error 13)")
    );
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    assert_eq!(outcome.breach, None);
    assert_eq!(
        fixture.log_text(),
        "pads: none\n[larp exited with code 0]\n"
    );

    // With no pad plugged in, a watch that cannot begin leaves nothing out to say.
    let keyboard_only = Trees::new();
    keyboard_only.event("event1", 64, Some(&KEYBOARD));
    let class = keyboard_only.sys.join("class/input");
    fs::set_permissions(&class, fs::Permissions::from_mode(0o100)).unwrap();
    let game = launch::start(
        &with_pads_of(&fixture, &keyboard_only),
        &fixture.desktop(),
        |_| {},
    )
    .expect("the start");
    let withheld = game.pads_withheld().map(ToString::to_string);
    wait_until("the game ends", || game.has_ended());
    let outcome = game.wait();
    fs::set_permissions(&class, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(withheld, None);
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
}

#[test]
fn with_no_pad_plugged_in_no_watch_runs() {
    let trees = Trees::new();
    trees.event("event1", 64, Some(&KEYBOARD));
    let fixture = Fixture::new();
    fixture.umu("sleep 1000");
    let game = launch::start(&with_pads_of(&fixture, &trees), &fixture.desktop(), |_| {})
        .expect("the start");
    sandbox_of(&fixture);
    let (input, class, udev, threads) = (
        watches_on(&trees.dev.join("input")),
        watches_on(&trees.sys.join("class/input")),
        watches_on(&trees.udev),
        watch_threads(),
    );
    game.stop().expect("the stop");
    let outcome = game.wait();
    assert_eq!((input, class, udev, threads), (0, 0, 0, 0));
    assert!(outcome.breach.is_none());
}

#[test]
fn the_watch_runs_while_the_game_runs_and_ends_with_it_leaving_no_thread_or_file() {
    let trees = one_pad();
    let fixture = Fixture::new();
    fixture.umu("sleep 1000");
    let game = launch::start(&with_pads_of(&fixture, &trees), &fixture.desktop(), |_| {})
        .expect("the start");
    sandbox_of(&fixture);
    let running = (
        watches_on(&trees.dev.join("input")),
        watches_on(&trees.sys.join("class/input")),
        watches_on(&trees.udev),
        watch_threads(),
    );
    game.stop().expect("the stop");
    let outcome = game.wait();
    let after = (
        watches_on(&trees.dev.join("input")),
        watches_on(&trees.sys.join("class/input")),
        watches_on(&trees.udev),
        watch_threads(),
    );
    assert_eq!(running, (1, 1, 0, 1));
    assert_eq!(after, (0, 0, 0, 0));
    assert_eq!(outcome.ending.verdict, Verdict::Stopped);
    assert_eq!(outcome.breach, None);
    assert_eq!(
        outcome.report(&about(), &zebra()),
        format!(
            "{BEST_EFFORT}\nlauncher: sixstar {}\nlarp: v1.3.0\nProton: GE-Proton10-25\ncard: \
             unknown\nverdict: stopped by the person\nthe last lines of the log:\n",
            env!("CARGO_PKG_VERSION")
        )
    );
}
