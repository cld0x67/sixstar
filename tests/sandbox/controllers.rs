//! Which input nodes the Controllers switch gives the game, on fake trees and in the sandbox.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;

use sixstar::engine::sandbox::{
    self, Devices, InputNode, PadWatch, RawEntry, RawNodes, Sandbox, SteamLists, Sysfs, VirtualPad,
};

use crate::fixture::{self, Fixture, wait_until};
use crate::probe;
use crate::trees::{HID_NAME, Kind, PAD_HID_ID, Reports, Trees, describe};

#[test]
fn only_the_event_nodes_udev_marks_as_joysticks_are_chosen() {
    let trees = Trees::new();
    let joystick = ["ID_INPUT_JOYSTICK=1"];
    let pad_b = trees.event("event2", 70, Some(&joystick));
    let pad_a = trees.event("event10", 68, Some(&joystick));
    trees.event("event1", 64, Some(&["ID_INPUT_KEYBOARD=1"]));
    trees.event("event3", 65, Some(&["ID_INPUT_MOUSE=1"]));
    trees.event(
        "event4",
        66,
        Some(&["ID_INPUT_JOYSTICK=1", "ID_INPUT_KEYBOARD=1"]),
    );
    trees.event(
        "event5",
        67,
        Some(&["ID_INPUT_JOYSTICK=1", "ID_INPUT_MOUSE=1"]),
    );
    trees.event("event6", 71, Some(&["ID_INPUT=1"]));
    trees.event("event7", 72, None);
    trees.event("event8", 73, Some(&["ID_INPUT_JOYSTICK=0"]));
    trees.event("event9", 74, Some(&joystick));
    fs::remove_file(trees.sys.join("class/input/event9/dev")).unwrap();
    trees.event("event11", 75, Some(&joystick));
    fs::write(trees.sys.join("class/input/event11/dev"), "13\n").unwrap();
    // A joystick node with a real device number and marks, kept out only by its name.
    trees.event("js0", 76, Some(&joystick));
    for name in ["mice", "mouse0"] {
        fs::write(trees.dev.join("input").join(name), "not an event").unwrap();
    }
    for folder in ["by-id", "by-path"] {
        let folder = trees.dev.join("input").join(folder);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("entry"), "a link").unwrap();
    }
    assert_eq!(
        chosen(&trees, SteamLists::Absent),
        [
            InputNode {
                host: pad_a,
                inside: PathBuf::from("/dev/input/event10"),
                sysfs: None,
            },
            InputNode {
                host: pad_b,
                inside: PathBuf::from("/dev/input/event2"),
                sysfs: None,
            },
        ]
    );

    let chosen_by = |udev: PathBuf| {
        let devices = Devices {
            udev,
            ..trees.devices()
        };
        sandbox::select_controllers(&devices, SteamLists::Absent, RawNodes::Withheld)
    };
    assert_eq!(chosen_by(trees.root.join("missing")), Vec::new());

    let locked = trees.root.join("locked-udev");
    fs::create_dir_all(&locked).unwrap();
    let number = fs::read_to_string(trees.sys.join("class/input/event2/dev")).unwrap();
    fs::write(
        locked.join(format!("c{}", number.trim())),
        "E:ID_INPUT_JOYSTICK=1\n",
    )
    .unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let selected = chosen_by(locked.clone());
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(selected, Vec::new());
}

#[test]
fn each_marked_pad_is_chosen_alone_without_any_hidraw_node() {
    let trees = Trees::new();
    let joystick = ["ID_INPUT_JOYSTICK=1"];
    let event20 = trees.event("event20", 80, Some(&joystick));
    trees.hidraw("event20", "hidraw3", Some(0o600));
    let event21 = trees.event("event21", 81, Some(&joystick));
    trees.hidraw("event21", "hidraw4", None);
    let event22 = trees.event("event22", 82, Some(&joystick));
    trees.hidraw("event22", "hidraw5", Some(0o400));
    let event23 = trees.event("event23", 83, Some(&joystick));
    trees.hidraw("event23", "hidraw6", Some(0o000));
    let event24 = trees.event("event24", 84, Some(&joystick));

    // A keyboard whose one HID device also reports as a gamepad: its own node is not chosen, and
    // the openable hidraw node the device shares is never chosen either.
    let keyboard_pad = trees.event("event30", 90, Some(&joystick));
    trees.hidraw("event30", "hidraw7", Some(0o600));
    trees.event(
        "event31",
        91,
        Some(&["ID_INPUT_KEY=1", "ID_INPUT_KEYBOARD=1"]),
    );
    trees.share("event31", "event30", Kind::Keyboard);

    // A gamepad with touchpad and motion nodes of its own keeps its event node alone.
    let touch_pad = trees.event("event32", 92, Some(&joystick));
    trees.hidraw("event32", "hidraw8", Some(0o600));
    trees.event("event33", 93, Some(&["ID_INPUT_TOUCHPAD=1"]));
    trees.share("event33", "event32", Kind::Touchpad);
    trees.event("event34", 94, Some(&["ID_INPUT_ACCELEROMETER=1"]));
    trees.share("event34", "event32", Kind::Motion);

    trees.event("event1", 64, Some(&["ID_INPUT_KEYBOARD=1"]));
    trees.hidraw("event1", "hidraw0", Some(0o600));

    let other = trees.sys.join("devices/other/hidraw/hidraw9");
    fs::create_dir_all(&other).unwrap();
    let hidraw9 = trees.dev.join("hidraw9");
    fs::write(&hidraw9, "another device").unwrap();
    fs::set_permissions(&hidraw9, fs::Permissions::from_mode(0o600)).unwrap();

    assert_eq!(
        chosen(&trees, SteamLists::Absent),
        [
            InputNode {
                host: event20,
                inside: PathBuf::from("/dev/input/event20"),
                sysfs: None,
            },
            InputNode {
                host: event21,
                inside: PathBuf::from("/dev/input/event21"),
                sysfs: None,
            },
            InputNode {
                host: event22,
                inside: PathBuf::from("/dev/input/event22"),
                sysfs: None,
            },
            InputNode {
                host: event23,
                inside: PathBuf::from("/dev/input/event23"),
                sysfs: None,
            },
            InputNode {
                host: event24,
                inside: PathBuf::from("/dev/input/event24"),
                sysfs: None,
            },
            InputNode {
                host: keyboard_pad,
                inside: PathBuf::from("/dev/input/event30"),
                sysfs: None,
            },
            InputNode {
                host: touch_pad,
                inside: PathBuf::from("/dev/input/event32"),
                sysfs: None,
            },
        ]
    );
}

