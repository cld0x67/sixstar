//! Sorts an input device by its kernel description as systemd's udev `input_id` builtin does
//! (`src/udev/udev-builtin-input_id.c`, v262).

use std::fs;
use std::io;
use std::path::Path;

const WORD_BITS: usize = usize::BITS as usize;

const EV_KEY: usize = 0x01;
const EV_REL: usize = 0x02;
const EV_SW: usize = 0x05;

const REL_X: usize = 0x00;
const REL_Y: usize = 0x01;
const REL_HWHEEL: usize = 0x06;
const REL_WHEEL: usize = 0x08;

const ABS_X: usize = 0x00;
const ABS_Y: usize = 0x01;
const ABS_Z: usize = 0x02;
const ABS_RX: usize = 0x03;
const ABS_PRESSURE: usize = 0x18;
const ABS_MT_SLOT: usize = 0x2f;
const ABS_MT_POSITION_X: usize = 0x35;
const ABS_MT_POSITION_Y: usize = 0x36;

const INPUT_PROP_DIRECT: usize = 0x01;
const INPUT_PROP_POINTING_STICK: usize = 0x05;
const INPUT_PROP_ACCELEROMETER: usize = 0x06;

const BTN_MISC: usize = 0x100;
const BTN_0: usize = 0x100;
const BTN_1: usize = 0x101;
const BTN_MOUSE: usize = 0x110;
const BTN_JOYSTICK: usize = 0x120;
const BTN_DIGI: usize = 0x140;
const BTN_TOOL_PEN: usize = 0x140;
const BTN_TOOL_FINGER: usize = 0x145;
const BTN_TOUCH: usize = 0x14a;
const BTN_STYLUS: usize = 0x14b;
const KEY_OK: usize = 0x160;
const BTN_DPAD_UP: usize = 0x220;
const BTN_DPAD_RIGHT: usize = 0x223;
const KEY_ALS_TOGGLE: usize = 0x230;
const BTN_TRIGGER_HAPPY: usize = 0x2c0;
const BTN_TRIGGER_HAPPY1: usize = 0x2c0;
const BTN_TRIGGER_HAPPY40: usize = 0x2e7;

const WELL_KNOWN_KEYBOARD_KEYS: [usize; 10] = [29, 58, 69, 110, 113, 140, 144, 155, 164, 224];
const KEYBOARD_MASK: usize = 0xffff_fffe;
const BUS_I2C: u16 = 0x18;

/// The keys that write something, as rows of a first key and the one after the last (linux 7.3
/// `include/uapi/linux/input-event-codes.h`): a keyboard's main block and number pad, further keys
/// of the number pad, the keys of Korean and Japanese keyboards, currency signs, braille dots and
/// a phone's digits. The arrow and media keys, which some pads have, are none.
const WRITING_KEYS: [(usize, usize); 7] = [
    (1, 99),
    (117, 119),
    (121, 125),
    (179, 181),
    (0x1b2, 0x1b4),
    (0x1f1, 0x1fb),
    (0x200, 0x210),
];

/// The marks udev's `input_id` builtin sets for a device from the kernel's description.
#[expect(
    clippy::struct_excessive_bools,
    reason = "one field per independent mark udev's input_id sets"
)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Marks {
    input: bool,
    key: bool,
    keyboard: bool,
    mouse: bool,
    joystick: bool,
    touchpad: bool,
    touchscreen: bool,
    tablet: bool,
    tablet_pad: bool,
    accelerometer: bool,
    pointing_stick: bool,
    switch: bool,
}

impl Marks {
    /// Whether the Controllers switch gives the game a device sorted so.
    pub(super) fn gamepad_alone(self) -> bool {
        self.joystick && !self.keyboard && !self.mouse
    }

    /// Whether the device types or points.
    pub(super) fn keyboard_or_mouse(self) -> bool {
        self.keyboard || self.mouse
    }
}

/// The kernel's description of an input device: its capability bitmasks, properties and bus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Description {
    ev: Bits,
    key: Bits,
    rel: Bits,
    abs: Bits,
    props: Bits,
    bustype: u16,
}

