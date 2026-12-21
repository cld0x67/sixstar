//! A fake `/dev`, udev data folder and `/sys` of a test's own, where input devices come and go.

use std::fmt::Write as _;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;

use sixstar::engine::sandbox::{Devices, InputNode, PadWatch, SteamLists};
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
            Self::Unreadable => None,
        }
    }
}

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
    pub(crate) fn watched(&self) -> (PadWatch, Vec<InputNode>) {
        let mut watch = PadWatch::begin(&self.devices()).unwrap();
        let chosen = watch.select(SteamLists::Absent);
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

    /// An event node with its device number and udev marks, or no marks file when `marks` is
    /// `None`: its `/sys` entry first, then its node, as the kernel makes them.
    pub(crate) fn event(&self, name: &str, minor: u32, marks: Option<&[&str]>) -> PathBuf {
        let sys = self.sys.join("class/input").join(name);
        fs::create_dir_all(&sys).unwrap();
        fs::write(sys.join("dev"), format!("13:{minor}\n")).unwrap();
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
        if let Some(description) = kind.description() {
            let capabilities = folder.join("capabilities");
            fs::create_dir_all(&capabilities).unwrap();
            fs::write(capabilities.join("ev"), format!("{}\n", description.ev)).unwrap();
            fs::write(capabilities.join("key"), format!("{}\n", description.key)).unwrap();
            fs::write(capabilities.join("rel"), format!("{}\n", description.rel)).unwrap();
            fs::write(capabilities.join("abs"), format!("{}\n", description.abs)).unwrap();
            fs::write(
                folder.join("properties"),
                format!("{}\n", description.properties),
            )
            .unwrap();
            fs::write(
                folder.join("id/bustype"),
                format!("{}\n", description.bustype),
            )
            .unwrap();
        }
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

    /// Gives the event node the sysfs device its `device` link names, without a hidraw node.
    pub(crate) fn device(&self, event: &str) {
        let link = self.sys.join("class/input").join(event).join("device");
        if link.symlink_metadata().is_ok() {
            return;
        }
        let target = self
            .sys
            .join("devices")
            .join(event)
            .join("input")
            .join(format!("input_{event}"));
        fs::create_dir_all(&target).unwrap();
        symlink(
            format!("../../../devices/{event}/input/input_{event}"),
            &link,
        )
        .unwrap();
    }

    /// Hangs another event node from the sysfs device of `owner`.
    pub(crate) fn share(&self, event: &str, owner: &str) {
        let target = self
            .sys
            .join("devices")
            .join(owner)
            .join("input")
            .join(format!("input_{event}"));
        fs::create_dir_all(&target).unwrap();
        symlink(
            format!("../../../devices/{owner}/input/input_{event}"),
            self.sys.join("class/input").join(event).join("device"),
        )
        .unwrap();
    }

    /// A hidraw sysfs entry for the event node's HID device, and its node under `dev` when
    /// `mode` is `Some`.
    pub(crate) fn hidraw(&self, event: &str, hidraw: &str, mode: Option<u32>) -> PathBuf {
        self.device(event);
        let folder = self.sys.join("devices").join(event).join("hidraw");
        fs::create_dir_all(&folder).unwrap();
        fs::create_dir_all(folder.join(hidraw)).unwrap();
        fs::create_dir_all(folder.join("not-a-node")).unwrap();
        let host = self.dev.join(hidraw);
        if let Some(mode) = mode {
            fs::write(&host, format!("bytes of {hidraw}")).unwrap();
            fs::set_permissions(&host, fs::Permissions::from_mode(mode)).unwrap();
        }
        host
    }
}