/// A pad leaves its device number to another device just before Play, while udev still has the
/// pad's entry for that number. The device is judged by what the kernel says of it, and udev's mark
/// counts against the kernel only when it is provably the device's own.
#[test]
fn a_device_on_a_departed_pads_number_is_not_chosen_from_the_pads_old_entry() {
    const PAD_DEVICE: &str = "pci0000:00/usb1/1-2/1-2:1.0/input/input20";
    const NEXT_DEVICE: &str = "pci0000:00/usb1/1-3/1-3:1.0/input/input31";
    let joystick = ["ID_INPUT_JOYSTICK=1"];
    for (case, kind, own_entry, is_chosen) in [
        ("a keyboard", Kind::Keyboard, None, false),
        // udev has taken the device itself, and not yet its event node.
        (
            "a keyboard udev has seen",
            Kind::Keyboard,
            Some(2000),
            false,
        ),
        ("a mouse", Kind::Mouse, None, false),
        ("a key-only device", Kind::KeyOnly, None, false),
        (
            "a device without a description",
            Kind::Unreadable,
            None,
            false,
        ),
        ("pedals before udev took them", Kind::Pedals, None, false),
        ("another pad", Kind::Pad, None, true),
        // The controls: the entry is the device's own, as udev saw the device before its node.
        ("pedals udev marks", Kind::Pedals, Some(1000), true),
        (
            "a pad with keyboard keys udev marks",
            Kind::PadWithKeyboardKeys,
            Some(1000),
            true,
        ),
    ] {
        let trees = Trees::new();
        trees.arrive("event20", 80, PAD_DEVICE, XBOX, Kind::Pad);
        trees.input_entry("input20", 1000);
        trees.entry(80, 1001, &joystick);
        let pad = real_node(&trees, "event20");
        assert_eq!(
            chosen(&trees, SteamLists::Absent),
            std::slice::from_ref(&pad),
            "{case}"
        );

        trees.leave("event20", 80);
        trees.entry(80, 1001, &joystick);
        trees.arrive("event20", 80, NEXT_DEVICE, OTHER_VIRTUAL, kind);
        if let Some(seen) = own_entry {
            trees.input_entry("input31", seen);
        }
        let expected = if is_chosen { vec![pad] } else { Vec::new() };
        assert_eq!(chosen(&trees, SteamLists::Absent), expected, "{case}");
    }
}

/// Play right after a pad was plugged in, while udev has not written the pad's entry: the kernel's
/// description finds it, and keeps out what can type or point, though udev's own sort may call it
/// a joystick.
#[test]
fn a_pad_is_chosen_before_udev_has_written_its_entry() {
    const HID: &str = "pci0000:00/usb1/1-2/1-2:1.0/0003:054C:0CE6.0005";
    for (case, old_entry, own_entry) in [
        ("no entry", false, None),
        ("a departed keyboard's entry", true, None),
        (
            "a departed keyboard's entry, and udev has seen the pad",
            true,
            Some(2000),
        ),
    ] {
        let both = ["/dev/input/event20", "/dev/hidraw3"];
        for (device, kind, expected) in [
            ("a DualSense", Kind::Pad, &both[..]),
            ("an Xbox pad", Kind::XboxPad, &both),
            ("a Switch pad", Kind::SwitchPad, &both),
            ("a keyboard", Kind::Keyboard, &[]),
            ("letters beside a joystick", Kind::LettersWithJoystick, &[]),
            ("a mouse with more axes", Kind::MouseWithAxes, &[]),
        ] {
            let trees = Trees::new();
            if old_entry {
                trees.entry(80, 1001, &["ID_INPUT_KEYBOARD=1"]);
            }
            let input = format!("{HID}/input/input20");
            trees.arrive("event20", 80, &input, ("054c", "0ce6"), kind);
            trees.raw(HID, "hidraw3", Reports::Pad);
            if let Some(seen) = own_entry {
                trees.input_entry("input20", seen);
            }
            let chosen =
                sandbox::select_controllers(&trees.devices(), SteamLists::Absent, RawNodes::Passed);
            let inside: Vec<_> = chosen
                .iter()
                .filter_map(|node| node.inside.to_str())
                .collect();
            assert_eq!(inside, expected, "{device}, {case}");
        }
    }
}

/// The raw nodes chosen beside the pads of `trees`, by name.
fn raw_names(trees: &Trees) -> Vec<String> {
    sandbox::select_controllers(&trees.devices(), SteamLists::Absent, RawNodes::Passed)
        .iter()
        .filter_map(|node| node.inside.strip_prefix("/dev").ok()?.to_str())
        .filter(|name| name.starts_with("hidraw"))
        .map(ToOwned::to_owned)
        .collect()
}

