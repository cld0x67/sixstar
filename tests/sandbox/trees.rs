//! A fake `/dev`, udev data folder and `/sys` of a test's own, where input devices come and go.

use std::fmt::Write as _;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use sixstar::engine::sandbox::{Devices, InputNode, PadWatch, RawNodes, SteamLists};
use tempfile::TempDir;

/// The kernel's description of an input device: the sysfs files udev's `input_id` reads.
#[derive(Clone, Copy)]
struct Description {
    ev: &'static str,
    key: &'static str,
    rel: &'static str,
    abs: &'static str,
    properties: &'static str,
    bustype: &'static str,
}

/// The kind of input device an arrival is, with the kernel description it carries.
#[derive(Clone, Copy)]
pub(crate) enum Kind {
    Pad,
    Keyboard,
    Mouse,
    NumberPad,
    Touchpad,
    Tablet,
    Motion,
    KeyOnly,
    KeyboardWithJoystick,
    /// Rudder pedals with three axes and no key, which input_id alone takes for motion sensors
    /// and udev's hardware database marks a joystick (systemd `hwdb.d/60-input-id.hwdb`, "CH
    /// Products Pro Pedals"); no real capture.
    Pedals,
    /// A pad with four of input_id's well-known keyboard keys, which input_id alone takes for no
    /// joystick and udev's hardware database marks one (systemd `hwdb.d/60-input-id.hwdb`, "XBox
    /// Series Elite controller"); the Xbox pad's capture with four keys added, no real capture.
    PadWithKeyboardKeys,
    /// An Xbox pad over Bluetooth, which has a menu key too (the capture of `input_id`'s tests).
    XboxPad,
    /// A Switch Pro pad, by what linux 7.3 `drivers/hid/hid-nintendo.c` gives it: no capture.
    SwitchPad,
    /// Letters, eight joystick buttons and a stick, which input_id alone takes for a joystick and
    /// no keyboard; no real capture.
    LettersWithJoystick,
    /// A mouse with two more axes, which input_id alone takes for a joystick and no mouse; no real
    /// capture.
    MouseWithAxes,
    Unreadable,
}

impl Kind {
    fn description(self) -> Option<Description> {
        let description = |ev, key, rel, abs, properties, bustype| Description {
            ev,
            key,
            rel,
            abs,
            properties,
            bustype,
        };
        match self {
            Self::Pad => Some(description(
                "20000b",
                "7fdb000000000000 0 0 0 0",
                "0",
                "3003f",
                "0",
                "0005",
            )),
            Self::Keyboard => Some(description(
                "120013",
                "1000000000007 ff9f207ac14057ff febeffdfffefffff fffffffffffffffe",
                "0",
                "0",
                "0",
                "0003",
            )),
            Self::Mouse => Some(description(
                "17",
                "1f0000 0 0 0 0",
                "1943",
                "0",
                "0",
                "0003",
            )),
            Self::NumberPad => Some(description(
                "3",
                "70000 0 1000 200005000fffa0 2814403e0444000",
                "0",
                "0",
                "0",
                "0000",
            )),
            Self::Touchpad => Some(description(
                "1b",
                "e520 10000 0 0 0 0",
                "0",
                "2e0800000000003",
                "5",
                "0018",
            )),
            Self::Tablet => Some(description("b", "800 0 0 0 0 0", "0", "3", "0", "0003")),
            Self::Motion => Some(description("19", "0", "0", "3f", "40", "0005")),
            Self::KeyOnly => Some(description(
                "3",
                "8000 10000000000000 0",
                "0",
                "0",
                "0",
                "0019",
            )),
            Self::KeyboardWithJoystick => Some(description(
                "3",
                "300000000 0 0 0 fffffffe",
                "0",
                "0",
                "0",
                "0003",
            )),
            Self::Pedals => Some(description("9", "0", "0", "7", "0", "0003")),
            Self::PadWithKeyboardKeys => Some(description(
                "b",
                "3ff000000000000 0 1008001800 2000000000000 0",
                "0",
                "3003f",
                "0",
                "0005",
            )),
            Self::XboxPad => Some(description(
                "b",
                "3ff000000000000 0 800 0 0",
                "0",
                "3003f",
                "0",
                "0005",
            )),
            Self::SwitchPad => Some(description(
                "20000b",
                "7ffb000000000000 0 0 0 0",
                "0",
                "3001b",
                "0",
                "0005",
            )),
            Self::LettersWithJoystick => Some(description(
                "b",
                "ff00000000 0 0 0 7f07fc3ff0000",
                "0",
                "3",
                "0",
                "0003",
            )),
            Self::MouseWithAxes => {
                Some(description("f", "1f0000 0 0 0 0", "103", "18", "0", "0003"))
            }
            Self::Unreadable => None,
        }
    }
}

