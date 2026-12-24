//! A fake `/dev`, udev data folder and `/sys` of a test's own, whose pad event nodes are pipes
//! carrying the kernel's event records.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use rustix::fs::{CWD, Mode, mkfifoat};
use sixstar::engine::sandbox::Devices;
use tempfile::TempDir;

/// The kernel's description of an Xbox pad over Bluetooth (ev, key, rel, abs, properties,
/// bustype), as `tests/sandbox/trees.rs` takes it from a real pad.
pub(crate) const PAD: [&str; 6] = ["b", "3ff000000000000 0 800 0 0", "0", "3003f", "0", "0005"];

/// The kernel's description of a keyboard.
pub(crate) const KEYBOARD: [&str; 6] = [
    "120013",
    "1000000000007 ff9f207ac14057ff febeffdfffefffff fffffffffffffffe",
    "0",
    "0",
    "0",
    "0003",
];

/// A mouse's.
pub(crate) const MOUSE: [&str; 6] = ["17", "1f0000 0 0 0 0", "1943", "0", "0", "0003"];

/// One kernel event record's bytes: on a 64-bit computer a 16-byte timeval, then type, code and
/// value.
pub(crate) const EVENT: usize = if cfg!(target_pointer_width = "64") {
    24
} else {
    16
};

pub(crate) struct Trees {
    folder: Option<TempDir>,
    pub(crate) dev: PathBuf,
    pub(crate) udev: PathBuf,
    pub(crate) sys: PathBuf,
    /// The test's own writing side of each pipe node, kept open for as long as the test runs.
    pipes: HashMap<PathBuf, File>,
}

impl Drop for Trees {
    fn drop(&mut self) {
        drop(self.folder.take());
    }
}

impl Trees {
    pub(crate) fn new() -> Self {
        let folder = tempfile::Builder::new().prefix("pads-").tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        let mut trees = Self::under(&root);
        trees.folder = Some(folder);
        trees
    }

    fn under(root: &Path) -> Self {
        let trees = Self {
            dev: root.join("dev"),
            udev: root.join("udev/data"),
            sys: root.join("sys"),
            folder: None,
            pipes: HashMap::new(),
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

    pub(crate) fn path(&self, event: &str) -> PathBuf {
        self.dev.join("input").join(event)
    }

    /// Writes the kernel's description of an input device under `/sys`.
    fn describe(&self, event: &str, minor: u32, description: &[&str; 6]) {
        let folder = self.sys.join("devices").join(event);
        fs::create_dir_all(folder.join("id")).unwrap();
        fs::write(folder.join("id/vendor"), "045e\n").unwrap();
        fs::write(folder.join("id/product"), "02e0\n").unwrap();
        fs::write(folder.join("id/bustype"), format!("{}\n", description[5])).unwrap();
        let capabilities = folder.join("capabilities");
        fs::create_dir_all(&capabilities).unwrap();
        fs::write(capabilities.join("ev"), format!("{}\n", description[0])).unwrap();
        fs::write(capabilities.join("key"), format!("{}\n", description[1])).unwrap();
        fs::write(capabilities.join("rel"), format!("{}\n", description[2])).unwrap();
        fs::write(capabilities.join("abs"), format!("{}\n", description[3])).unwrap();
        fs::write(folder.join("properties"), format!("{}\n", description[4])).unwrap();
        let class = self.sys.join("class/input").join(event);
        fs::create_dir_all(&class).unwrap();
        fs::write(class.join("dev"), format!("13:{minor}\n")).unwrap();
        symlink(format!("../../../devices/{event}"), class.join("device")).unwrap();
    }

    fn udev_entry(&self, minor: u32, marks: &[&str]) {
        let mut entry = String::from("I:1\n");
        for mark in marks {
            entry.push_str("E:");
            entry.push_str(mark);
            entry.push('\n');
        }
        fs::write(self.udev.join(format!("c13:{minor}")), entry).unwrap();
    }

    /// Makes an event node a pipe and keeps its writing side.
    fn pipe(&mut self, event: &str) {
        let path = self.path(event);
        mkfifoat(CWD, &path, Mode::from_raw_mode(0o600)).unwrap();
        let writer = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        self.pipes.insert(path, writer);
    }

    /// Adds a pad whose event node is a pipe, in the order the kernel and udev make them: its
    /// `/sys` entries, then its node, then udev's entry.
    pub(crate) fn pad(&mut self, event: &str, minor: u32) {
        self.describe(event, minor, &PAD);
        self.pipe(event);
        self.udev_entry(minor, &["ID_INPUT_JOYSTICK=1"]);
    }

    /// Adds a pad chosen by the udev rule whose node does not exist: opening it fails.
    pub(crate) fn missing_pad(&self, event: &str, minor: u32) {
        self.describe(event, minor, &PAD);
        self.udev_entry(minor, &["ID_INPUT_JOYSTICK=1"]);
    }

    /// Adds a pad whose node is a pipe no one writes to: reading it ends at once.
    pub(crate) fn silent_pad(&self, event: &str, minor: u32) {
        self.describe(event, minor, &PAD);
        mkfifoat(CWD, self.path(event), Mode::from_raw_mode(0o600)).unwrap();
        self.udev_entry(minor, &["ID_INPUT_JOYSTICK=1"]);
    }

    /// Adds an input device that is not chosen as a pad, with a node a test may write to.
    pub(crate) fn other(
        &mut self,
        event: &str,
        minor: u32,
        description: &[&str; 6],
        marks: &[&str],
    ) {
        self.describe(event, minor, description);
        self.pipe(event);
        self.udev_entry(minor, marks);
    }

    /// Adds Steam's virtual pad: its device lies under `devices/virtual/input` with Steam's
    /// vendor and product, as the kernel reports it.
    pub(crate) fn steam_pad(&mut self, event: &str, input: &str, minor: u32) {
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
        let id = folder.join("id");
        fs::create_dir_all(&id).unwrap();
        fs::write(id.join("vendor"), "28de\n").unwrap();
        fs::write(id.join("product"), "11ff\n").unwrap();
        self.pipe(event);
        self.udev_entry(minor, &["ID_INPUT_JOYSTICK=1"]);
    }

    /// Writes raw bytes into a pipe node, as the kernel would write event records.
    pub(crate) fn send_bytes(&mut self, event: &str, bytes: &[u8]) {
        let path = self.path(event);
        let writer = self.pipes.get_mut(&path).expect("a pipe node of this test");
        writer.write_all(bytes).unwrap();
    }

    pub(crate) fn send(&mut self, event: &str, records: &[[u8; EVENT]]) {
        for record in records {
            self.send_bytes(event, record);
        }
    }

    /// Unplugs a pad as the kernel and udev do: its node is moved away, then its `/sys` entries
    /// and udev's entry go, then the test closes its own writing side. Returns where the node
    /// went, where a descriptor that stayed open would still point.
    pub(crate) fn unplug(&mut self, event: &str, minor: u32) -> PathBuf {
        let node = self.path(event);
        let gone = self.dev.join("input").join(format!("{event}.gone"));
        fs::rename(&node, &gone).unwrap();
        fs::remove_dir_all(self.sys.join("class/input").join(event)).unwrap();
        let devices = self.sys.join("devices").join(event);
        if devices.is_dir() {
            fs::remove_dir_all(&devices).unwrap();
        }
        fs::remove_file(self.udev.join(format!("c13:{minor}"))).unwrap();
        drop(self.pipes.remove(&node));
        gone
    }
}