/// Reads the kernel's description of the input device at `device`.
///
/// # Errors
///
/// When any capability, property or bus type file cannot be read or parsed.
pub(super) fn describe(device: &Path) -> io::Result<Description> {
    let ev = read_text(&device.join("capabilities/ev"))?;
    let key = read_text(&device.join("capabilities/key"))?;
    let rel = read_text(&device.join("capabilities/rel"))?;
    let abs = read_text(&device.join("capabilities/abs"))?;
    let props = read_text(&device.join("properties"))?;
    let bustype = read_text(&device.join("id/bustype"))?;
    Description::parse(&ev, &key, &rel, &abs, &props, &bustype)
}

fn read_text(path: &Path) -> io::Result<String> {
    fs::read_to_string(path)
}

impl Description {
    /// Parses the text of the kernel's description files, as `udev`'s `input_id` reads them.
    fn parse(
        ev: &str,
        key: &str,
        rel: &str,
        abs: &str,
        props: &str,
        bustype: &str,
    ) -> io::Result<Self> {
        let bustype = u16::from_str_radix(bustype.trim(), 16)
            .map_err(|_| invalid("the bus type is not a hexadecimal number"))?;
        Ok(Self {
            ev: Bits::parse(ev)?,
            key: Bits::parse(key)?,
            rel: Bits::parse(rel)?,
            abs: Bits::parse(abs)?,
            props: Bits::parse(props)?,
            bustype,
        })
    }

    /// Whether this description shows a gamepad without a word from udev: it is sorted so, and the
    /// device can neither type nor point. The sort alone does not say that: it takes a device for a
    /// keyboard only when that has each of the keys 1 to 31, and none with a joystick's button or
    /// axis for a mouse that moves by steps.
    pub(super) fn vouches_for_a_gamepad(&self) -> bool {
        let marks = self.sort();
        let touches = marks.touchpad || marks.touchscreen || marks.tablet || marks.pointing_stick;
        let clicks = self.key.any_bit_in(BTN_MOUSE, BTN_JOYSTICK);
        marks.gamepad_alone() && !touches && !clicks && !self.writes_or_moves_a_pointer()
    }

    /// Whether the device has a key that writes something, or moves a pointer as a mouse does. A
    /// pad's own touchpad does neither.
    pub(super) fn writes_or_moves_a_pointer(&self) -> bool {
        WRITING_KEYS
            .iter()
            .any(|&(first, end)| self.key.any_bit_in(first, end))
            || self.rel.bit(REL_X)
            || self.rel.bit(REL_Y)
    }

    /// Sorts the device as udev's `input_id` builtin does.
    pub(super) fn sort(&self) -> Marks {
        let mut marks = Marks {
            input: true,
            ..Marks::default()
        };
        let ev_rel = self.ev.bit(EV_REL);
        let pointer = self.test_pointers(&mut marks);
        let key = self.test_key(&mut marks);
        if !pointer && !key && ev_rel && (self.rel.bit(REL_WHEEL) || self.rel.bit(REL_HWHEEL)) {
            marks.key = true;
        }
        if self.ev.bit(EV_SW) {
            marks.switch = true;
        }
        marks
    }

