//! The watch over the pads a sandbox gives the game: a device that takes a passed pad's device
//! number and is no gamepad stops the game, on fake trees and in a real sandbox.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use sixstar::engine::sandbox::{self, Breach, Error, InputNode, PadWatch, Running};

use crate::fixture::{Fixture, wait_until};
use crate::trees::Trees;

const JOYSTICK: [&str; 1] = ["ID_INPUT_JOYSTICK=1"];
const KEYBOARD: [&str; 2] = ["ID_INPUT_KEY=1", "ID_INPUT_KEYBOARD=1"];
const MOUSE: [&str; 1] = ["ID_INPUT_MOUSE=1"];

/// An Xbox One S pad on USB, and the devices that come after it.
const PAD: &str = "pci0000:00/usb1/1-2/1-2:1.0/input/input20";
const PAD_ID: (&str, &str) = ("045e", "02ea");
const SECOND_PAD: &str = "pci0000:00/usb1/1-4/1-4:1.0/input/input22";
const SECOND_PAD_ID: (&str, &str) = ("054c", "0ce6");
const THIRD_PAD: &str = "pci0000:00/usb1/1-5/1-5:1.0/input/input40";
const THIRD_PAD_ID: (&str, &str) = ("2dc8", "3106");
const KEYBOARD_DEVICE: &str = "pci0000:00/usb1/1-3/1-3:1.0/input/input31";
const KEYBOARD_ID: (&str, &str) = ("046d", "c31c");
const SECOND_KEYBOARD: &str = "pci0000:00/usb1/1-6/1-6:1.0/input/input41";
const MOUSE_DEVICE: &str = "pci0000:00/usb1/1-7/1-7:1.0/input/input32";
const MOUSE_ID: (&str, &str) = ("046d", "c077");

/// A stand-in game in a real sandbox that runs until it is stopped, given the pads of `trees` that
/// a watch chose.
fn play(trees: &Trees) -> (Fixture, Running) {
    let fixture = Fixture::new();
    fixture.open_session();
    let (watch, chosen) = trees.watched();
    assert_ne!(chosen, Vec::<InputNode>::new(), "no pad to guard");
    let mut sandbox = fixture.sandbox(&["namespace".to_owned(), "stay".to_owned()]);
    sandbox.controllers = chosen;
    let running = fixture.start_watched(&sandbox, watch).unwrap();
    wait_until("the game runs", || {
        fixture.answers().contains("namespace = ")
    });
    (fixture, running)
}

/// How long after `since` the sandbox ended, waiting `limit` at most.
fn ended_within(running: &Running, since: Instant, limit: Duration) -> Option<Duration> {
    loop {
        let took = since.elapsed();
        if running.try_wait().is_some() {
            return Some(took);
        }
        if took >= limit {
            return None;
        }
        thread::sleep(Duration::from_millis(5));
    }
}

/// What a newcomer did to a game with one passed pad at `event20`.
struct Newcomer {
    node: PathBuf,
    /// How long after the node appeared the game ended, within 3 s.
    took: Option<Duration>,
    breach: Option<Breach>,
    /// Whether every process of the sandbox had ended once it counted as ended.
    all_ended: bool,
}

/// Starts a game with the pad at `event20`, then lets it `leave`, lets a device `arrive` and
/// write udev's `marks` after its node appeared.
fn newcomer(
    leave: impl FnOnce(&Trees),
    arrive: impl FnOnce(&Trees) -> PathBuf,
    marks: impl FnOnce(&Trees),
) -> Newcomer {
    let trees = Trees::new();
    trees.arrive("event20", 80, PAD, PAD_ID);
    trees.entry(80, 1001, &JOYSTICK);
    let (fixture, running) = play(&trees);
    leave(&trees);
    let node = arrive(&trees);
    let appeared = Instant::now();
    marks(&trees);
    let took = ended_within(&running, appeared, Duration::from_secs(3));
    Newcomer {
        node,
        took,
        breach: running.breach().cloned(),
        all_ended: took.is_some() && fixture.process_folders().is_empty(),
    }
}