/// Writes the kernel's description of `kind` into the folder of an input device, which gets none
/// for [`Kind::Unreadable`].
pub(crate) fn describe(folder: &Path, kind: Kind) {
    let Some(description) = kind.description() else {
        return;
    };
    for (file, text) in [
        ("capabilities/ev", description.ev),
        ("capabilities/key", description.key),
        ("capabilities/rel", description.rel),
        ("capabilities/abs", description.abs),
        ("properties", description.properties),
        ("id/bustype", description.bustype),
    ] {
        let file = folder.join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, format!("{text}\n")).unwrap();
    }
}

/// What a HID device with a raw node is: its ids and its report descriptor.
#[derive(Clone, Copy)]
pub(crate) enum Reports {
    /// A Game Pad collection with two sticks' axes, and reports of the maker's own page.
    Pad,
    /// The same pad on the other bus.
    PadByCable,
    /// A Joystick collection of another maker.
    OtherPad,
    /// A Multi-axis Controller collection, which names neither a joystick nor a game pad.
    Wheel,
    /// The same wheel on the other bus.
    WheelByCable,
    Keyboard,
    Mouse,
    /// The maker's own page alone, as a keyboard's second interface can have.
    VendorOnly,
    /// The maker's own page alone, with the maker and product of [`Self::Pad`].
    PadsOtherInterface,
    /// A Steam Controller, given a pad's reports.
    Valves,
    /// A pad's reports on a device whose ids have another form than the kernel's.
    PadWithoutIds,
}

impl Reports {
    fn id(self) -> &'static str {
        match self {
            Self::Pad => PAD_HID_ID,
            Self::PadByCable | Self::PadsOtherInterface => "0003:0000054C:00000CE6",
            Self::OtherPad => "0003:00002DC8:00003106",
            Self::Wheel => "0005:00001234:00005678",
            Self::WheelByCable => "0003:00001234:00005678",
            Self::Keyboard => "0003:0000046D:0000C31C",
            Self::Mouse => "0003:0000046D:0000C077",
            Self::VendorOnly => "0003:0000258A:00002022",
            Self::Valves => "0003:000028DE:00001102",
            Self::PadWithoutIds => "054c:0ce6",
        }
    }

    fn descriptor(self) -> &'static [u8] {
        match self {
            Self::Pad | Self::PadByCable | Self::Valves | Self::PadWithoutIds => &[
                0x05, 0x01, 0x09, 0x05, 0xA1, 0x01, 0x09, 0x30, 0x09, 0x31, 0x15, 0x00, 0x26, 0xFF,
                0x00, 0x75, 0x08, 0x95, 0x02, 0x81, 0x02, 0x06, 0x00, 0xFF, 0x09, 0x21, 0x95, 0x2F,
                0x91, 0x02, 0xC0,
            ],
            Self::OtherPad => &[
                0x05, 0x01, 0x09, 0x04, 0xA1, 0x01, 0x09, 0x30, 0x75, 0x08, 0x95, 0x01, 0x81, 0x02,
                0xC0,
            ],
            Self::Wheel | Self::WheelByCable => &[
                0x05, 0x01, 0x09, 0x08, 0xA1, 0x01, 0x09, 0x30, 0x75, 0x08, 0x95, 0x01, 0x81, 0x02,
                0xC0,
            ],
            // HID 1.11 appendix E.6, cut to the modifier keys.
            Self::Keyboard => &[
                0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00,
                0x25, 0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02, 0xC0,
            ],
            Self::Mouse => &[
                0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x09, 0x30, 0x09, 0x31, 0x75, 0x08, 0x95, 0x02,
                0x81, 0x06, 0xC0,
            ],
            Self::VendorOnly | Self::PadsOtherInterface => &[
                0x06, 0xFF, 0xFF, 0x09, 0x01, 0xA1, 0x01, 0x09, 0x02, 0x75, 0x08, 0x95, 0x20, 0x81,
                0x02, 0xC0,
            ],
        }
    }
}