    /// Mirrors `test_pointers` in `udev-builtin-input_id.c`.
    fn test_pointers(&self, marks: &mut Marks) -> bool {
        let has_keys = self.ev.bit(EV_KEY);
        let has_abs_coordinates = self.abs.bit(ABS_X) && self.abs.bit(ABS_Y);
        let has_3d_coordinates = has_abs_coordinates && self.abs.bit(ABS_Z);
        let is_accelerometer =
            self.props.bit(INPUT_PROP_ACCELEROMETER) || (!has_keys && has_3d_coordinates);
        if is_accelerometer {
            marks.accelerometer = true;
            return true;
        }

        let has_stylus = self.key.bit(BTN_STYLUS);
        let has_pen = self.key.bit(BTN_TOOL_PEN);
        let finger_but_no_pen = self.key.bit(BTN_TOOL_FINGER) && !has_pen;
        let has_mouse_button = (BTN_MOUSE..BTN_JOYSTICK).any(|button| self.key.bit(button));
        let has_rel_coordinates = self.ev.bit(EV_REL) && self.rel.bit(REL_X) && self.rel.bit(REL_Y);
        let mut has_mt_coordinates =
            self.abs.bit(ABS_MT_POSITION_X) && self.abs.bit(ABS_MT_POSITION_Y);
        if has_mt_coordinates && self.abs.bit(ABS_MT_SLOT) && self.abs.bit(ABS_MT_SLOT - 1) {
            has_mt_coordinates = false;
        }
        let is_direct = self.props.bit(INPUT_PROP_DIRECT);
        let has_touch = self.key.bit(BTN_TOUCH);
        let has_pad_buttons = self.key.bit(BTN_0) && self.key.bit(BTN_1) && !has_pen;
        let has_wheel =
            self.ev.bit(EV_REL) && (self.rel.bit(REL_WHEEL) || self.rel.bit(REL_HWHEEL));

        let mut num_joystick_buttons = 0;
        if !self.key.bit(BTN_JOYSTICK - 1) {
            num_joystick_buttons += (BTN_JOYSTICK..BTN_DIGI)
                .filter(|button| self.key.bit(*button))
                .count();
            num_joystick_buttons += (BTN_TRIGGER_HAPPY1..=BTN_TRIGGER_HAPPY40)
                .filter(|button| self.key.bit(*button))
                .count();
            num_joystick_buttons += (BTN_DPAD_UP..=BTN_DPAD_RIGHT)
                .filter(|button| self.key.bit(*button))
                .count();
        }
        let num_joystick_axes = (ABS_RX..ABS_PRESSURE)
            .filter(|axis| self.abs.bit(*axis))
            .count();

        let mut is_tablet = false;
        let mut is_touchpad = false;
        let mut is_abs_mouse = false;
        let mut is_touchscreen = false;
        let mut is_joystick = false;
        if has_abs_coordinates {
            if has_stylus || has_pen {
                is_tablet = true;
            } else if finger_but_no_pen && !is_direct {
                is_touchpad = true;
            } else if has_mouse_button {
                is_abs_mouse = true;
            } else if has_touch || is_direct {
                is_touchscreen = true;
            } else if num_joystick_buttons > 0 || num_joystick_axes > 0 {
                is_joystick = true;
            }
        } else if num_joystick_buttons > 0 || num_joystick_axes > 0 {
            is_joystick = true;
        }

        if has_mt_coordinates {
            if has_stylus || has_pen {
                is_tablet = true;
            } else if finger_but_no_pen && !is_direct {
                is_touchpad = true;
            } else if has_touch || is_direct {
                is_touchscreen = true;
            }
        }

        let tablet_pad_device = has_pad_buttons && has_wheel && !has_rel_coordinates;
        let is_tablet_pad = (is_tablet && has_pad_buttons) || tablet_pad_device;
        let is_tablet = is_tablet || tablet_pad_device;

        let is_mouse = !is_tablet
            && !is_touchpad
            && !is_joystick
            && has_mouse_button
            && (has_rel_coordinates || !has_abs_coordinates);
        let is_pointing_stick =
            self.props.bit(INPUT_PROP_POINTING_STICK) || (is_mouse && self.bustype == BUS_I2C);

        if is_joystick {
            let num_well_known_keys = if has_keys {
                WELL_KNOWN_KEYBOARD_KEYS
                    .iter()
                    .filter(|key| self.key.bit(**key))
                    .count()
            } else {
                0
            };
            if num_well_known_keys >= 4 || num_joystick_buttons + num_joystick_axes < 2 {
                is_joystick = false;
            }
            if has_wheel && has_pad_buttons {
                is_joystick = false;
            }
        }

        marks.pointing_stick = is_pointing_stick;
        marks.mouse = is_mouse || is_abs_mouse;
        marks.touchpad = is_touchpad;
        marks.touchscreen = is_touchscreen;
        marks.joystick = is_joystick;
        marks.tablet = is_tablet;
        marks.tablet_pad = is_tablet_pad;
        is_tablet
            || is_mouse
            || is_abs_mouse
            || is_touchpad
            || is_touchscreen
            || is_joystick
            || is_pointing_stick
    }