#[test]
fn a_keyboard_that_takes_a_passed_pads_number_stops_the_game_within_2_s_in_19_of_20_runs() {
    let mut took = Vec::new();
    for run in 0..20 {
        let keyboard = newcomer(
            |trees| trees.leave("event20", 80),
            |trees| trees.arrive("event20", 80, KEYBOARD_DEVICE, KEYBOARD_ID),
            |trees| trees.entry(80, 2001, &KEYBOARD),
        );
        assert_eq!(
            keyboard.breach,
            Some(Breach::Taken {
                node: keyboard.node.clone()
            }),
            "run {run}"
        );
        assert!(
            keyboard.all_ended,
            "run {run}: a process of the sandbox stays"
        );
        took.push(keyboard.took.unwrap_or(Duration::MAX));
    }
    let in_time = took
        .iter()
        .filter(|took| **took < Duration::from_secs(2))
        .count();
    assert!(in_time >= 19, "{took:?}");
    assert!(
        took.iter().all(|took| *took < Duration::from_secs(3)),
        "{took:?}"
    );
}

#[test]
fn a_mouse_or_another_device_the_choice_would_refuse_on_a_passed_number_stops_the_game_within_2_s()
{
    let cases: [(&str, &[&str]); 3] = [
        ("a mouse", &MOUSE),
        // A numeric keypad: keys, and no full keyboard.
        ("a keypad", &["ID_INPUT_KEY=1"]),
        // A keyboard keeping random joystick buttons.
        (
            "a keyboard with joystick buttons",
            &[
                "ID_INPUT_JOYSTICK=1",
                "ID_INPUT_KEY=1",
                "ID_INPUT_KEYBOARD=1",
            ],
        ),
    ];
    for (case, marks) in cases {
        let stopped = newcomer(
            |trees| trees.leave("event20", 80),
            |trees| trees.arrive("event20", 80, MOUSE_DEVICE, MOUSE_ID),
            |trees| trees.entry(80, 2001, marks),
        );
        assert_eq!(
            stopped.breach,
            Some(Breach::Taken {
                node: stopped.node.clone()
            }),
            "{case}"
        );
        assert!(stopped.all_ended, "{case}: a process of the sandbox stays");
        assert!(
            stopped
                .took
                .is_some_and(|took| took < Duration::from_secs(2)),
            "{case}: {:?}",
            stopped.took
        );
    }
}

fn remove_the_node_folder(trees: &Trees) {
    fs::remove_file(trees.dev.join("input/event20")).unwrap();
    fs::remove_dir(trees.dev.join("input")).unwrap();
}

fn move_udevs_folder(trees: &Trees) {
    fs::rename(&trees.udev, trees.root.join("udev/moved")).unwrap();
}

fn remove_udevs_folder(trees: &Trees) {
    // An entry held open keeps the folder alive after `rmdir`, as the sandbox's bound node does
    // for `<dev>/input`.
    let entry = fs::File::open(trees.udev.join("c13:80")).unwrap();
    fs::remove_file(trees.udev.join("c13:80")).unwrap();
    fs::remove_dir(&trees.udev).unwrap();
    drop(entry);
}

#[test]
fn losing_sight_of_the_input_devices_stops_the_game() {
    let cases = [
        ("the node folder goes", remove_the_node_folder as fn(&Trees)),
        ("udev's folder moves", move_udevs_folder),
        ("udev's folder goes", remove_udevs_folder),
    ];
    for (case, lose) in cases {
        let trees = Trees::new();
        trees.arrive("event20", 80, PAD, PAD_ID);
        trees.entry(80, 1001, &JOYSTICK);
        let (_fixture, running) = play(&trees);
        let lost = Instant::now();
        lose(&trees);
        let took = ended_within(&running, lost, Duration::from_secs(3));
        assert!(
            took.is_some_and(|took| took < Duration::from_secs(2)),
            "{case}: {took:?}"
        );
        assert_eq!(running.breach(), Some(&Breach::Lost), "{case}");
    }
}