/// A raw node carries every report of its HID device, so it goes to the game only when nothing of
/// that device types or points; whatever cannot be read keeps it back. The pad's event node goes in
/// each case.
#[test]
fn a_raw_node_is_chosen_only_beside_a_pad_that_is_nothing_else() {
    type Arrange = fn(&Trees);
    let joystick = ["ID_INPUT_JOYSTICK=1"];
    let trees = Trees::new();
    let pad = trees.event("event20", 80, Some(&joystick));
    let raw = trees.hidraw("event20", "hidraw3", Some(0o600));
    // A keyboard's raw node beside it, of a device without a pad.
    trees.event("event21", 81, Some(&["ID_INPUT_KEYBOARD=1"]));
    trees.raw("event21", "hidraw0", Reports::Keyboard);
    let raw_node = InputNode {
        host: raw,
        inside: PathBuf::from("/dev/hidraw3"),
        sysfs: Some(Sysfs::Raw(RawEntry {
            id: PAD_HID_ID.to_owned(),
            name: HID_NAME.into(),
        })),
    };
    let event_node = InputNode {
        host: pad,
        inside: PathBuf::from("/dev/input/event20"),
        sysfs: None,
    };
    assert_eq!(
        sandbox::select_controllers(&trees.devices(), SteamLists::Absent, RawNodes::Passed),
        [event_node.clone(), raw_node]
    );
    assert_eq!(chosen(&trees, SteamLists::Absent), [event_node]);

    let passed: [(&str, Arrange); 3] = [
        ("a touchpad and motion sensors beside the pad", |trees| {
            trees.event("event33", 93, Some(&["ID_INPUT_TOUCHPAD=1"]));
            trees.share("event33", "event20", Kind::Touchpad);
            trees.event("event34", 94, Some(&["ID_INPUT_ACCELEROMETER=1"]));
            trees.share("event34", "event20", Kind::Motion);
        }),
        ("two pads on one adapter", |trees| {
            trees.event("event33", 93, Some(&["ID_INPUT_JOYSTICK=1"]));
            trees.share("event33", "event20", Kind::Pad);
        }),
        // The watch hears of the mark that comes later.
        ("a touchpad udev has not marked yet", |trees| {
            trees.event("event33", 93, None);
            trees.share("event33", "event20", Kind::Touchpad);
        }),
    ];
    let refused: [(&str, Arrange); 12] = [
        ("letters udev has not marked yet", |trees| {
            trees.event("event33", 93, None);
            trees.share("event33", "event20", Kind::LettersWithJoystick);
        }),
        ("a keyboard by the kernel's description", |trees| {
            trees.event("event33", 93, Some(&["ID_INPUT_KEY=1"]));
            trees.share("event33", "event20", Kind::Keyboard);
        }),
        ("a mouse by the kernel's description", |trees| {
            trees.event("event33", 93, Some(&["ID_INPUT_KEY=1"]));
            trees.share("event33", "event20", Kind::Mouse);
        }),
        ("a keyboard by udev's mark", |trees| {
            trees.event("event33", 93, Some(&["ID_INPUT_KEYBOARD=1"]));
            trees.share("event33", "event20", Kind::Pad);
        }),
        ("a mouse by udev's mark", |trees| {
            trees.event("event33", 93, Some(&["ID_INPUT_MOUSE=1"]));
            trees.share("event33", "event20", Kind::Pad);
        }),
        ("a Steam Controller", |trees| {
            trees.reports("event20", Reports::Valves);
        }),
        ("a device without a description", |trees| {
            trees.event("event33", 93, Some(&["ID_INPUT_KEY=1"]));
            trees.share("event33", "event20", Kind::Unreadable);
        }),
        ("reports of a keyboard", |trees| {
            trees.reports("event20", Reports::Keyboard);
        }),
        ("reports of a mouse", |trees| {
            trees.reports("event20", Reports::Mouse);
        }),
        ("reports that cannot be read", |trees| {
            fs::remove_file(trees.sys.join("devices/event20/report_descriptor")).unwrap();
        }),
        ("ids of another form", |trees| {
            trees.reports("event20", Reports::PadWithoutIds);
        }),
        ("a node the person may only read", |trees| {
            let node = trees.dev.join("hidraw3");
            fs::set_permissions(node, fs::Permissions::from_mode(0o400)).unwrap();
        }),
    ];
    let given = passed.map(|(case, arrange)| (case, arrange, vec!["hidraw3".to_owned()]));
    let kept_back = refused.map(|(case, arrange)| (case, arrange, Vec::new()));
    for (case, arrange, expected) in given.into_iter().chain(kept_back) {
        let trees = Trees::new();
        trees.event("event20", 80, Some(&joystick));
        trees.hidraw("event20", "hidraw3", Some(0o600));
        assert_eq!(raw_names(&trees), ["hidraw3"], "before: {case}");
        arrange(&trees);
        assert_eq!(raw_names(&trees), expected, "{case}");
        assert!(
            chosen(&trees, SteamLists::Absent).contains(&real_node(&trees, "event20")),
            "the event node: {case}"
        );
    }
}

/// In a real sandbox the pad's raw node can be read and written and has its name and ids under
/// `/sys`. The lists name everything the sandbox made there, so the pad's own address and the
/// computer's, which the host's entry of the pad holds, have no place left.
#[test]
fn a_raw_node_inside_shows_its_pads_name_and_ids_and_nothing_more() {
    let trees = Trees::new();
    let joystick = ["ID_INPUT_JOYSTICK=1"];
    trees.event("event20", 80, Some(&joystick));
    trees.hidraw("event20", "hidraw3", Some(0o600));
    // A keyboard that is a gamepad too.
    trees.event("event30", 90, Some(&joystick));
    trees.raw("event30", "hidraw7", Reports::Keyboard);
    let (watch, chosen) = trees.watched(RawNodes::Passed);
    let fixture = Fixture::new();
    fixture.open_session();
    let asked = [
        "list /dev",
        "list /dev/input",
        "read /dev/hidraw3",
        "open /dev/hidraw3",
        "open /dev/input/event20",
        "read /dev/hidraw7",
        "list /sys/class/hidraw",
        "list /sys/class/hidraw/hidraw3",
        "read /sys/class/hidraw/hidraw3/uevent",
        "list /sys/devices/virtual/hid",
        "list /sys/devices/virtual/hid/hidraw3",
        "list /sys/devices/virtual/hid/hidraw3/hidraw",
        "read /sys/devices/virtual/hid/hidraw3/uevent",
        "link /sys/devices/virtual/hid/hidraw3/subsystem",
        "link /sys/class/hidraw/hidraw3/subsystem",
        "write /sys/devices/virtual/hid/hidraw3",
        "environment",
    ]
    .map(ToOwned::to_owned);
    let sandbox = sandbox_with(&fixture, chosen.clone(), &asked);
    let answers = probe::answers(&fixture::text(fixture.run_watched(&sandbox, watch)));
    let (answers, environment) = answers.split_once("\nenvironment = ").unwrap();
    assert_eq!(
        answers,
        format!(
            "list /dev = {}\n\
             list /dev/input = event20 event30\n\
             read /dev/hidraw3 = bytes of hidraw3\n\
             open /dev/hidraw3 = ok\n\
             open /dev/input/event20 = ok\n\
             read /dev/hidraw7 = No such file or directory\n\
             list /sys/class/hidraw = hidraw3\n\
             list /sys/class/hidraw/hidraw3 = subsystem uevent\n\
             read /sys/class/hidraw/hidraw3/uevent = DEVNAME=hidraw3\n\
             list /sys/devices/virtual/hid = hidraw3\n\
             list /sys/devices/virtual/hid/hidraw3 = hidraw subsystem uevent\n\
             list /sys/devices/virtual/hid/hidraw3/hidraw = hidraw3\n\
             read /sys/devices/virtual/hid/hidraw3/uevent = HID_ID={PAD_HID_ID} | \
             HID_NAME={HID_NAME}\n\
             link /sys/devices/virtual/hid/hidraw3/subsystem = /sys/bus/hid\n\
             link /sys/class/hidraw/hidraw3/subsystem = /sys/class/hidraw\n\
             write /sys/devices/virtual/hid/hidraw3 = Read-only file system",
            expected_dev(&chosen)
        )
    );
    // Without it libudev refuses these entries, and Wine never opens the node.
    assert!(
        environment.contains("SYSTEMD_DEVICE_VERIFY_SYSFS=0"),
        "{environment}"
    );
}