/// What the kernel says of the HID device of [`Reports::Pad`], and what it tells of the person's
/// pad and computer beside it.
pub(crate) const PAD_HID_ID: &str = "0005:0000054C:00000CE6";
pub(crate) const HID_NAME: &str = "Wireless Pad";
const PAD_ADDRESS: &str = "a0:ab:51:00:00:01";
const COMPUTER_ADDRESS: &str = "00:1a:7d:00:00:02";

pub(crate) struct Trees {
    pub(crate) root: PathBuf,
    /// Owns the folder of [`Self::new`]; `None` for trees at a folder of the caller's.
    folder: Option<TempDir>,
    pub(crate) dev: PathBuf,
    pub(crate) udev: PathBuf,
    pub(crate) sys: PathBuf,
}

impl Drop for Trees {
    fn drop(&mut self) {
        // The temp folder of `new` goes with the trees made in it.
        drop(self.folder.take());
    }
}

impl Trees {
    pub(crate) fn new() -> Self {
        let folder = tempfile::Builder::new()
            .prefix("devices-")
            .tempdir()
            .unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        let mut trees = Self::under(root);
        trees.folder = Some(folder);
        trees
    }

    /// Trees under `root`, which stays the caller's.
    pub(crate) fn under(root: PathBuf) -> Self {
        let trees = Self {
            dev: root.join("dev"),
            udev: root.join("udev/data"),
            sys: root.join("sys"),
            root,
            folder: None,
        };
        for folder in [
            trees.dev.join("input"),
            trees.udev.clone(),
            trees.sys.join("class/input"),
        ] {
            fs::create_dir_all(folder).unwrap();
        }
        trees
    }

    pub(crate) fn devices(&self) -> Devices {
        Devices {
            dev: self.dev.clone(),
            udev: self.udev.clone(),
            sys: self.sys.clone(),
        }
    }

    /// The pads chosen as the launcher chooses them: under a watch that began first, with no Steam
    /// list crossing.
    pub(crate) fn watched(&self, raw: RawNodes) -> (PadWatch, Vec<InputNode>) {
        let mut watch = PadWatch::begin(&self.devices()).unwrap();
        let chosen = watch.select(SteamLists::Absent, raw);
        (watch, chosen)
    }

    /// Writes the udev marks of a device number.
    pub(crate) fn marked(&self, minor: u32, marks: &[&str]) {
        self.entry(minor, 1, marks);
    }

    /// Writes udev's entry for a device number, whose device udev first saw at `initialized`.
    pub(crate) fn entry(&self, minor: u32, initialized: u32, marks: &[&str]) {
        let mut entry = format!("I:{initialized}\n");
        for mark in marks {
            writeln!(entry, "E:{mark}").unwrap();
        }
        fs::write(self.udev.join(format!("c13:{minor}")), entry).unwrap();
    }

    /// Writes udev's entry for the input device `input` itself, which udev first saw at
    /// `initialized`.
    pub(crate) fn input_entry(&self, input: &str, initialized: u32) {
        fs::write(
            self.udev.join(format!("+input:{input}")),
            format!("I:{initialized}\nE:ID_INPUT=1\n"),
        )
        .unwrap();
    }

    /// An event node with its device number and udev marks, on a device the kernel describes as a
    /// pad whatever the marks say; with neither marks nor a device when `marks` is `None`: its
    /// `/sys` entry first, then its node, as the kernel makes them.
    pub(crate) fn event(&self, name: &str, minor: u32, marks: Option<&[&str]>) -> PathBuf {
        let sys = self.sys.join("class/input").join(name);
        fs::create_dir_all(&sys).unwrap();
        fs::write(sys.join("dev"), format!("13:{minor}\n")).unwrap();
        if marks.is_some() {
            self.device(name);
        }
        let host = self.dev.join("input").join(name);
        fs::write(&host, format!("bytes of {name}")).unwrap();
        if let Some(marks) = marks {
            self.marked(minor, marks);
        }
        host
    }