#[test]
fn a_device_on_a_passed_number_whose_own_marks_do_not_come_within_the_wait_stops_the_game() {
    let leave_keeping_the_entry = |trees: &Trees| {
        fs::remove_file(trees.dev.join("input/event20")).unwrap();
        fs::remove_dir_all(trees.sys.join("class/input/event20")).unwrap();
    };
    let keyboard = |trees: &Trees| trees.arrive("event20", 80, KEYBOARD_DEVICE, KEYBOARD_ID);
    let cases = [
        (
            "no entry",
            newcomer(|trees| trees.leave("event20", 80), keyboard, |_| {}),
        ),
        (
            "the departed pad's entry stays",
            newcomer(leave_keeping_the_entry, keyboard, |_| {}),
        ),
        (
            "the departed pad's entry is written again",
            newcomer(
                |trees| trees.leave("event20", 80),
                keyboard,
                |trees| trees.entry(80, 1001, &JOYSTICK),
            ),
        ),
        (
            "no device number in /sys",
            newcomer(
                |trees| trees.leave("event20", 80),
                |trees| {
                    let node = trees.dev.join("input/event20");
                    fs::write(&node, "bytes of event20").unwrap();
                    node
                },
                // Marks the choice passes, so the write itself does not stop the game before the
                // wait this case pins.
                |trees| trees.entry(80, 2001, &JOYSTICK),
            ),
        ),
    ];
    for (case, stopped) in cases {
        assert_eq!(
            stopped.breach,
            Some(Breach::Taken {
                node: stopped.node.clone()
            }),
            "{case}"
        );
        assert!(stopped.all_ended, "{case}: a process of the sandbox stays");
        // The watch waits a second for the marks, and the stop lands within 2 s.
        assert!(
            stopped.took.is_some_and(|took| {
                took >= Duration::from_millis(900) && took < Duration::from_secs(2)
            }),
            "{case}: {:?}",
            stopped.took
        );
    }
}

#[test]
fn a_pad_back_in_its_own_number_a_device_on_another_number_and_another_pad_stop_nothing() {
    let trees = Trees::new();
    trees.arrive("event20", 80, PAD, PAD_ID);
    trees.entry(80, 1001, &JOYSTICK);
    trees.arrive("event22", 82, SECOND_PAD, SECOND_PAD_ID);
    trees.entry(82, 1002, &JOYSTICK);
    let (_fixture, running) = play(&trees);

    // The same pad comes back into its own number: vendor, product and sysfs path as at the start,
    // and udev's first sight of it anew.
    trees.leave("event20", 80);
    trees.arrive("event20", 80, PAD, PAD_ID);
    trees.entry(80, 1101, &JOYSTICK);
    // A keyboard takes a number no passed node had.
    trees.arrive("event21", 81, KEYBOARD_DEVICE, KEYBOARD_ID);
    trees.entry(81, 2001, &KEYBOARD);
    // Another pad, marked joystick alone, takes the second pad's number.
    trees.leave("event22", 82);
    trees.arrive("event22", 82, THIRD_PAD, THIRD_PAD_ID);
    trees.entry(82, 3001, &JOYSTICK);
    // udev's folders and links beside the nodes are no devices.
    fs::create_dir_all(trees.dev.join("input/by-path")).unwrap();
    symlink("event20", trees.dev.join("input/pad-link")).unwrap();
    let changed = Instant::now();
    // Past the watch's second of patience.
    assert_eq!(
        ended_within(&running, changed, Duration::from_millis(1500)),
        None,
        "{:?}",
        running.breach()
    );
    assert_eq!(running.breach(), None);

    // The control: the watch still runs, and a keyboard on a passed number stops the game.
    trees.leave("event22", 82);
    let node = trees.arrive("event22", 82, SECOND_KEYBOARD, KEYBOARD_ID);
    let appeared = Instant::now();
    trees.entry(82, 2002, &KEYBOARD);
    let took = ended_within(&running, appeared, Duration::from_secs(3));
    assert!(
        took.is_some_and(|took| took < Duration::from_secs(2)),
        "{took:?}"
    );
    assert_eq!(running.breach(), Some(&Breach::Taken { node }));
}