#[test]
fn a_virtual_pad_carries_its_sys_entries_and_a_real_pad_does_not() {
    let trees = Trees::new();
    let joystick = ["ID_INPUT_JOYSTICK=1"];
    let virtual_pad = trees.virtual_pad("event40", "input40", 100, &joystick);
    let real_pad = trees.event("event41", 101, Some(&joystick));
    trees.virtual_pad("event42", "input42", 102, &["ID_INPUT_KEYBOARD=1"]);
    let outside_event = trees.event("event43", 103, Some(&joystick));
    let outside = trees.root.join("outside-device/virtual/input/input43");
    fs::create_dir_all(&outside).unwrap();
    describe(&outside, Kind::Pad);
    let link = trees.sys.join("class/input/event43/device");
    fs::remove_file(&link).unwrap();
    symlink("../../../../outside-device/virtual/input/input43", link).unwrap();

    assert_eq!(
        chosen(&trees, SteamLists::Absent),
        [
            InputNode {
                host: virtual_pad,
                inside: PathBuf::from("/dev/input/event40"),
                sysfs: Some(Sysfs::Virtual(VirtualPad {
                    host: trees.sys.join("devices/virtual/input/input40"),
                    inside: PathBuf::from("/sys/devices/virtual/input/input40"),
                    link: PathBuf::from("/sys/class/input/event40"),
                    target: PathBuf::from("../../devices/virtual/input/input40/event40"),
                })),
            },
            InputNode {
                host: real_pad,
                inside: PathBuf::from("/dev/input/event41"),
                sysfs: None,
            },
            InputNode {
                host: outside_event,
                inside: PathBuf::from("/dev/input/event43"),
                sysfs: None,
            },
        ]
    );
}

#[test]
fn a_virtual_pad_with_an_odd_class_link_carries_no_sys_entries() {
    let trees = Trees::new();
    let joystick = ["ID_INPUT_JOYSTICK=1"];
    // A class entry that is a real folder, not a link: nothing names its target.
    let plain = trees.dev.join("input/event44");
    fs::write(&plain, "bytes of event44").unwrap();
    let folder = trees.sys.join("devices/virtual/input/input44");
    fs::create_dir_all(folder.join("event44")).unwrap();
    describe(&folder, Kind::Pad);
    fs::write(folder.join("event44/dev"), "13:104\n").unwrap();
    symlink("../../input44", folder.join("event44/device")).unwrap();
    fs::create_dir_all(trees.sys.join("class/input/event44")).unwrap();
    fs::write(trees.sys.join("class/input/event44/dev"), "13:104\n").unwrap();
    symlink(
        "../../../devices/virtual/input/input44",
        trees.sys.join("class/input/event44/device"),
    )
    .unwrap();
    trees.marked(104, &joystick);

    // A link whose target names the event's folder by an absolute path.
    let absolute = trees.dev.join("input/event45");
    fs::write(&absolute, "bytes of event45").unwrap();
    let folder = trees.sys.join("devices/virtual/input/input45");
    fs::create_dir_all(folder.join("event45")).unwrap();
    describe(&folder, Kind::Pad);
    fs::write(folder.join("event45/dev"), "13:105\n").unwrap();
    symlink("../../input45", folder.join("event45/device")).unwrap();
    symlink(
        folder.join("event45"),
        trees.sys.join("class/input/event45"),
    )
    .unwrap();
    trees.marked(105, &joystick);

    // A link that leads to another folder, whose device link still lies under a virtual input.
    let elsewhere = trees.dev.join("input/event46");
    fs::write(&elsewhere, "bytes of event46").unwrap();
    let folder = trees.sys.join("devices/virtual/input/input46");
    fs::create_dir_all(&folder).unwrap();
    describe(&folder, Kind::Pad);
    let other = trees.sys.join("other/event46");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("dev"), "13:106\n").unwrap();
    symlink("../../devices/virtual/input/input46", other.join("device")).unwrap();
    symlink("../../other/event46", trees.sys.join("class/input/event46")).unwrap();
    trees.marked(106, &joystick);

    assert_eq!(
        chosen(&trees, SteamLists::Absent),
        [
            InputNode {
                host: plain,
                inside: PathBuf::from("/dev/input/event44"),
                sysfs: None,
            },
            InputNode {
                host: absolute,
                inside: PathBuf::from("/dev/input/event45"),
                sysfs: None,
            },
            InputNode {
                host: elsewhere,
                inside: PathBuf::from("/dev/input/event46"),
                sysfs: None,
            },
        ]
    );
}

fn sandbox_with(fixture: &Fixture, chosen: Vec<InputNode>, questions: &[String]) -> Sandbox {
    let mut sandbox = fixture.sandbox(questions);
    sandbox.controllers = chosen;
    sandbox
}