    /// The event node `event` of a device that arrives: its `/sys` entries first, under the
    /// device folder `devices/<device>` with its vendor, product and kernel description, then its
    /// node, as the kernel makes them. udev's entry comes after, by [`Self::entry`].
    pub(crate) fn arrive(
        &self,
        event: &str,
        minor: u32,
        device: &str,
        (vendor, product): (&str, &str),
        kind: Kind,
    ) -> PathBuf {
        let folder = self.sys.join("devices").join(device);
        fs::create_dir_all(folder.join("id")).unwrap();
        fs::write(folder.join("id/vendor"), format!("{vendor}\n")).unwrap();
        fs::write(folder.join("id/product"), format!("{product}\n")).unwrap();
        fs::write(folder.join("id/bustype"), "0003\n").unwrap();
        describe(&folder, kind);
        fs::create_dir_all(folder.join(event)).unwrap();
        fs::write(folder.join(event).join("dev"), format!("13:{minor}\n")).unwrap();
        let class = self.sys.join("class/input").join(event);
        fs::create_dir_all(&class).unwrap();
        fs::write(class.join("dev"), format!("13:{minor}\n")).unwrap();
        symlink(format!("../../../devices/{device}"), class.join("device")).unwrap();
        let host = self.dev.join("input").join(event);
        fs::write(&host, format!("bytes of {event}")).unwrap();
        host
    }

    /// The device of `event` leaves: the kernel takes its node and its `/sys` entry, udev its
    /// entry.
    pub(crate) fn leave(&self, event: &str, minor: u32) {
        fs::remove_file(self.dev.join("input").join(event)).unwrap();
        fs::remove_dir_all(self.sys.join("class/input").join(event)).unwrap();
        if let Err(error) = fs::remove_file(self.udev.join(format!("c13:{minor}"))) {
            assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        }
    }

    /// An event node of a virtual input device, under `devices/virtual/input`, with its class
    /// entry as a link to the event's folder: its `/sys` entries first, then its node, as the
    /// kernel makes them.
    pub(crate) fn virtual_pad(
        &self,
        event: &str,
        input: &str,
        minor: u32,
        marks: &[&str],
    ) -> PathBuf {
        let folder = self.sys.join("devices/virtual/input").join(input);
        let event_folder = folder.join(event);
        fs::create_dir_all(&event_folder).unwrap();
        fs::write(event_folder.join("dev"), format!("13:{minor}\n")).unwrap();
        fs::write(event_folder.join("name"), format!("{input}\n")).unwrap();
        describe(&folder, Kind::Pad);
        self.input_entry(input, 1);
        symlink(format!("../../{input}"), event_folder.join("device")).unwrap();
        symlink(
            format!("../../devices/virtual/input/{input}/{event}"),
            self.sys.join("class/input").join(event),
        )
        .unwrap();
        let host = self.dev.join("input").join(event);
        fs::write(&host, format!("bytes of {event}")).unwrap();
        self.marked(minor, marks);
        host
    }

