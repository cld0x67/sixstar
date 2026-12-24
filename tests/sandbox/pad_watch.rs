//! The watch over the pads a sandbox gives the game: a device that takes a passed pad's device
//! number and is no gamepad stops the game, on fake trees and in a real sandbox.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use sixstar::engine::sandbox::{
    self, Breach, Error, InputNode, PadWatch, RawNodes, Running, SteamLists, Sysfs, VirtualPad,
};

use crate::fixture::{Fixture, wait_until};
use crate::trees::{Kind, Reports, Trees};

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
/// HID devices, whose folders hold their raw node and their input devices.
const PAD_HID: &str = "virtual/misc/uhid/0005:054C:0CE6.0005";
const KEYBOARD_HID: &str = "pci0000:00/usb1/1-3/1-3:1.0/0003:046D:C31C.0008";
const SECOND_KEYBOARD_HID: &str = "pci0000:00/usb1/1-6/1-6:1.0/0003:046D:C31C.0009";

/// A stand-in game in a real sandbox that runs until it is stopped, given the pads of `trees` that
/// a watch chose.
fn play(trees: &Trees) -> (Fixture, Running) {
    let fixture = Fixture::new();
    fixture.open_session();
    let (watch, chosen) = trees.watched(RawNodes::Passed);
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
    newcomer_to(&trees, leave, arrive)
}

/// [`newcomer`] to a game with the pads of `trees`.
fn newcomer_to(
    trees: &Trees,
    leave: impl FnOnce(&Trees),
    arrive: impl FnOnce(&Trees) -> PathBuf,
) -> Newcomer {
    let (fixture, running) = play(trees);
    leave(trees);
    let node = arrive(trees);
    let appeared = Instant::now();
    let took = ended_within(&running, appeared, Duration::from_secs(3));
    Newcomer {
        node,
        took,
        breach: running.breach().cloned(),
        all_ended: took.is_some() && fixture.process_folders().is_empty(),
    }
}

/// Fake trees with a Bluetooth pad at `event20` whose raw node is `hidraw3`.
fn pad_with_a_raw_node() -> Trees {
    let trees = Trees::new();
    let input = format!("{PAD_HID}/input/input20");
    trees.arrive("event20", 80, &input, SECOND_PAD_ID, Kind::Pad);
    trees.entry(80, 1001, &JOYSTICK);
    trees.raw(PAD_HID, "hidraw3", Reports::Pad);
    let (_, chosen) = trees.watched(RawNodes::Passed);
    let inside: Vec<_> = chosen.into_iter().map(|node| node.inside).collect();
    assert_eq!(
        inside,
        [Path::new("/dev/input/event20"), Path::new("/dev/hidraw3")]
    );
    trees
}

/// The pad of [`pad_with_a_raw_node`] leaves with both its nodes.
fn the_pad_leaves(trees: &Trees) {
    trees.leave("event20", 80);
    trees.raw_leaves(PAD_HID, "hidraw3");
}

/// A keyboard arrives on the pad's raw number, its event node on a number no pad had.
fn a_keyboard_takes_the_raw_number(trees: &Trees) -> PathBuf {
    let input = format!("{KEYBOARD_HID}/input/input31");
    trees.arrive("event21", 81, &input, KEYBOARD_ID, Kind::Keyboard);
    trees.raw(KEYBOARD_HID, "hidraw3", Reports::Keyboard)
}

#[test]
fn a_keyboard_that_takes_a_passed_pads_number_stops_the_game_within_2_s_in_19_of_20_runs() {
    stops_within_2_s_in_19_of_20_runs(|| {
        newcomer(
            |trees| trees.leave("event20", 80),
            |trees| trees.arrive("event20", 80, KEYBOARD_DEVICE, KEYBOARD_ID, Kind::Keyboard),
        )
    });
}

/// Over a second, because each run starts and stops a sandbox of its own.
#[test]
fn a_keyboard_that_takes_a_passed_raw_nodes_number_stops_the_game_within_2_s_in_19_of_20_runs() {
    stops_within_2_s_in_19_of_20_runs(|| {
        newcomer_to(
            &pad_with_a_raw_node(),
            the_pad_leaves,
            a_keyboard_takes_the_raw_number,
        )
    });
}