/// What `list /dev` shows inside the sandbox: its own devices, the host's graphics nodes and the
/// top-level names of the chosen gamepad nodes.
pub(crate) fn expected_dev(chosen: &[InputNode]) -> String {
    let mut expected: Vec<String> =
        "core fd full null ptmx pts random shm stderr stdin stdout tty urandom zero"
            .split(' ')
            .map(ToOwned::to_owned)
            .collect();
    expected.extend(
        fixture::names("/dev")
            .into_iter()
            .filter(|name| name == "dri" || name == "ntsync" || name.starts_with("nvidia")),
    );
    for node in chosen {
        if let Some(first) = node
            .inside
            .strip_prefix("/dev")
            .ok()
            .and_then(|relative| relative.components().next())
        {
            expected.push(first.as_os_str().to_string_lossy().into_owned());
        }
    }
    expected.sort_unstable();
    expected.dedup();
    expected.join(" ")
}

/// The host's event nodes that udev marks as a keyboard or a mouse.
pub(crate) fn host_keyboard_or_mouse() -> Vec<String> {
    let mut names = Vec::new();
    let Ok(entries) = fs::read_dir("/dev/input") else {
        return names;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(digits) = name.strip_prefix("event") else {
            continue;
        };
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        let Ok(number) = fs::read_to_string(format!("/sys/class/input/{name}/dev")) else {
            continue;
        };
        let Some((major, minor)) = number.trim().split_once(':') else {
            continue;
        };
        let Ok(entry) = fs::read_to_string(format!("/run/udev/data/c{major}:{minor}")) else {
            continue;
        };
        let marked = |property: &str| {
            entry.lines().any(|line| {
                line.strip_prefix("E:")
                    .and_then(|line| line.split_once('='))
                    .is_some_and(|(key, value)| key == property && value == "1")
            })
        };
        if marked("ID_INPUT_KEYBOARD") || marked("ID_INPUT_MOUSE") {
            names.push(name);
        }
    }
    names.sort_unstable();
    names
}

#[test]
fn a_sandbox_shows_only_the_chosen_gamepad_nodes() {
    let trees = Trees::new();
    let joystick = ["ID_INPUT_JOYSTICK=1"];
    trees.event("event20", 80, Some(&joystick));
    trees.hidraw("event20", "hidraw3", Some(0o600));
    trees.event("event21", 81, Some(&["ID_INPUT_KEYBOARD=1"]));
    trees.hidraw("event21", "hidraw0", Some(0o600));
    trees.event("event22", 82, Some(&["ID_INPUT_MOUSE=1"]));
    fs::write(trees.dev.join("input/js0"), "joystick device").unwrap();
    fs::write(trees.dev.join("input/mice"), "mice").unwrap();
    let by_id = trees.dev.join("input/by-id");
    fs::create_dir_all(&by_id).unwrap();
    fs::write(by_id.join("entry"), "link").unwrap();

    let (watch, chosen) = trees.watched(RawNodes::Withheld);
    assert_eq!(
        chosen,
        [InputNode {
            host: trees.dev.join("input/event20"),
            inside: PathBuf::from("/dev/input/event20"),
            sysfs: None,
        }]
    );

    let fixture = Fixture::new();
    fixture.open_session();
    let asked = [
        "list /dev/input".to_owned(),
        "list /dev".to_owned(),
        "read /dev/input/event20".to_owned(),
        "open /dev/input/event20".to_owned(),
        "read /dev/hidraw3".to_owned(),
        "open /dev/hidraw3".to_owned(),
        "read /dev/input/event21".to_owned(),
        "read /dev/hidraw0".to_owned(),
        "read /dev/input/event22".to_owned(),
        "list /run/udev".to_owned(),
        "list /sys/class/input".to_owned(),
    ];
    let on = sandbox_with(&fixture, chosen.clone(), &asked);
    assert_eq!(
        probe::answers(&fixture::text(fixture.run_watched(&on, watch))),
        format!(
            "list /dev/input = event20\n\
             list /dev = {}\n\
             read /dev/input/event20 = bytes of event20\n\
             open /dev/input/event20 = ok\n\
             read /dev/hidraw3 = No such file or directory\n\
             open /dev/hidraw3 = No such file or directory\n\
             read /dev/input/event21 = No such file or directory\n\
             read /dev/hidraw0 = No such file or directory\n\
             read /dev/input/event22 = No such file or directory\n\
             list /run/udev = No such file or directory\n\
             list /sys/class/input = No such file or directory",
            expected_dev(&chosen)
        )
    );

    let off = fixture.sandbox(&asked);
    assert_eq!(
        probe::answers(&fixture::text(fixture.run(&off))),
        format!(
            "list /dev/input = No such file or directory\n\
             list /dev = {}\n\
             read /dev/input/event20 = No such file or directory\n\
             open /dev/input/event20 = No such file or directory\n\
             read /dev/hidraw3 = No such file or directory\n\
             open /dev/hidraw3 = No such file or directory\n\
             read /dev/input/event21 = No such file or directory\n\
             read /dev/hidraw0 = No such file or directory\n\
             read /dev/input/event22 = No such file or directory\n\
             list /run/udev = No such file or directory\n\
             list /sys/class/input = No such file or directory",
            expected_dev(&[])
        )
    );
}