#[test]
fn a_pad_that_arrives_between_the_watchs_start_and_the_choice_stops_nothing() {
    type Arrange = fn(&Trees) -> PadWatch;
    let orders: [(&str, Arrange); 4] = [
        ("the node, then its entry", |trees| {
            let watch = PadWatch::begin(&trees.devices()).unwrap();
            trees.arrive("event20", 80, PAD, PAD_ID);
            trees.entry(80, 1001, &JOYSTICK);
            watch
        }),
        ("the entry, then the node", |trees| {
            let watch = PadWatch::begin(&trees.devices()).unwrap();
            trees.entry(80, 1001, &JOYSTICK);
            trees.arrive("event20", 80, PAD, PAD_ID);
            watch
        }),
        (
            "the node before the watch starts, then its entry",
            |trees| {
                trees.arrive("event20", 80, PAD, PAD_ID);
                let watch = PadWatch::begin(&trees.devices()).unwrap();
                trees.entry(80, 1001, &JOYSTICK);
                watch
            },
        ),
        (
            "the entry before the watch starts, then the node",
            |trees| {
                trees.entry(80, 1001, &JOYSTICK);
                let watch = PadWatch::begin(&trees.devices()).unwrap();
                trees.arrive("event20", 80, PAD, PAD_ID);
                watch
            },
        ),
    ];
    for (order, arrange) in orders {
        let trees = Trees::new();
        let mut watch = arrange(&trees);
        let chosen = watch.select();
        assert_eq!(
            chosen,
            [InputNode {
                host: trees.dev.join("input/event20"),
                inside: PathBuf::from("/dev/input/event20"),
                sysfs: None,
            }],
            "{order}"
        );
        let fixture = Fixture::new();
        fixture.open_session();
        let mut sandbox = fixture.sandbox(&["namespace".to_owned(), "stay".to_owned()]);
        sandbox.controllers = chosen;
        let running = fixture.start_watched(&sandbox, watch).unwrap();
        wait_until("the game runs", || {
            fixture.answers().contains("namespace = ")
        });
        // Past the watch's second of patience.
        assert_eq!(
            ended_within(&running, Instant::now(), Duration::from_millis(1500)),
            None,
            "{order}: {:?}",
            running.breach()
        );

        // The control: the watch still runs, and a keyboard on the pad's number stops the game.
        trees.leave("event20", 80);
        let node = trees.arrive("event20", 80, KEYBOARD_DEVICE, KEYBOARD_ID);
        let appeared = Instant::now();
        trees.entry(80, 2001, &KEYBOARD);
        let took = ended_within(&running, appeared, Duration::from_secs(3));
        assert!(
            took.is_some_and(|took| took < Duration::from_secs(2)),
            "{order}: {took:?}"
        );
        assert_eq!(running.breach(), Some(&Breach::Taken { node }), "{order}");
    }
}