    /// Mirrors `test_key` in `udev-builtin-input_id.c`.
    fn test_key(&self, marks: &mut Marks) -> bool {
        if !self.ev.bit(EV_KEY) {
            return false;
        }
        let mut found = self.key.any_word_below(BTN_MISC);
        if !found {
            for (start, end) in [(KEY_OK, BTN_DPAD_UP), (KEY_ALS_TOGGLE, BTN_TRIGGER_HAPPY)] {
                if self.key.any_bit_in(start, end) {
                    found = true;
                    break;
                }
            }
        }
        if found {
            marks.key = true;
        }
        if (self.key.first_word() & KEYBOARD_MASK) == KEYBOARD_MASK {
            marks.keyboard = true;
            return true;
        }
        found
    }
}

/// A capability bitmask as the kernel prints it under `/sys`: words separated by spaces, the
/// lowest bits in the last word; each word is one `unsigned long`, as udev reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Bits(Vec<usize>);

impl Bits {
    fn parse(text: &str) -> io::Result<Self> {
        let tokens: Vec<&str> = text.split_whitespace().collect();
        if tokens.is_empty() {
            return Err(invalid("a capability bitmask is empty"));
        }
        let mut words = vec![0; tokens.len()];
        for (index, token) in tokens.iter().rev().enumerate() {
            words[index] = usize::from_str_radix(token, 16)
                .map_err(|_| invalid("a capability bitmask is not hexadecimal"))?;
        }
        Ok(Self(words))
    }

    fn bit(&self, bit: usize) -> bool {
        self.0
            .get(bit / WORD_BITS)
            .is_some_and(|word| word & (1usize << (bit % WORD_BITS)) != 0)
    }

    fn any_bit_in(&self, start: usize, end: usize) -> bool {
        (start..end).any(|bit| self.bit(bit))
    }

    /// Whether any of the words covering the lowest `bits` bits is not zero.
    fn any_word_below(&self, bits: usize) -> bool {
        self.0.iter().take(bits / WORD_BITS).any(|word| *word != 0)
    }

    fn first_word(&self) -> usize {
        self.0.first().copied().unwrap_or(0)
    }
}