#[test]
fn a_virtual_pad_shows_its_sys_entries_read_only() {
    let trees = Trees::new();
    let joystick = ["ID_INPUT_JOYSTICK=1"];
    trees.virtual_pad("event40", "input40", 100, &joystick);
    trees.event("event41", 101, Some(&joystick));
    trees.virtual_pad("event42", "input42", 102, &["ID_INPUT_KEYBOARD=1"]);
    trees.virtual_pad("event43", "input43", 103, &joystick);
    let (watch, chosen) = trees.watched(RawNodes::Withheld);
    assert_eq!(
        chosen,
        [
            InputNode {
                host: trees.dev.join("input/event40"),
                inside: PathBuf::from("/dev/input/event40"),
                sysfs: Some(Sysfs::Virtual(VirtualPad {
                    host: trees.sys.join("devices/virtual/input/input40"),
                    inside: PathBuf::from("/sys/devices/virtual/input/input40"),
                    link: PathBuf::from("/sys/class/input/event40"),
                    target: PathBuf::from("../../devices/virtual/input/input40/event40"),
                })),
            },
            InputNode {
                host: trees.dev.join("input/event41"),
                inside: PathBuf::from("/dev/input/event41"),
                sysfs: None,
            },
            InputNode {
                host: trees.dev.join("input/event43"),
                inside: PathBuf::from("/dev/input/event43"),
                sysfs: Some(Sysfs::Virtual(VirtualPad {
                    host: trees.sys.join("devices/virtual/input/input43"),
                    inside: PathBuf::from("/sys/devices/virtual/input/input43"),
                    link: PathBuf::from("/sys/class/input/event43"),
                    target: PathBuf::from("../../devices/virtual/input/input43/event43"),
                })),
            },
        ]
    );

    let fixture = Fixture::new();
    fixture.open_session();
    let asked = [
        "list /dev/input".to_owned(),
        "list /sys/class/input".to_owned(),
        "list /sys/devices/virtual/input".to_owned(),
        "link /sys/class/input/event40".to_owned(),
        "link /sys/class/input/event43".to_owned(),
        "read /sys/class/input/event40/dev".to_owned(),
        "write /sys/class/input/event40".to_owned(),
        "write /sys/devices/virtual/input/input40".to_owned(),
        "list /sys/class/input/event42".to_owned(),
        "read /sys/class/input/event41/dev".to_owned(),
        "list /sys/devices/virtual/input/input42".to_owned(),
    ];
    let sandbox = sandbox_with(&fixture, chosen.clone(), &asked);
    assert_eq!(
        probe::answers(&fixture::text(fixture.run_watched(&sandbox, watch))),
        "list /dev/input = event40 event41 event43\n\
         list /sys/class/input = event40 event43\n\
         list /sys/devices/virtual/input = input40 input43\n\
         link /sys/class/input/event40 = ../../devices/virtual/input/input40/event40\n\
         link /sys/class/input/event43 = ../../devices/virtual/input/input43/event43\n\
         read /sys/class/input/event40/dev = 13:100\n\
         write /sys/class/input/event40 = Read-only file system\n\
         write /sys/devices/virtual/input/input40 = Read-only file system\n\
         list /sys/class/input/event42 = No such file or directory\n\
         read /sys/class/input/event41/dev = No such file or directory\n\
         list /sys/devices/virtual/input/input42 = No such file or directory"
    );

    let only_real: Vec<InputNode> = chosen
        .into_iter()
        .filter(|node| node.sysfs.is_none())
        .collect();
    assert_eq!(
        only_real,
        [InputNode {
            host: trees.dev.join("input/event41"),
            inside: PathBuf::from("/dev/input/event41"),
            sysfs: None,
        }]
    );
    let asked = [
        "list /sys/class/input".to_owned(),
        "list /sys/devices/virtual".to_owned(),
    ];
    let sandbox = sandbox_with(&fixture, only_real, &asked);
    let (watch, _) = trees.watched(RawNodes::Withheld);
    assert_eq!(
        probe::answers(&fixture::text(fixture.run_watched(&sandbox, watch))),
        "list /sys/class/input = No such file or directory\n\
         list /sys/devices/virtual = No such file or directory"
    );
}

#[test]
fn a_virtual_pad_gone_before_the_sandbox_starts_is_skipped() {
    let trees = Trees::new();
    let joystick = ["ID_INPUT_JOYSTICK=1"];
    let pad = trees.virtual_pad("event40", "input40", 100, &joystick);
    trees.event("event41", 101, Some(&joystick));
    let (watch, chosen) = trees.watched(RawNodes::Withheld);
    assert_eq!(
        chosen,
        [
            InputNode {
                host: pad.clone(),
                inside: PathBuf::from("/dev/input/event40"),
                sysfs: Some(Sysfs::Virtual(VirtualPad {
                    host: trees.sys.join("devices/virtual/input/input40"),
                    inside: PathBuf::from("/sys/devices/virtual/input/input40"),
                    link: PathBuf::from("/sys/class/input/event40"),
                    target: PathBuf::from("../../devices/virtual/input/input40/event40"),
                })),
            },
            InputNode {
                host: trees.dev.join("input/event41"),
                inside: PathBuf::from("/dev/input/event41"),
                sysfs: None,
            },
        ]
    );

    fs::remove_file(&pad).unwrap();
    fs::remove_dir_all(trees.sys.join("devices/virtual/input/input40")).unwrap();
    fs::remove_file(trees.sys.join("class/input/event40")).unwrap();

    let fixture = Fixture::new();
    fixture.open_session();
    let asked = [
        "list /dev/input".to_owned(),
        "list /sys/class/input".to_owned(),
        "list /sys/devices/virtual".to_owned(),
    ];
    let sandbox = sandbox_with(&fixture, chosen, &asked);
    assert_eq!(
        probe::answers(&fixture::text(fixture.run_watched(&sandbox, watch))),
        "list /dev/input = event41\n\
         list /sys/class/input = No such file or directory\n\
         list /sys/devices/virtual = No such file or directory"
    );
}

#[test]
fn a_node_gone_before_the_sandbox_starts_is_skipped() {
    let trees = Trees::new();
    let joystick = ["ID_INPUT_JOYSTICK=1"];
    trees.event("event20", 80, Some(&joystick));
    trees.event("event21", 81, Some(&joystick));
    let (watch, chosen) = trees.watched(RawNodes::Withheld);
    assert_eq!(
        chosen,
        [
            InputNode {
                host: trees.dev.join("input/event20"),
                inside: PathBuf::from("/dev/input/event20"),
                sysfs: None,
            },
            InputNode {
                host: trees.dev.join("input/event21"),
                inside: PathBuf::from("/dev/input/event21"),
                sysfs: None,
            },
        ]
    );

    fs::remove_file(trees.dev.join("input/event21")).unwrap();

    let fixture = Fixture::new();
    fixture.open_session();
    let asked = [
        "list /dev/input".to_owned(),
        "read /dev/input/event21".to_owned(),
        "open /dev/input/event21".to_owned(),
        "read /dev/input/event20".to_owned(),
        "open /dev/input/event20".to_owned(),
    ];
    let sandbox = sandbox_with(&fixture, chosen, &asked);
    assert_eq!(
        probe::answers(&fixture::text(fixture.run_watched(&sandbox, watch))),
        "list /dev/input = event20\n\
         read /dev/input/event21 = No such file or directory\n\
         open /dev/input/event21 = No such file or directory\n\
         read /dev/input/event20 = bytes of event20\n\
         open /dev/input/event20 = ok"
    );
}