    /// Writes the vendor and product of the input device of `event`, whose `device` link is there,
    /// as the kernel writes them.
    pub(crate) fn ids(&self, event: &str, (vendor, product): (&str, &str)) {
        let folder = self.sys.join("class/input").join(event).join("device/id");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("vendor"), format!("{vendor}\n")).unwrap();
        fs::write(folder.join("product"), format!("{product}\n")).unwrap();
    }

    /// Gives the event node an input device of its own, a pad to the kernel, without a hidraw node.
    fn device(&self, event: &str) {
        self.share(event, event, Kind::Pad);
    }

    /// Hangs the event node, as an input device the kernel describes as `kind`, from the device of
    /// the event node `owner`: its `device` link then names no other.
    pub(crate) fn share(&self, event: &str, owner: &str, kind: Kind) {
        let class = self.sys.join("class/input").join(event);
        // An event number is no input number, but each is used once here.
        let input = event.replace(|letter: char| !letter.is_ascii_digit(), "");
        let device = format!("devices/{owner}/input/input{input}");
        let target = self.sys.join(&device);
        fs::create_dir_all(target.join(event)).unwrap();
        fs::copy(class.join("dev"), target.join(event).join("dev")).unwrap();
        describe(&target, kind);
        self.input_entry(&format!("input{input}"), 1);
        let link = class.join("device");
        if let Err(error) = fs::remove_file(&link) {
            assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        }
        symlink(format!("../../../{device}"), link).unwrap();
    }

    /// A pad's hidraw node for the device of the event node, with `mode` under `dev`, or missing
    /// there when `mode` is `None`.
    pub(crate) fn hidraw(&self, event: &str, hidraw: &str, mode: Option<u32>) -> PathBuf {
        let host = self.raw(event, hidraw, Reports::Pad);
        match mode {
            Some(mode) => fs::set_permissions(&host, fs::Permissions::from_mode(mode)).unwrap(),
            None => fs::remove_file(&host).unwrap(),
        }
        host
    }

    /// The raw node `hidraw` of the HID device at `devices/<device>`: its `/sys` entries first,
    /// then its node, as the kernel makes them. Its device number is `244:` and the digits of its
    /// name.
    pub(crate) fn raw(&self, device: &str, hidraw: &str, reports: Reports) -> PathBuf {
        let hid = self.sys.join("devices").join(device);
        let folder = hid.join("hidraw").join(hidraw);
        fs::create_dir_all(&folder).unwrap();
        // An entry that is no node.
        fs::create_dir_all(hid.join("hidraw/not-a-node")).unwrap();
        self.reports(device, reports);
        let minor = hidraw.strip_prefix("hidraw").unwrap();
        fs::write(folder.join("dev"), format!("244:{minor}\n")).unwrap();
        symlink("../..", folder.join("device")).unwrap();
        let class = self.sys.join("class/hidraw");
        fs::create_dir_all(&class).unwrap();
        symlink(
            format!("../../devices/{device}/hidraw/{hidraw}"),
            class.join(hidraw),
        )
        .unwrap();
        let host = self.dev.join(hidraw);
        fs::write(&host, format!("bytes of {hidraw}")).unwrap();
        fs::set_permissions(&host, fs::Permissions::from_mode(0o600)).unwrap();
        host
    }

    /// Writes the ids, name, addresses and report descriptor of the HID device at
    /// `devices/<device>`.
    pub(crate) fn reports(&self, device: &str, reports: Reports) {
        let hid = self.sys.join("devices").join(device);
        fs::write(
            hid.join("uevent"),
            format!(
                "DRIVER=pad\nHID_ID={}\nHID_NAME={HID_NAME}\nHID_PHYS={COMPUTER_ADDRESS}\n\
                 HID_UNIQ={PAD_ADDRESS}\nMODALIAS=hid:pad\n",
                reports.id()
            ),
        )
        .unwrap();
        fs::write(hid.join("report_descriptor"), reports.descriptor()).unwrap();
    }

    /// The HID device at `devices/<device>` leaves with its input devices and its raw node, in the
    /// kernel's order: [`Self::raw_starts_to_leave`], then [`Self::raw_is_gone`].
    pub(crate) fn raw_leaves(&self, device: &str, hidraw: &str) {
        self.raw_starts_to_leave(device);
        self.raw_is_gone(device, hidraw);
    }

    /// The kernel takes a leaving HID device's ids and reports while its nodes are still there.
    pub(crate) fn raw_starts_to_leave(&self, device: &str) {
        let hid = self.sys.join("devices").join(device);
        fs::remove_file(hid.join("uevent")).unwrap();
        fs::remove_file(hid.join("report_descriptor")).unwrap();
    }

    /// Then its driver goes, and takes the input devices and the raw node.
    pub(crate) fn raw_is_gone(&self, device: &str, hidraw: &str) {
        let hid = self.sys.join("devices").join(device);
        if let Err(error) = fs::remove_dir_all(hid.join("input")) {
            assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        }
        fs::remove_file(self.dev.join(hidraw)).unwrap();
        fs::remove_file(self.sys.join("class/hidraw").join(hidraw)).unwrap();
        fs::remove_dir_all(hid).unwrap();
    }
}