pub(super) fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::{Description, Marks};

    type Capture = (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        &'static str,
    );

    fn marks(names: &[&str]) -> Marks {
        let mut marks = Marks::default();
        for name in names {
            match *name {
                "input" => marks.input = true,
                "key" => marks.key = true,
                "keyboard" => marks.keyboard = true,
                "mouse" => marks.mouse = true,
                "joystick" => marks.joystick = true,
                "touchpad" => marks.touchpad = true,
                "touchscreen" => marks.touchscreen = true,
                "tablet" => marks.tablet = true,
                "tablet_pad" => marks.tablet_pad = true,
                "accelerometer" => marks.accelerometer = true,
                "pointing_stick" => marks.pointing_stick = true,
                "switch" => marks.switch = true,
                other => panic!("unknown mark {other}"),
            }
        }
        marks
    }

    fn sorted(ev: &str, key: &str, rel: &str, abs: &str, props: &str, bustype: &str) -> Marks {
        Description::parse(ev, key, rel, abs, props, bustype)
            .unwrap()
            .sort()
    }

    fn sorted_capture(capture: Capture) -> Marks {
        sorted(
            capture.0, capture.1, capture.2, capture.3, capture.4, capture.5,
        )
    }

    const DUALSENSE_PAD: Capture = (
        "20000b",
        "7fdb000000000000 0 0 0 0",
        "0",
        "3003f",
        "0",
        "0005",
    );
    const DUALSENSE_TOUCHPAD: Capture = (
        "b",
        "2420 10000 0 0 0 0",
        "0",
        "260800000000003",
        "5",
        "0005",
    );
    const DUALSENSE_MOTION: Capture = ("19", "0", "0", "3f", "40", "0005");
    const XBOX_PAD: Capture = ("b", "3ff000000000000 0 800 0 0", "0", "3003f", "0", "0005");
    const KEYBOARD: Capture = (
        "120013",
        "1000000000007 ff9f207ac14057ff febeffdfffefffff fffffffffffffffe",
        "0",
        "0",
        "0",
        "0003",
    );
    const MOUSE: Capture = ("17", "1f0000 0 0 0 0", "1943", "0", "0", "0003");
    const NUMBER_PAD: Capture = (
        "3",
        "70000 0 1000 200005000fffa0 2814403e0444000",
        "0",
        "0",
        "0",
        "0000",
    );
    const TOUCHPAD: Capture = (
        "1b",
        "e520 10000 0 0 0 0",
        "0",
        "2e0800000000003",
        "5",
        "0018",
    );
    const POINTING_STICK: Capture = ("17", "30000 0 0 0 0", "1943", "0", "0", "0018");
    const POWER_BUTTON: Capture = ("3", "8000 10000000000000 0", "0", "0", "0", "0019");
    const SWITCH: Capture = ("21", "0", "0", "0", "0", "0000");

    /// Real devices' kernel descriptions and the marks udev's `input_id` builtin gives them.
    #[test]
    fn real_devices_sort_as_udevs_input_id_marks_them() {
        let cases: &[(&str, &str, Capture, &[&str])] = &[
            (
                "DualSense pad over Bluetooth",
                "https://discuss.kde.org/t/looking-for-testers-game-controller-plugin-for-kwin/42845/7 (evtest and udevadm info, 054c:0ce6)",
                DUALSENSE_PAD,
                &["input", "joystick"],
            ),
            (
                "DualSense touchpad",
                "SDL test/testevdev.c DualShock 4 touchpad capture (DualSense 054c:0ce6 noted functionally equivalent) with Ask Ubuntu 1468481 udevadm monitor marks",
                DUALSENSE_TOUCHPAD,
                &["input", "touchpad"],
            ),
            (
                "DualSense motion sensors",
                "SDL test/testevdev.c DualShock 4 accelerometer capture (DualSense 054c:0ce6 noted functionally equivalent) with Ask Ubuntu 1468481 udevadm monitor marks",
                DUALSENSE_MOTION,
                &["input", "accelerometer"],
            ),
            (
                "Xbox Wireless Controller over Bluetooth",
                "https://gist.github.com/cf6f2cff4535d607d4e3f8a3e6a390c4 (evemu-describe and udevadm info, 045e:02e0)",
                XBOX_PAD,
                &["input", "key", "joystick"],
            ),
            (
                "keyboard",
                "this machine /dev/input/event4, 2026-12-17: udevadm info and the sysfs capability, property and bus files of its device",
                KEYBOARD,
                &["input", "key", "keyboard"],
            ),
            (
                "mouse",
                "this machine /dev/input/event6, 2026-12-17: udevadm info and the sysfs capability, property and bus files of its device",
                MOUSE,
                &["input", "mouse"],
            ),
            (
                "number pad",
                "https://github.com/asus-linux-drivers/asus-numberpad-driver README evtest output for ASUE140D:00 04F3:31B9 NumberPad; udev marks from input_id's rules on that capture",
                NUMBER_PAD,
                &["input", "key", "mouse"],
            ),
            (
                "laptop touchpad",
                "https://launchpadlibrarian.net/529332890/UdevDb.txt (bug 1810183) ASUE140A:00 04F3:3134 Touchpad",
                TOUCHPAD,
                &["input", "touchpad"],
            ),
            (
                "i2c touchpad mouse node",
                "https://launchpadlibrarian.net/529332890/UdevDb.txt (bug 1810183) ASUE140A:00 04F3:3134 Mouse",
                POINTING_STICK,
                &["input", "mouse", "pointing_stick"],
            ),
            (
                "power button",
                "this machine /dev/input/event0, 2026-12-17: udevadm info and the sysfs capability, property and bus files of its device",
                POWER_BUTTON,
                &["input", "key"],
            ),
            (
                "headphone jack switch",
                "this machine /dev/input/event14, 2026-12-17: udevadm info and the sysfs capability, property and bus files of its device",
                SWITCH,
                &["input", "switch"],
            ),
        ];
        for (name, source, capture, expected) in cases {
            assert_eq!(
                sorted_capture(*capture),
                marks(expected),
                "{name}: {source}"
            );
        }
    }

    /// The sorts that have no real-device capture here.
    #[test]
    fn the_remaining_sorts_follow_udevs_input_id() {
        assert_eq!(
            sorted("b", "400 0 0 0 0 0", "0", "3", "0", "0003"),
            marks(&["input", "touchscreen"])
        );
        assert_eq!(
            sorted("b", "800 0 0 0 0 0", "0", "3", "0", "0003"),
            marks(&["input", "tablet"])
        );
        assert_eq!(
            sorted("b", "800 3 0 0 0 0", "0", "3", "0", "0003"),
            marks(&["input", "tablet", "tablet_pad"])
        );
        assert_eq!(
            sorted("5", "0", "100", "0", "0", "0003"),
            marks(&["input", "key"])
        );
        assert_eq!(
            sorted("3", "100000000 0 0 0 0", "0", "0", "0", "0003"),
            marks(&["input"])
        );
        assert_eq!(
            sorted(
                "3",
                "300000000 0 0 400000000020 4000000fffffffe",
                "0",
                "0",
                "0",
                "0003"
            ),
            marks(&["input", "key", "keyboard"])
        );
        assert_eq!(
            sorted("3", "300000000 0 0 0 fffffffe", "0", "0", "0", "0003"),
            marks(&["input", "key", "keyboard", "joystick"])
        );
        // Two pads udev's hardware database marks a joystick against this sort: rudder pedals
        // with three axes and no key, and a pad with four well-known keyboard keys.
        assert_eq!(
            sorted("9", "0", "0", "7", "0", "0003"),
            marks(&["input", "accelerometer"])
        );
        assert_eq!(
            sorted(
                "b",
                "3ff000000000000 0 1008001800 2000000000000 0",
                "0",
                "3003f",
                "0",
                "0005"
            ),
            marks(&["input", "key"])
        );
    }

    #[test]
    fn the_controllers_switch_passes_a_joystick_alone() {
        assert!(sorted_capture(DUALSENSE_PAD).gamepad_alone());
        assert!(sorted_capture(XBOX_PAD).gamepad_alone());
        assert!(!sorted_capture(KEYBOARD).gamepad_alone());
        assert!(!sorted_capture(MOUSE).gamepad_alone());
        assert!(!sorted_capture(NUMBER_PAD).gamepad_alone());
        assert!(!sorted("3", "300000000 0 0 0 fffffffe", "0", "0", "0", "0003").gamepad_alone());
    }

    /// The rarer bits; the tests of the choice and of the watch drive letters, a mouse and whole
    /// pads.
    #[test]
    fn a_description_vouches_for_a_gamepad_that_can_neither_type_nor_point() {
        let vouches = |key, rel, abs| {
            Description::parse("f", key, rel, abs, "0", "0003")
                .unwrap()
                .vouches_for_a_gamepad()
        };
        // A Wii Remote's buttons and arrow keys (linux 7.3 `drivers/hid/hid-wiimote-modules.c`
        // `wiimod_keys_map`).
        assert!(vouches(
            "10800000 0 1003000000000006 0 0 168000000000 0",
            "0",
            "0"
        ));
        for (case, key, rel, abs) in [
            (
                "the number pad's Enter",
                "ff00000000 0 0 100000000 0",
                "0",
                "3",
            ),
            ("a phone's digits", "3ff 0 0 0 ff00000000 0 0 0 0", "0", "3"),
            ("a mouse button", "ff00010000 0 0 0 0", "0", "18"),
            ("a pointer's motion", "ff00000000 0 0 0 0", "1", "18"),
            (
                "a touchscreen",
                "400 ff00000000 0 0 0 0",
                "0",
                "60000000000000",
            ),
        ] {
            assert!(!vouches(key, rel, abs), "{case}");
        }
        assert!(vouches("ff00000000 0 0 0 0", "0", "18"), "the control");
    }

    #[test]
    fn an_unreadable_description_is_an_error() {
        Description::parse("", "0", "0", "0", "0", "0003").unwrap_err();
        Description::parse("0", "xyz", "0", "0", "0", "0003").unwrap_err();
        Description::parse("0", "0", "0", "0", "0", "zz").unwrap_err();
    }
}