#[test]
fn a_keyboards_entry_stops_the_game_before_or_after_a_pads_late_entry() {
    for keyboard_first in [false, true] {
        let order = if keyboard_first {
            "the keyboard's entry, then the pad's late entry"
        } else {
            "the pad's late entry, then the keyboard's entry"
        };
        let trees = Trees::new();
        trees.arrive("event20", 80, PAD, PAD_ID);
        trees.entry(80, 1001, &JOYSTICK);
        let (fixture, running) = play(&trees);

        // The pad leaves, comes back and leaves again before udev has written its entry, and a
        // keyboard takes the number.
        trees.leave("event20", 80);
        trees.arrive("event20", 80, PAD, PAD_ID);
        fs::remove_file(trees.dev.join("input/event20")).unwrap();
        fs::remove_dir_all(trees.sys.join("class/input/event20")).unwrap();
        let node = trees.arrive("event20", 80, KEYBOARD_DEVICE, KEYBOARD_ID);

        if keyboard_first {
            let written = Instant::now();
            trees.entry(80, 2001, &KEYBOARD);
            let took = ended_within(&running, written, Duration::from_secs(3));
            assert!(
                took.is_some_and(|took| took < Duration::from_secs(2)),
                "{order}: {took:?}"
            );
            // udev catches up with the returned pad's entry later: it cannot clear the keyboard
            // that holds the number.
            trees.entry(80, 1101, &JOYSTICK);
            thread::sleep(Duration::from_millis(100));
            assert!(running.try_wait().is_some(), "{order}: the game runs again");
        } else {
            // udev catches up in order: the returned pad's entry first, then the keyboard's once
            // the pad's departure is handled. The wait stands for that handling.
            trees.entry(80, 1101, &JOYSTICK);
            thread::sleep(Duration::from_millis(500));
            let written = Instant::now();
            trees.entry(80, 2001, &KEYBOARD);
            let took = ended_within(&running, written, Duration::from_secs(3));
            assert!(
                took.is_some_and(|took| took < Duration::from_secs(2)),
                "{order}: {took:?}"
            );
        }
        assert_eq!(running.breach(), Some(&Breach::Taken { node }), "{order}");
        assert!(
            fixture.process_folders().is_empty(),
            "{order}: a process of the sandbox stays"
        );
    }
}

#[test]
fn a_keyboard_passed_from_a_stale_entry_before_play_is_stopped_by_its_own_entry() {
    let trees = Trees::new();
    // The pad left and udev has not removed its entry when a keyboard takes the number: the
    // choice reads the pad's stale marks and passes the keyboard's node.
    trees.arrive("event20", 80, KEYBOARD_DEVICE, KEYBOARD_ID);
    trees.entry(80, 1001, &JOYSTICK);
    let (fixture, running) = play(&trees);
    assert_eq!(running.breach(), None, "before the keyboard's own entry");

    let written = Instant::now();
    trees.entry(80, 2001, &KEYBOARD);
    let took = ended_within(&running, written, Duration::from_secs(3));
    assert!(
        took.is_some_and(|took| took < Duration::from_secs(2)),
        "{took:?}"
    );
    assert_eq!(
        running.breach(),
        Some(&Breach::Taken {
            node: trees.dev.join("input/event20")
        })
    );
    assert!(
        fixture.process_folders().is_empty(),
        "a process of the sandbox stays"
    );
}

#[test]
fn pads_reach_a_sandbox_only_with_the_watch_that_chose_them() {
    let trees = Trees::new();
    trees.arrive("event20", 80, PAD, PAD_ID);
    trees.entry(80, 1001, &JOYSTICK);
    let fixture = Fixture::new();
    fixture.open_session();
    let mut sandbox = fixture.sandbox(&["namespace".to_owned()]);
    sandbox.controllers = sandbox::select_controllers(&trees.dev, &trees.udev, &trees.sys);
    assert_eq!(
        sandbox.controllers,
        [InputNode {
            host: trees.dev.join("input/event20"),
            inside: PathBuf::from("/dev/input/event20"),
            sysfs: None,
        }]
    );

    let refused = fixture.start(&sandbox);
    assert!(matches!(refused, Err(Error::Unwatched)), "{refused:?}");
    // A watch that chose nothing yet.
    let watch = PadWatch::begin(&trees.devices()).unwrap();
    let refused = fixture.start_watched(&sandbox, watch);
    assert!(matches!(refused, Err(Error::Unwatched)), "{refused:?}");
    // A watch that chose the same names on another computer.
    let other = Trees::new();
    other.arrive("event20", 80, PAD, PAD_ID);
    other.entry(80, 1001, &JOYSTICK);
    let (watch, _) = other.watched();
    let refused = fixture.start_watched(&sandbox, watch);
    assert!(matches!(refused, Err(Error::Unwatched)), "{refused:?}");
    assert_eq!(fixture.output(), "");
}
