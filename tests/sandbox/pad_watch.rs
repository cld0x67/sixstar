//! The watch over the pads a sandbox gives the game: a device that takes a passed pad's device
//! number and is no gamepad stops the game, on fake trees and in a real sandbox.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use sixstar::engine::sandbox::{self, Breach, Error, InputNode, PadWatch, Running, SteamLists};

use crate::fixture::{Fixture, wait_until};
use crate::trees::{Kind, Trees};

const JOYSTICK: [&str; 1] = ["ID_INPUT_JOYSTICK=1"];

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
const NUMBER_PAD_DEVICE: &str = "platform/i2c-ASUE140D:00/input/input33";
const NUMBER_PAD_ID: (&str, &str) = ("04f3", "31b9");
const TOUCHPAD_DEVICE: &str = "platform/i2c-ASUE140A:00/input/input34";
const TOUCHPAD_ID: (&str, &str) = ("04f3", "3134");
const TABLET_DEVICE: &str = "pci0000:00/usb1/1-9/1-9:1.0/input/input35";
const TABLET_ID: (&str, &str) = ("056a", "00d0");
const MOTION_DEVICE: &str = "pci0000:00/usb1/1-10/1-10:1.0/input/input36";
const MOTION_ID: (&str, &str) = ("054c", "0ce6");
const KEY_ONLY_DEVICE: &str = "platform/platform/input/input37";
const KEY_ONLY_ID: (&str, &str) = ("0000", "0000");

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