#[test]
fn a_pad_added_after_the_start_is_not_seen_inside() {
    let trees = Trees::new();
    let joystick = ["ID_INPUT_JOYSTICK=1"];
    trees.event("event20", 80, Some(&joystick));
    let (watch, chosen) = trees.watched(RawNodes::Withheld);
    assert_eq!(
        chosen,
        [InputNode {
            host: trees.dev.join("input/event20"),
            inside: PathBuf::from("/dev/input/event20"),
            sysfs: None,
        }]
    );

    let fixture = Fixture::new();
    fixture.open_session();
    let go = fixture.game().join("go");
    let asked = [
        format!("await {}", go.display()),
        "list /dev/input".to_owned(),
        "list /sys/class/input".to_owned(),
    ];
    let sandbox = sandbox_with(&fixture, chosen, &asked);
    let running = fixture.start_watched(&sandbox, watch).unwrap();

    trees.virtual_pad("event21", "input21", 81, &joystick);
    assert_eq!(
        sandbox::select_controllers(&trees.devices(), SteamLists::Absent, RawNodes::Withheld),
        [
            InputNode {
                host: trees.dev.join("input/event20"),
                inside: PathBuf::from("/dev/input/event20"),
                sysfs: None,
            },
            InputNode {
                host: trees.dev.join("input/event21"),
                inside: PathBuf::from("/dev/input/event21"),
                sysfs: Some(Sysfs::Virtual(VirtualPad {
                    host: trees.sys.join("devices/virtual/input/input21"),
                    inside: PathBuf::from("/sys/devices/virtual/input/input21"),
                    link: PathBuf::from("/sys/class/input/event21"),
                    target: PathBuf::from("../../devices/virtual/input/input21/event21"),
                })),
            },
        ]
    );
    fs::write(&go, "").unwrap();
    wait_until("the program ends", || running.try_wait().is_some());
    assert_eq!(
        fixture.answers(),
        format!(
            "await {} = ok\nlist /dev/input = event20\nlist /sys/class/input = No such file or directory",
            go.display()
        )
    );
}

/// Steam's virtual pad and the pads it stands beside, as the kernel names their vendor and
/// product.
const STEAM: (&str, &str) = ("28de", "11ff");
const XBOX: (&str, &str) = ("045e", "02ea");
const OTHER_VIRTUAL: (&str, &str) = ("1234", "5678");

/// The node of a virtual pad made by [`Trees::virtual_pad`] as `event` under `input`.
fn virtual_node(trees: &Trees, event: &str, input: &str) -> InputNode {
    InputNode {
        host: trees.dev.join("input").join(event),
        inside: PathBuf::from("/dev/input").join(event),
        sysfs: Some(Sysfs::Virtual(VirtualPad {
            host: trees.sys.join("devices/virtual/input").join(input),
            inside: PathBuf::from("/sys/devices/virtual/input").join(input),
            link: PathBuf::from("/sys/class/input").join(event),
            target: PathBuf::from(format!("../../devices/virtual/input/{input}/{event}")),
        })),
    }
}

/// The node of a real pad made by [`Trees::event`] as `event`.
fn real_node(trees: &Trees, event: &str) -> InputNode {
    InputNode {
        host: trees.dev.join("input").join(event),
        inside: PathBuf::from("/dev/input").join(event),
        sysfs: None,
    }
}

/// A real pad as `event` with its device and ids.
fn real_pad(trees: &Trees, event: &str, minor: u32) {
    trees.event(event, minor, Some(&["ID_INPUT_JOYSTICK=1"]));
    trees.ids(event, XBOX);
}

/// A virtual pad as `event` under `input` with `ids`.
fn virtual_pad(trees: &Trees, (event, input): (&str, &str), minor: u32, ids: (&str, &str)) {
    trees.virtual_pad(event, input, minor, &["ID_INPUT_JOYSTICK=1"]);
    trees.ids(event, ids);
}

fn chosen(trees: &Trees, steam: SteamLists) -> Vec<InputNode> {
    sandbox::select_controllers(&trees.devices(), steam, RawNodes::Withheld)
}

/// Without a Steam list, Steam's virtual pad goes beside another pad, one per pad Steam
/// translates; with one crossing it stays as before. Its node is never opened to tell it.
#[test]
fn steams_virtual_pad_is_left_out_beside_another_pad_unless_a_steam_list_crosses() {
    let trees = Trees::new();
    virtual_pad(&trees, ("event40", "input40"), 100, STEAM);
    real_pad(&trees, "event41", 101);
    let steam_pad = virtual_node(&trees, "event40", "input40");
    let real = real_node(&trees, "event41");
    fs::set_permissions(&steam_pad.host, fs::Permissions::from_mode(0o000)).unwrap();
    assert_eq!(
        chosen(&trees, SteamLists::Absent),
        std::slice::from_ref(&real)
    );
    assert_eq!(
        chosen(&trees, SteamLists::Crossing),
        [steam_pad.clone(), real.clone()]
    );

    virtual_pad(&trees, ("event42", "input42"), 102, STEAM);
    real_pad(&trees, "event43", 103);
    let second_steam_pad = virtual_node(&trees, "event42", "input42");
    let second_real = real_node(&trees, "event43");
    assert_eq!(
        chosen(&trees, SteamLists::Absent),
        [real.clone(), second_real.clone()]
    );
    assert_eq!(
        chosen(&trees, SteamLists::Crossing),
        [steam_pad, real, second_steam_pad, second_real]
    );
}