/// Over a second, because a device that shows itself neither a gamepad nor anything else has one
/// second to do so.
#[test]
fn a_device_on_a_passed_raw_number_that_is_no_gamepad_alone_stops_the_game_within_2_s() {
    type Arrive = fn(&Trees) -> PathBuf;
    let cases: [(&str, Arrive); 10] = [
        ("a keyboard's reports, without an input device", |trees| {
            trees.raw(KEYBOARD_HID, "hidraw3", Reports::Keyboard)
        }),
        ("a mouse whose reports do not say so", |trees| {
            let input = format!("{KEYBOARD_HID}/input/input32");
            trees.arrive("event21", 81, &input, MOUSE_ID, Kind::Mouse);
            trees.raw(KEYBOARD_HID, "hidraw3", Reports::Pad)
        }),
        ("a keyboard's interface of the maker's own", |trees| {
            trees.raw(KEYBOARD_HID, "hidraw3", Reports::VendorOnly)
        }),
        ("an input device marked neither", |trees| {
            let input = format!("{KEYBOARD_HID}/input/input37");
            trees.arrive("event21", 81, &input, KEY_ONLY_ID, Kind::KeyOnly);
            trees.raw(KEYBOARD_HID, "hidraw3", Reports::VendorOnly)
        }),
        ("a device whose ids cannot be read", |trees| {
            trees.raw(KEYBOARD_HID, "hidraw3", Reports::PadWithoutIds)
        }),
        ("a node without an entry in /sys", |trees| {
            let node = trees.dev.join("hidraw3");
            fs::write(&node, "bytes of hidraw3").unwrap();
            node
        }),
        ("another pad that grows a keyboard", |trees| {
            let pad = format!("{KEYBOARD_HID}/input/input40");
            trees.arrive("event21", 81, &pad, THIRD_PAD_ID, Kind::Pad);
            let node = trees.raw(KEYBOARD_HID, "hidraw3", Reports::OtherPad);
            // The watch has judged the pad by then.
            thread::sleep(Duration::from_millis(200));
            let keys = format!("{KEYBOARD_HID}/input/input41");
            trees.arrive("event22", 82, &keys, KEYBOARD_ID, Kind::Keyboard);
            node
        }),
        (
            "another pad with a part udev later marks a keyboard",
            |trees| {
                let pad = format!("{KEYBOARD_HID}/input/input40");
                trees.arrive("event21", 81, &pad, THIRD_PAD_ID, Kind::Pad);
                let part = format!("{KEYBOARD_HID}/input/input41");
                trees.arrive("event22", 82, &part, THIRD_PAD_ID, Kind::Motion);
                let node = trees.raw(KEYBOARD_HID, "hidraw3", Reports::OtherPad);
                // The watch has judged the pad by then.
                thread::sleep(Duration::from_millis(200));
                trees.input_entry("input41", 1000);
                trees.entry(82, 1001, &["ID_INPUT_KEYBOARD=1"]);
                node
            },
        ),
        (
            "another interface with the pad's maker and product",
            |trees| trees.raw(KEYBOARD_HID, "hidraw3", Reports::PadsOtherInterface),
        ),
        ("a Steam Controller", |trees| {
            trees.raw(KEYBOARD_HID, "hidraw3", Reports::Valves)
        }),
    ];
    for (case, arrive) in cases {
        let stopped = newcomer_to(&pad_with_a_raw_node(), the_pad_leaves, arrive);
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

/// The game has the raw node of a pad of which udev has marked nothing yet: a mark that comes
/// later stops the game, and so does the end of udev's folder, where no mark could be seen.
#[test]
fn the_pads_own_raw_node_stops_the_game_when_udev_marks_it_later_or_can_no_longer_be_read() {
    type Happens = fn(&Trees);
    let cases: [(&str, Happens, Option<&str>); 3] = [
        (
            "udev marks a part of the pad as a mouse",
            |trees| {
                trees.input_entry("input23", 1000);
                trees.entry(83, 1001, &["ID_INPUT_MOUSE=1"]);
            },
            Some("hidraw3"),
        ),
        (
            "udev's folder goes",
            |trees| fs::rename(&trees.udev, trees.root.join("udev/moved")).unwrap(),
            None,
        ),
        (
            "a mark in the folder that replaced udev's",
            |trees| {
                let moment = Duration::from_millis(100);
                fs::rename(&trees.udev, trees.root.join("udev/moved")).unwrap();
                thread::sleep(moment);
                fs::create_dir_all(&trees.udev).unwrap();
                thread::sleep(moment);
                trees.input_entry("input23", 1000);
                trees.entry(83, 1001, &["ID_INPUT_MOUSE=1"]);
            },
            Some("hidraw3"),
        ),
    ];
    for (case, happens, taken) in cases {
        let trees = pad_with_a_raw_node();
        let part = format!("{PAD_HID}/input/input23");
        trees.arrive("event23", 83, &part, SECOND_PAD_ID, Kind::Touchpad);
        let (_fixture, running) = play(&trees);
        assert_eq!(running.breach(), None, "{case}");
        happens(&trees);
        let took = ended_within(&running, Instant::now(), Duration::from_secs(3));
        assert!(
            took.is_some_and(|took| took < Duration::from_secs(2)),
            "{case}: {took:?}"
        );
        let breach = taken.map_or(Breach::Lost, |node| Breach::Taken {
            node: trees.dev.join(node),
        });
        assert_eq!(running.breach(), Some(&breach), "{case}");
    }
}

/// A player pulls the pad's cable: the kernel takes the pad's ids and reports before its raw node,
/// and udev writes about another device in between. Over a second, because it waits out the time a
/// device that cannot be read has.
#[test]
fn a_pad_that_leaves_stops_nothing_and_a_keyboard_on_its_raw_number_stops_the_game_at_once() {
    let trees = pad_with_a_raw_node();
    let (_fixture, running) = play(&trees);
    trees.raw_starts_to_leave(PAD_HID);
    trees.entry(90, 1, &[]);
    thread::sleep(Duration::from_millis(200));
    assert_eq!(running.breach(), None, "the pad is leaving");
    trees.leave("event20", 80);
    trees.raw_is_gone(PAD_HID, "hidraw3");
    assert_eq!(
        ended_within(&running, Instant::now(), Duration::from_millis(1500)),
        None,
        "the pad is gone: {:?}",
        running.breach()
    );

    let node = a_keyboard_takes_the_raw_number(&trees);
    let took = ended_within(&running, Instant::now(), Duration::from_secs(3));
    assert!(
        took.is_some_and(|took| took < Duration::from_secs(1)),
        "{took:?}"
    );
    assert_eq!(running.breach(), Some(&Breach::Taken { node }));
}

/// Over a second, because it waits out the time a device has to show itself a gamepad.
#[test]
fn pads_that_make_their_raw_node_first_and_devices_on_other_numbers_stop_nothing() {
    const PAD_BY_CABLE: &str = "pci0000:00/usb1/1-2/1-2:1.3/0003:054C:0CE6.0006";
    const OTHER_PAD_HID: &str = "pci0000:00/usb1/1-5/1-5:1.0/0003:2DC8:3106.0007";
    const PEDALS_HID: &str = "pci0000:00/usb1/1-6/1-6:1.0/0003:258A:2022.0008";
    const WHEEL_HID: &str = "virtual/misc/uhid/0005:1234:5678.0010";
    const WHEEL_BY_CABLE: &str = "pci0000:00/usb1/1-8/1-8:1.0/0003:1234:5678.0011";
    const WHEEL_ID: (&str, &str) = ("1234", "5678");
    // The kernel asks a pad several things between its raw node and its input devices, for longer
    // than a device has that nothing shows to be a gamepad.
    let asking = Duration::from_millis(1300);
    let trees = pad_with_a_raw_node();
    let input = format!("{WHEEL_HID}/input/input24");
    trees.arrive("event24", 84, &input, WHEEL_ID, Kind::Pad);
    trees.entry(84, 1002, &JOYSTICK);
    trees.raw(WHEEL_HID, "hidraw5", Reports::Wheel);
    let (_fixture, running) = play(&trees);

    // Both come back into their own numbers on the other bus. The wheel's reports name no gamepad,
    // and it shows no input device to the end.
    trees.leave("event24", 84);
    trees.raw_leaves(WHEEL_HID, "hidraw5");
    the_pad_leaves(&trees);
    trees.raw(WHEEL_BY_CABLE, "hidraw5", Reports::WheelByCable);
    trees.raw(PAD_BY_CABLE, "hidraw3", Reports::PadByCable);
    thread::sleep(asking);
    let input = format!("{PAD_BY_CABLE}/input/input50");
    trees.arrive("event20", 80, &input, SECOND_PAD_ID, Kind::Pad);
    // A keyboard's raw node takes a number no passed node had.
    trees.raw(KEYBOARD_HID, "hidraw4", Reports::Keyboard);
    thread::sleep(Duration::from_millis(300));
    assert_eq!(running.breach(), None, "the pad back in its numbers");

    // Another pad takes both numbers.
    trees.leave("event20", 80);
    trees.raw_leaves(PAD_BY_CABLE, "hidraw3");
    trees.raw(OTHER_PAD_HID, "hidraw3", Reports::OtherPad);
    thread::sleep(asking);
    let input = format!("{OTHER_PAD_HID}/input/input60");
    trees.arrive("event20", 80, &input, THIRD_PAD_ID, Kind::Pad);
    thread::sleep(Duration::from_millis(300));
    assert_eq!(running.breach(), None, "another pad in both numbers");

    // Pedals that udev alone marks take the raw number. Their event node has a number udev still
    // holds a departed keyboard's entry for.
    trees.leave("event20", 80);
    trees.raw_leaves(OTHER_PAD_HID, "hidraw3");
    trees.entry(85, 500, &["ID_INPUT_KEYBOARD=1"]);
    trees.input_entry("input61", 1000);
    let input = format!("{PEDALS_HID}/input/input61");
    trees.arrive("event25", 85, &input, THIRD_PAD_ID, Kind::Pedals);
    trees.raw(PEDALS_HID, "hidraw3", Reports::VendorOnly);
    thread::sleep(Duration::from_millis(300));
    trees.entry(85, 1001, &JOYSTICK);
    assert_eq!(
        ended_within(&running, Instant::now(), Duration::from_millis(1500)),
        None,
        "{:?}",
        running.breach()
    );
    assert_eq!(running.breach(), None);

    // The control: the watch still runs.
    trees.leave("event25", 85);
    trees.raw_leaves(PEDALS_HID, "hidraw3");
    let node = trees.raw(SECOND_KEYBOARD_HID, "hidraw3", Reports::Keyboard);
    let took = ended_within(&running, Instant::now(), Duration::from_secs(3));
    assert!(
        took.is_some_and(|took| took < Duration::from_secs(2)),
        "{took:?}"
    );
    assert_eq!(running.breach(), Some(&Breach::Taken { node }));
}

fn stops_within_2_s_in_19_of_20_runs(mut run_once: impl FnMut() -> Newcomer) {
    let mut took = Vec::new();
    for run in 0..20 {
        let keyboard = run_once();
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
        (
            "letters that sort as a joystick alone",
            KEYBOARD_DEVICE,
            KEYBOARD_ID,
            Kind::LettersWithJoystick,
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
        let chosen = watch.select(SteamLists::Absent, RawNodes::Withheld);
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
        trees.input_entry("input20", 1000);
        trees.entry(80, 1001, &JOYSTICK);
        let chosen = watch.select(SteamLists::Absent, RawNodes::Withheld);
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

/// A keyboard that a rule of the person's own marks as a pad and nothing else.
#[test]
fn a_keyboard_udev_itself_marks_as_a_pad_stops_the_game_when_it_comes_back() {
    let trees = Trees::new();
    trees.arrive("event20", 80, KEYBOARD_DEVICE, KEYBOARD_ID, Kind::Keyboard);
    trees.input_entry("input31", 1000);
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
        sandbox::select_controllers(&trees.devices(), SteamLists::Absent, RawNodes::Withheld);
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
    let (watch, _) = other.watched(RawNodes::Withheld);
    let refused = fixture.start_watched(&sandbox, watch);
    assert!(matches!(refused, Err(Error::Unwatched)), "{refused:?}");
    assert_eq!(fixture.output(), "");
}

/// A node whose paths lead elsewhere than to a pad is refused by the path that does, and nothing
/// starts.
#[test]
fn a_node_with_a_path_no_pad_has_is_refused_by_that_path() {
    let node = |host: &str, inside: &str| InputNode {
        host: PathBuf::from(host),
        inside: PathBuf::from(inside),
        sysfs: None,
    };
    let virtual_pad = |host: &str, inside: &str, link: &str| InputNode {
        sysfs: Some(Sysfs::Virtual(VirtualPad {
            host: PathBuf::from(host),
            inside: PathBuf::from(inside),
            link: PathBuf::from(link),
            target: PathBuf::from("../../devices/virtual/input/input9/event9"),
        })),
        ..node("/dev/input/event9", "/dev/input/event9")
    };
    let folder = "/sys/devices/virtual/input/input9";
    let link = "/sys/class/input/event9";
    let trees = Trees::new();
    let fixture = Fixture::new();
    fixture.open_session();
    for (wrong, path) in [
        (
            node("dev/input/event9", "/dev/input/event9"),
            "dev/input/event9",
        ),
        (
            node("/dev/input/../sda", "/dev/input/sda"),
            "/dev/input/../sda",
        ),
        (node("/dev/hidraw9", "/etc/hidraw9"), "/etc/hidraw9"),
        (
            node("/dev/hidraw9", "/dev/../etc/hidraw9"),
            "/dev/../etc/hidraw9",
        ),
        (
            node("/dev/input/event8", "/dev/input/event9"),
            "/dev/input/event9",
        ),
        (virtual_pad("/home/devices", folder, link), "/home/devices"),
        (
            virtual_pad(folder, "/sys/devices/pci0000:00", link),
            "/sys/devices/pci0000:00",
        ),
        (virtual_pad(folder, folder, "/etc/event9"), "/etc/event9"),
        (
            virtual_pad(folder, folder, "/sys/class/input/event8"),
            "/sys/class/input/event8",
        ),
    ] {
        let mut sandbox = fixture.sandbox(&["namespace".to_owned()]);
        sandbox.controllers = vec![wrong];
        let watch = PadWatch::begin(&trees.devices()).unwrap();
        let refused = fixture.start_watched(&sandbox, watch);
        assert!(
            matches!(&refused, Err(Error::Node(named)) if named == Path::new(path)),
            "{path}: {refused:?}"
        );
    }
    assert_eq!(fixture.output(), "");
}