/// Starts a game with the pad at `event20`, then lets it `leave`, lets a device `arrive`.
fn newcomer(leave: impl FnOnce(&Trees), arrive: impl FnOnce(&Trees) -> PathBuf) -> Newcomer {
    let trees = Trees::new();
    trees.arrive("event20", 80, PAD, PAD_ID, Kind::Pad);
    trees.entry(80, 1001, &JOYSTICK);
    let (fixture, running) = play(&trees);
    leave(&trees);
    let node = arrive(&trees);
    let appeared = Instant::now();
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
            |trees| trees.arrive("event20", 80, KEYBOARD_DEVICE, KEYBOARD_ID, Kind::Keyboard),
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
    let cases = [
        ("a mouse", MOUSE_DEVICE, MOUSE_ID, Kind::Mouse),
        (
            "a number pad",
            NUMBER_PAD_DEVICE,
            NUMBER_PAD_ID,
            Kind::NumberPad,
        ),
        ("a touchpad", TOUCHPAD_DEVICE, TOUCHPAD_ID, Kind::Touchpad),
        ("a tablet", TABLET_DEVICE, TABLET_ID, Kind::Tablet),
        ("a motion sensor", MOTION_DEVICE, MOTION_ID, Kind::Motion),
        (
            "a key-only device",
            KEY_ONLY_DEVICE,
            KEY_ONLY_ID,
            Kind::KeyOnly,
        ),
        (
            "a keyboard with joystick buttons",
            KEYBOARD_DEVICE,
            KEYBOARD_ID,
            Kind::KeyboardWithJoystick,
        ),
    ];
    for (case, device, id, kind) in cases {
        let stopped = newcomer(
            |trees| trees.leave("event20", 80),
            |trees| trees.arrive("event20", 80, device, id, kind),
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

fn move_the_class_folder(trees: &Trees) {
    fs::rename(
        trees.sys.join("class/input"),
        trees.root.join("sys/class/input-moved"),
    )
    .unwrap();
}

fn remove_the_class_folder(trees: &Trees) {
    fs::remove_dir_all(trees.sys.join("class/input")).unwrap();
}

#[test]
fn losing_sight_of_the_input_devices_stops_the_game() {
    let cases = [
        ("the node folder goes", remove_the_node_folder as fn(&Trees)),
        ("the kernel's class folder moves", move_the_class_folder),
        ("the kernel's class folder goes", remove_the_class_folder),
    ];
    for (case, lose) in cases {
        let trees = Trees::new();
        trees.arrive("event20", 80, PAD, PAD_ID, Kind::Pad);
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
fn losing_sight_of_udevs_folder_stops_nothing() {
    let trees = Trees::new();
    trees.arrive("event20", 80, PAD, PAD_ID, Kind::Pad);
    trees.entry(80, 1001, &JOYSTICK);
    let (fixture, running) = play(&trees);
    fs::rename(&trees.udev, trees.root.join("udev/moved")).unwrap();
    assert_eq!(
        ended_within(&running, Instant::now(), Duration::from_millis(1500)),
        None,
        "{:?}",
        running.breach()
    );

    // The control: the watch still runs, and a keyboard on a passed number stops the game.
    trees.leave("event20", 80);
    let node = trees.arrive("event20", 80, KEYBOARD_DEVICE, KEYBOARD_ID, Kind::Keyboard);
    let appeared = Instant::now();
    let took = ended_within(&running, appeared, Duration::from_secs(3));
    assert!(
        took.is_some_and(|took| took < Duration::from_secs(2)),
        "{took:?}"
    );
    assert_eq!(running.breach(), Some(&Breach::Taken { node }));
    assert!(
        fixture.process_folders().is_empty(),
        "a process of the sandbox stays"
    );
}

#[test]
fn an_event_node_at_another_name_with_a_passed_pads_number_stops_the_game() {
    let stopped = newcomer(
        |trees| trees.leave("event20", 80),
        |trees| trees.arrive("event33", 80, KEYBOARD_DEVICE, KEYBOARD_ID, Kind::Keyboard),
    );
    assert_eq!(
        stopped.breach,
        Some(Breach::Taken {
            node: stopped.node.clone()
        })
    );
    assert!(stopped.all_ended, "a process of the sandbox stays");
    assert!(
        stopped
            .took
            .is_some_and(|took| took < Duration::from_secs(2)),
        "{:?}",
        stopped.took
    );
}

#[test]
fn a_device_on_a_passed_number_whose_kernel_description_cannot_be_read_stops_the_game() {
    let cases = [
        (
            "no device number in /sys",
            newcomer(
                |trees| trees.leave("event20", 80),
                |trees| {
                    let node = trees.dev.join("input/event20");
                    fs::write(&node, "bytes of event20").unwrap();
                    node
                },
            ),
        ),
        (
            "no device description",
            newcomer(
                |trees| trees.leave("event20", 80),
                |trees| trees.event("event20", 80, None),
            ),
        ),
        (
            "capabilities cannot be read",
            newcomer(
                |trees| trees.leave("event20", 80),
                |trees| {
                    trees.arrive(
                        "event20",
                        80,
                        KEYBOARD_DEVICE,
                        KEYBOARD_ID,
                        Kind::Unreadable,
                    )
                },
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
        assert!(
            stopped
                .took
                .is_some_and(|took| took < Duration::from_secs(2)),
            "{case}: {:?}",
            stopped.took
        );
    }
}

#[test]
fn a_pad_back_in_its_own_number_a_device_on_another_number_and_another_pad_stop_nothing() {
    let trees = Trees::new();
    trees.arrive("event20", 80, PAD, PAD_ID, Kind::Pad);
    trees.entry(80, 1001, &JOYSTICK);
    trees.arrive("event22", 82, SECOND_PAD, SECOND_PAD_ID, Kind::Pad);
    trees.entry(82, 1002, &JOYSTICK);
    let (_fixture, running) = play(&trees);

    // The same pad comes back into its own number.
    trees.leave("event20", 80);
    trees.arrive("event20", 80, PAD, PAD_ID, Kind::Pad);
    // A keyboard takes a number no passed node had.
    trees.arrive("event21", 81, KEYBOARD_DEVICE, KEYBOARD_ID, Kind::Keyboard);
    // Another pad, sorted as a joystick alone, takes the second pad's number.
    trees.leave("event22", 82);
    trees.arrive("event22", 82, THIRD_PAD, THIRD_PAD_ID, Kind::Pad);
    // udev's folders and links beside the nodes are no devices.
    fs::create_dir_all(trees.dev.join("input/by-path")).unwrap();
    symlink("event20", trees.dev.join("input/pad-link")).unwrap();
    let changed = Instant::now();
    assert_eq!(
        ended_within(&running, changed, Duration::from_millis(1500)),
        None,
        "{:?}",
        running.breach()
    );
    assert_eq!(running.breach(), None);

    // The control: the watch still runs, and a keyboard on a passed number stops the game.
    trees.leave("event22", 82);
    let node = trees.arrive("event22", 82, SECOND_KEYBOARD, KEYBOARD_ID, Kind::Keyboard);
    let appeared = Instant::now();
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
            trees.arrive("event20", 80, PAD, PAD_ID, Kind::Pad);
            trees.entry(80, 1001, &JOYSTICK);
            watch
        }),
        ("the entry, then the node", |trees| {
            let watch = PadWatch::begin(&trees.devices()).unwrap();
            trees.entry(80, 1001, &JOYSTICK);
            trees.arrive("event20", 80, PAD, PAD_ID, Kind::Pad);
            watch
        }),
        (
            "the node before the watch starts, then its entry",
            |trees| {
                trees.arrive("event20", 80, PAD, PAD_ID, Kind::Pad);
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
                trees.arrive("event20", 80, PAD, PAD_ID, Kind::Pad);
                watch
            },
        ),
    ];
    for (order, arrange) in orders {
        let trees = Trees::new();
        let mut watch = arrange(&trees);
        let chosen = watch.select(SteamLists::Absent);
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
        // The chosen pad's own events stop nothing.
        assert_eq!(
            ended_within(&running, Instant::now(), Duration::from_millis(1500)),
            None,
            "{order}: {:?}",
            running.breach()
        );

        // The control: the watch still runs, and a keyboard on the pad's number stops the game.
        trees.leave("event20", 80);
        let node = trees.arrive("event20", 80, KEYBOARD_DEVICE, KEYBOARD_ID, Kind::Keyboard);
        let appeared = Instant::now();
        let took = ended_within(&running, appeared, Duration::from_secs(3));
        assert!(
            took.is_some_and(|took| took < Duration::from_secs(2)),
            "{order}: {took:?}"
        );
        assert_eq!(running.breach(), Some(&Breach::Taken { node }), "{order}");
    }
}

#[test]
fn a_keyboard_on_a_passed_number_stops_the_game_whichever_order_a_pads_late_entry_lands() {
    for pad_entry_first in [false, true] {
        let order = if pad_entry_first {
            "the pad's late entry, then the keyboard"
        } else {
            "the keyboard, then the pad's late entry"
        };
        let trees = Trees::new();
        trees.arrive("event20", 80, PAD, PAD_ID, Kind::Pad);
        trees.entry(80, 1001, &JOYSTICK);
        let (fixture, running) = play(&trees);

        // The pad leaves, comes back and leaves again before udev has written its entry, and a
        // keyboard takes the number. Its node and the pad's late entry land back to back.
        trees.leave("event20", 80);
        trees.arrive("event20", 80, PAD, PAD_ID, Kind::Pad);
        fs::remove_file(trees.dev.join("input/event20")).unwrap();
        fs::remove_dir_all(trees.sys.join("class/input/event20")).unwrap();
        let write_pad_entry = |trees: &Trees| trees.entry(80, 1101, &JOYSTICK);
        let arrive_keyboard = |trees: &Trees| {
            trees.arrive("event20", 80, KEYBOARD_DEVICE, KEYBOARD_ID, Kind::Keyboard)
        };
        let (appeared, node) = if pad_entry_first {
            write_pad_entry(&trees);
            let appeared = Instant::now();
            let node = arrive_keyboard(&trees);
            (appeared, node)
        } else {
            let appeared = Instant::now();
            let node = arrive_keyboard(&trees);
            write_pad_entry(&trees);
            (appeared, node)
        };
        let took = ended_within(&running, appeared, Duration::from_secs(3));
        assert!(
            took.is_some_and(|took| took < Duration::from_secs(2)),
            "{order}: {took:?}"
        );
        assert_eq!(running.breach(), Some(&Breach::Taken { node }), "{order}");
        assert!(
            fixture.process_folders().is_empty(),
            "{order}: a process of the sandbox stays"
        );
    }
}

#[test]
fn a_pad_udevs_hardware_database_marks_a_joystick_stops_nothing_by_its_own_arrivals() {
    for (case, kind) in [
        ("rudder pedals", Kind::Pedals),
        ("a pad with four keyboard keys", Kind::PadWithKeyboardKeys),
    ] {
        // The pad's node arrives between the watch's start and the choice.
        let trees = Trees::new();
        let mut watch = PadWatch::begin(&trees.devices()).unwrap();
        trees.arrive("event20", 80, PAD, PAD_ID, kind);
        trees.entry(80, 1001, &JOYSTICK);
        let chosen = watch.select(SteamLists::Absent);
        assert_eq!(
            chosen,
            [InputNode {
                host: trees.dev.join("input/event20"),
                inside: PathBuf::from("/dev/input/event20"),
                sysfs: None,
            }],
            "{case}"
        );
        let fixture = Fixture::new();
        fixture.open_session();
        let mut sandbox = fixture.sandbox(&["namespace".to_owned(), "stay".to_owned()]);
        sandbox.controllers = chosen;
        let running = fixture.start_watched(&sandbox, watch).unwrap();
        wait_until("the game runs", || {
            fixture.answers().contains("namespace = ")
        });
        assert_eq!(
            ended_within(&running, Instant::now(), Duration::from_millis(1500)),
            None,
            "{case}, its arrival at the start: {:?}",
            running.breach()
        );

        // The pad comes back into its own number.
        trees.leave("event20", 80);
        trees.arrive("event20", 80, PAD, PAD_ID, kind);
        assert_eq!(
            ended_within(&running, Instant::now(), Duration::from_millis(1500)),
            None,
            "{case}, back in its number: {:?}",
            running.breach()
        );

        // The control: a keyboard on the pad's number stops the game.
        trees.leave("event20", 80);
        let node = trees.arrive("event20", 80, KEYBOARD_DEVICE, KEYBOARD_ID, Kind::Keyboard);
        let took = ended_within(&running, Instant::now(), Duration::from_secs(3));
        assert!(
            took.is_some_and(|took| took < Duration::from_secs(2)),
            "{case}: {took:?}"
        );
        assert_eq!(running.breach(), Some(&Breach::Taken { node }), "{case}");
    }
}

#[test]
fn a_keyboard_chosen_from_a_departed_pads_entry_stops_the_game_when_it_comes_back() {
    let trees = Trees::new();
    trees.arrive("event20", 80, KEYBOARD_DEVICE, KEYBOARD_ID, Kind::Keyboard);
    trees.entry(80, 1001, &JOYSTICK);
    let (fixture, running) = play(&trees);

    trees.leave("event20", 80);
    let node = trees.arrive("event20", 80, KEYBOARD_DEVICE, KEYBOARD_ID, Kind::Keyboard);
    let took = ended_within(&running, Instant::now(), Duration::from_secs(3));
    assert!(
        took.is_some_and(|took| took < Duration::from_secs(2)),
        "{took:?}"
    );
    assert_eq!(running.breach(), Some(&Breach::Taken { node }));
    assert!(
        fixture.process_folders().is_empty(),
        "a process of the sandbox stays"
    );
}

#[test]
fn pads_reach_a_sandbox_only_with_the_watch_that_chose_them() {
    let trees = Trees::new();
    trees.arrive("event20", 80, PAD, PAD_ID, Kind::Pad);
    trees.entry(80, 1001, &JOYSTICK);
    let fixture = Fixture::new();
    fixture.open_session();
    let mut sandbox = fixture.sandbox(&["namespace".to_owned()]);
    sandbox.controllers =
        sandbox::select_controllers(&trees.dev, &trees.udev, &trees.sys, SteamLists::Absent);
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
    other.arrive("event20", 80, PAD, PAD_ID, Kind::Pad);
    other.entry(80, 1001, &JOYSTICK);
    let (watch, _) = other.watched();
    let refused = fixture.start_watched(&sandbox, watch);
    assert!(matches!(refused, Err(Error::Unwatched)), "{refused:?}");
    assert_eq!(fixture.output(), "");
}