/// Steam's virtual pads alone stay, as do other virtual devices; one whose ids cannot be read as
/// the kernel writes them, or whose class link names no virtual input's folder, is no Steam pad.
#[test]
fn steams_virtual_pad_alone_and_every_other_pad_stay() {
    // Alone, one or two.
    let trees = Trees::new();
    virtual_pad(&trees, ("event40", "input40"), 100, STEAM);
    let alone = virtual_node(&trees, "event40", "input40");
    assert_eq!(
        chosen(&trees, SteamLists::Absent),
        std::slice::from_ref(&alone)
    );
    virtual_pad(&trees, ("event42", "input42"), 102, STEAM);
    assert_eq!(
        chosen(&trees, SteamLists::Absent),
        [alone, virtual_node(&trees, "event42", "input42")]
    );

    // A real pad beside another program's virtual pad.
    let trees = Trees::new();
    real_pad(&trees, "event41", 101);
    virtual_pad(&trees, ("event44", "input44"), 104, OTHER_VIRTUAL);
    assert_eq!(
        chosen(&trees, SteamLists::Absent),
        [
            real_node(&trees, "event41"),
            virtual_node(&trees, "event44", "input44")
        ]
    );

    // Steam's beside another program's virtual pad, with no real pad.
    let trees = Trees::new();
    virtual_pad(&trees, ("event40", "input40"), 100, STEAM);
    virtual_pad(&trees, ("event44", "input44"), 104, OTHER_VIRTUAL);
    assert_eq!(
        chosen(&trees, SteamLists::Absent),
        [virtual_node(&trees, "event44", "input44")]
    );

    // Ids missing, half there, unreadable or in another form than the kernel's, beside a real pad.
    let trees = Trees::new();
    real_pad(&trees, "event41", 101);
    trees.virtual_pad("event45", "input45", 105, &["ID_INPUT_JOYSTICK=1"]);
    virtual_pad(&trees, ("event46", "input46"), 106, STEAM);
    fs::remove_file(trees.sys.join("devices/virtual/input/input46/id/product")).unwrap();
    virtual_pad(&trees, ("event47", "input47"), 107, STEAM);
    let locked = trees.sys.join("devices/virtual/input/input47/id");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    virtual_pad(&trees, ("event48", "input48"), 108, ("28DE", "11FF"));
    virtual_pad(&trees, ("event49", "input49"), 109, ("0x28de", "0x11ff"));
    let selected = chosen(&trees, SteamLists::Absent);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        selected,
        [
            real_node(&trees, "event41"),
            virtual_node(&trees, "event45", "input45"),
            virtual_node(&trees, "event46", "input46"),
            virtual_node(&trees, "event47", "input47"),
            virtual_node(&trees, "event48", "input48"),
            virtual_node(&trees, "event49", "input49"),
        ]
    );

    // Steam's ids on a node whose class entry is a folder, not a link into a virtual input.
    let trees = Trees::new();
    real_pad(&trees, "event41", 101);
    let plain = trees.dev.join("input/event50");
    fs::write(&plain, "bytes of event50").unwrap();
    let folder = trees.sys.join("devices/virtual/input/input50");
    fs::create_dir_all(folder.join("event50")).unwrap();
    describe(&folder, Kind::Pad);
    fs::create_dir_all(trees.sys.join("class/input/event50")).unwrap();
    fs::write(trees.sys.join("class/input/event50/dev"), "13:110\n").unwrap();
    symlink(
        "../../../devices/virtual/input/input50",
        trees.sys.join("class/input/event50/device"),
    )
    .unwrap();
    trees.ids("event50", STEAM);
    trees.marked(110, &["ID_INPUT_JOYSTICK=1"]);
    assert_eq!(
        chosen(&trees, SteamLists::Absent),
        [
            real_node(&trees, "event41"),
            InputNode {
                host: plain,
                inside: PathBuf::from("/dev/input/event50"),
                sysfs: None,
            },
        ]
    );
}

/// In a real sandbox, the virtual pad left out has neither its node nor its `/sys` entries there,
/// and the real pad is the one node of `/dev/input`; kept beside a Steam list, both are there and
/// its entries read-only.
#[test]
fn steams_virtual_pad_left_out_is_not_seen_inside_and_kept_is() {
    let trees = Trees::new();
    virtual_pad(&trees, ("event40", "input40"), 100, STEAM);
    real_pad(&trees, "event41", 101);
    let fixture = Fixture::new();
    fixture.open_session();
    let asked = [
        "list /dev/input".to_owned(),
        "list /sys/class/input".to_owned(),
        "list /sys/devices/virtual/input".to_owned(),
        "open /dev/input/event41".to_owned(),
        "read /dev/input/event40".to_owned(),
        "open /dev/input/event40".to_owned(),
        "write /sys/class/input/event40".to_owned(),
        "write /sys/devices/virtual/input/input40".to_owned(),
    ];

    let mut watch = PadWatch::begin(&trees.devices()).unwrap();
    let left_out = watch.select(SteamLists::Absent, RawNodes::Withheld);
    assert_eq!(left_out, [real_node(&trees, "event41")]);
    let sandbox = sandbox_with(&fixture, left_out, &asked);
    assert_eq!(
        probe::answers(&fixture::text(fixture.run_watched(&sandbox, watch))),
        "list /dev/input = event41\n\
         list /sys/class/input = No such file or directory\n\
         list /sys/devices/virtual/input = No such file or directory\n\
         open /dev/input/event41 = ok\n\
         read /dev/input/event40 = No such file or directory\n\
         open /dev/input/event40 = No such file or directory\n\
         write /sys/class/input/event40 = No such file or directory\n\
         write /sys/devices/virtual/input/input40 = No such file or directory"
    );

    let mut watch = PadWatch::begin(&trees.devices()).unwrap();
    let kept = watch.select(SteamLists::Crossing, RawNodes::Withheld);
    assert_eq!(
        kept,
        [
            virtual_node(&trees, "event40", "input40"),
            real_node(&trees, "event41")
        ]
    );
    let sandbox = sandbox_with(&fixture, kept, &asked);
    assert_eq!(
        probe::answers(&fixture::text(fixture.run_watched(&sandbox, watch))),
        "list /dev/input = event40 event41\n\
         list /sys/class/input = event40\n\
         list /sys/devices/virtual/input = input40\n\
         open /dev/input/event41 = ok\n\
         read /dev/input/event40 = bytes of event40\n\
         open /dev/input/event40 = ok\n\
         write /sys/class/input/event40 = Read-only file system\n\
         write /sys/devices/virtual/input/input40 = Read-only file system"
    );
}
