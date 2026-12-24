//! A gamepad's own raw HID node, `hidrawN`, and whether its HID device is a gamepad alone.
//!
//! A raw node carries every report of its HID device, whichever input node the kernel sorts them
//! into. One HID device can be a gamepad and a keyboard at once, and its raw node then carries what
//! the person types.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::mem;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use rustix::fs::{Access, access};

use super::controllers::{Devices, InputNode, Number, Sysfs, keyboard_or_mouse, numbered};
use super::{input_id, names};

/// The class of the raw nodes under `<sys>/class`.
pub(super) const CLASS: &str = "hidraw";
/// The word a raw node's name starts with.
pub(super) const NODE: &str = "hidraw";

/// What the game finds of a raw node under `/sys`, where Wine looks for the pad's name and ids. The
/// kernel's own entry also holds the pad's serial number or Bluetooth address and the address of
/// this computer's Bluetooth adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawEntry {
    /// The bus, vendor and product, as the kernel writes them.
    pub id: String,
    pub name: OsString,
}

/// A raw node that goes to the game beside its pad's event node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RawPad {
    pub(super) node: InputNode,
    pub(super) number: Number,
    pub(super) hid: Hid,
}

/// The kernel's account of a HID device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Hid {
    /// Its folder under `/sys`, without links.
    folder: PathBuf,
    id: String,
    name: OsString,
    descriptor: Vec<u8>,
}

/// What a HID device is while a game may read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Verdict {
    Gamepad,
    /// It types or points.
    TypesOrPoints,
    /// Nothing makes it a gamepad so far. The kernel makes a PlayStation pad's raw node before its
    /// input devices (linux 7.3 `drivers/hid/hid-playstation.c` `ps_probe`).
    Undecided,
}

/// The raw node of the pad whose event node is `event`: its HID device's only one, when that device
/// is a gamepad alone and the person may read and write the node.
///
/// Nothing opens the node to find that out: an open reaches the pad's driver, which may act on it
/// (linux 7.3 `drivers/hid/hidraw.c` `hidraw_open`).
pub(super) fn beside(devices: &Devices, event: &OsStr) -> Option<RawPad> {
    let Devices { dev, udev, sys } = devices;
    let input = fs::canonicalize(sys.join("class/input").join(event).join("device")).ok()?;
    let inputs = input
        .parent()
        .filter(|inputs| inputs.file_name() == Some(OsStr::new("input")))?;
    let folder = inputs.parent()?;
    if !folder.starts_with(fs::canonicalize(sys).ok()?.join("devices")) {
        return None;
    }
    let mut nodes = names(&folder.join(NODE))
        .ok()?
        .into_iter()
        .filter(|name| numbered(NODE, name));
    let (Some(name), None) = (nodes.next(), nodes.next()) else {
        return None;
    };
    let number = Number::of(sys, CLASS, &name)?;
    let hid = Hid::of(sys, &name).ok()?;
    if hid.folder != folder || !hid.gamepad_alone(udev) {
        return None;
    }
    let host = dev.join(&name);
    access(&host, Access::READ_OK | Access::WRITE_OK).ok()?;
    let node = InputNode {
        host,
        inside: Path::new("/dev").join(&name),
        sysfs: Some(Sysfs::Raw(RawEntry {
            id: hid.id.clone(),
            name: hid.name.clone(),
        })),
    };
    Some(RawPad { node, number, hid })
}

impl Hid {
    /// Reads the HID device of the raw node `name`.
    ///
    /// # Errors
    ///
    /// When its folder, ids, name or report descriptor cannot be read, or the ids have another form
    /// than the kernel's.
    pub(super) fn of(sys: &Path, name: &OsStr) -> io::Result<Self> {
        let folder = fs::canonicalize(sys.join("class").join(CLASS).join(name).join("device"))?;
        // A name is any bytes: the kernel cuts a long one anywhere.
        let uevent = fs::read(folder.join("uevent"))?;
        let field = |key: &[u8]| {
            uevent
                .split(|&byte| byte == b'\n')
                .find_map(|line| line.strip_prefix(key))
        };
        let id = field(b"HID_ID=")
            .and_then(|id| str::from_utf8(id).ok())
            .filter(|id| is_id(id))
            .ok_or_else(|| invalid("the HID device has no ids"))?
            .to_owned();
        let name =
            field(b"HID_NAME=").ok_or_else(|| invalid("the HID device has no line for a name"))?;
        Ok(Self {
            id,
            name: OsString::from_vec(name.to_vec()),
            descriptor: fs::read(folder.join("report_descriptor"))?,
            folder,
        })
    }

    /// What the device is, by the kernel's account of it alone; `passed` are the devices of the raw
    /// nodes the game was given.
    pub(super) fn judge(&self, passed: &[RawPad]) -> Verdict {
        if types_or_points(&self.descriptor) {
            return Verdict::TypesOrPoints;
        }
        let Ok(inputs) = self.inputs() else {
            return Verdict::Undecided;
        };
        let mut gamepad = passed.iter().any(|raw| self.is_model_of(&raw.hid));
        let mut all_read = true;
        for input in inputs {
            let Ok(description) = input_id::describe(&input) else {
                all_read = false;
                continue;
            };
            let marks = description.sort();
            if marks.keyboard_or_mouse() {
                return Verdict::TypesOrPoints;
            }
            gamepad |= marks.gamepad_alone();
        }
        if gamepad && all_read {
            Verdict::Gamepad
        } else {
            Verdict::Undecided
        }
    }

    /// Whether no input device of this device types or points, by the kernel's account and by
    /// udev's marks, and its reports neither. What cannot be read counts as if it did.
    fn gamepad_alone(&self, udev: &Path) -> bool {
        !types_or_points(&self.descriptor)
            && self.inputs().is_ok_and(|inputs| {
                inputs.iter().all(|input| {
                    input_id::describe(input)
                        .is_ok_and(|description| !description.sort().keyboard_or_mouse())
                        && unmarked(input, udev)
                })
            })
    }

    /// The folders of its input devices.
    fn inputs(&self) -> io::Result<Vec<PathBuf>> {
        let folder = self.folder.join("input");
        Ok(names(&folder)?
            .into_iter()
            .filter(|name| numbered("input", name))
            .map(|name| folder.join(name))
            .collect())
    }

    /// Whether both have the same ids and send the same reports: a pad that comes back has a new
    /// folder under `/sys`.
    fn is_model_of(&self, other: &Self) -> bool {
        self.id == other.id && self.descriptor == other.descriptor
    }
}

/// Whether udev has an entry for each event node of the input device at `input`, one at least, and
/// marks none as a keyboard or a mouse.
fn unmarked(input: &Path, udev: &Path) -> bool {
    let Ok(names) = names(input) else {
        return false;
    };
    let mut events = names
        .iter()
        .filter(|name| numbered("event", name))
        .peekable();
    events.peek().is_some()
        && events.all(|event| {
            Number::read(&input.join(event).join("dev"))
                .and_then(|number| number.entry(udev).ok())
                .is_some_and(|entry| !keyboard_or_mouse(&entry))
        })
}

/// Whether `id` has the kernel's form, `0003:0000054C:00000CE6`.
fn is_id(id: &str) -> bool {
    id.split(':').map(str::len).eq([4, 8, 8])
        && id
            .bytes()
            .all(|byte| byte == b':' || byte.is_ascii_hexdigit())
}

/// The Generic Desktop usages of a mouse, a keyboard and a keypad, and the page of the keys
/// themselves (HID Usage Tables 1.5, sections 4 and 10), each with its page in the upper half.
const TYPING_AND_POINTING: [(u32, u32); 3] = [
    (0x0001_0002, 0x0001_0002),
    (0x0001_0006, 0x0001_0007),
    (0x0007_0000, 0x0007_FFFF),
];
const KEYS_PAGE: u32 = 0x07;

/// Whether a report descriptor names a mouse, a keyboard, a keypad or a key. One that cannot be
/// read to its end counts as if it did.
fn types_or_points(descriptor: &[u8]) -> bool {
    read_usages(descriptor).unwrap_or(true)
}

/// A usage as an item gives it: a short one belongs to the page in force at the next main item.
#[derive(Clone, Copy, Default)]
struct Usage {
    value: u32,
    whole: bool,
}

impl Usage {
    fn on(self, page: u32) -> u32 {
        if self.whole {
            self.value
        } else {
            (page << 16) | self.value
        }
    }
}

/// [`types_or_points`], or `None` for a descriptor of another form than the HID specification's
/// (1.11, section 6.2.2) or without a collection.
fn read_usages(descriptor: &[u8]) -> Option<bool> {
    let mut page = 0;
    let mut pages = Vec::new();
    let mut usages: Vec<(Usage, Usage)> = Vec::new();
    let mut minimum = Usage::default();
    let mut depth = 0_usize;
    let mut collections = false;
    let mut found = false;
    let mut rest = descriptor;
    while let Some((&prefix, after)) = rest.split_first() {
        let size = match prefix & 0x03 {
            3 => 4,
            size => usize::from(size),
        };
        let (data, after) = after.split_at_checked(size)?;
        rest = after;
        let value = data
            .iter()
            .rev()
            .fold(0, |value, &byte| (value << 8) | u32::from(byte));
        let usage = Usage {
            value,
            whole: size == 4,
        };
        match prefix & 0xFC {
            // The global items of the usage page, and the stack it is kept on.
            0x04 => {
                page = u16::try_from(value).ok()?.into();
                found |= page == KEYS_PAGE;
            }
            0xA4 => pages.push(page),
            0xB4 => page = pages.pop()?,
            // The local items: a usage, or the first and the last of a row of them.
            0x08 => usages.push((usage, usage)),
            0x18 => minimum = usage,
            0x28 => usages.push((minimum, usage)),
            // A long item, which the kernel refuses too.
            0xFC => return None,
            // The main items, which use up the local ones.
            main if main & 0x0C == 0 => {
                for (first, last) in mem::take(&mut usages) {
                    let (first, last) = (first.on(page), last.on(page));
                    if first > last {
                        return None;
                    }
                    found |= TYPING_AND_POINTING
                        .iter()
                        .any(|&(from, to)| first <= to && from <= last);
                }
                minimum = Usage::default();
                match main {
                    0xA0 => {
                        depth += 1;
                        collections = true;
                    }
                    0xC0 => depth = depth.checked_sub(1)?,
                    _ => {}
                }
            }
            _ => {}
        }
    }
    (depth == 0 && collections).then_some(found)
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::types_or_points;

    /// The start of a DualSense's descriptor: a Game Pad collection with sticks and buttons, then
    /// reports of the maker's own page.
    const GAMEPAD: [u8; 41] = [
        0x05, 0x01, 0x09, 0x05, 0xA1, 0x01, 0x85, 0x01, 0x09, 0x30, 0x09, 0x31, 0x15, 0x00, 0x26,
        0xFF, 0x00, 0x75, 0x08, 0x95, 0x02, 0x81, 0x02, 0x05, 0x09, 0x19, 0x01, 0x29, 0x0F, 0x81,
        0x02, 0x06, 0x00, 0xFF, 0x09, 0x21, 0x95, 0x2F, 0x91, 0x02, 0xC0,
    ];
    /// The collection of a boot keyboard, HID 1.11 appendix E.6, cut to its keys.
    const KEYBOARD: [u8; 23] = [
        0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, 0x25,
        0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02, 0xC0,
    ];

    /// A collection of the Generic Desktop usage `usage` that holds nothing.
    const fn collection(usage: u8) -> [u8; 7] {
        [0x05, 0x01, 0x09, usage, 0xA1, 0x01, 0xC0]
    }

    #[test]
    fn a_descriptor_with_a_keyboard_a_keypad_or_a_mouse_is_told_from_a_pads() {
        for (pad, descriptor) in [
            ("a game pad", GAMEPAD.to_vec()),
            ("a joystick", collection(0x04).to_vec()),
            ("a multi-axis controller", collection(0x08).to_vec()),
            (
                "a vendor's page beside the pad",
                [
                    &GAMEPAD[..],
                    &[0x06, 0x01, 0xFF, 0x09, 0x06, 0xA1, 0x01, 0xC0],
                ]
                .concat(),
            ),
            (
                "button 6 of a pad",
                vec![
                    0x05, 0x01, 0x09, 0x05, 0xA1, 0x01, 0x05, 0x09, 0x09, 0x06, 0x81, 0x02, 0xC0,
                ],
            ),
        ] {
            assert!(!types_or_points(&descriptor), "{pad}");
        }
        for (device, descriptor) in [
            ("a boot keyboard", KEYBOARD.to_vec()),
            (
                "a keyboard behind a pad",
                [&GAMEPAD[..], &KEYBOARD].concat(),
            ),
            ("a mouse", collection(0x02).to_vec()),
            ("a keyboard without keys", collection(0x06).to_vec()),
            ("a keypad", collection(0x07).to_vec()),
            // The page and the usage in one item of four bytes.
            (
                "a mouse in a long usage",
                vec![0x0B, 0x02, 0x00, 0x01, 0x00, 0xA1, 0x01, 0xC0],
            ),
            // The page comes after the usage, and counts at the collection.
            (
                "a mouse named before its page",
                vec![0x05, 0x09, 0x09, 0x02, 0x05, 0x01, 0xA1, 0x01, 0xC0],
            ),
            (
                "a row of usages over the keyboard's",
                vec![0x05, 0x01, 0x19, 0x04, 0x29, 0x08, 0xA1, 0x01, 0xC0],
            ),
            (
                "keys inside a pad's collection",
                vec![
                    0x05, 0x01, 0x09, 0x05, 0xA1, 0x01, 0x05, 0x07, 0x19, 0x04, 0x29, 0x1D, 0x81,
                    0x00, 0xC0,
                ],
            ),
            (
                "a mouse on a page put back",
                vec![
                    0x05, 0x01, 0xA4, 0x05, 0x09, 0xB4, 0x09, 0x02, 0xA1, 0x01, 0xC0,
                ],
            ),
        ] {
            assert!(types_or_points(&descriptor), "{device}");
        }
    }

    #[test]
    fn a_descriptor_that_cannot_be_read_to_its_end_counts_as_a_keyboards() {
        for (case, descriptor) in [
            ("empty", Vec::new()),
            ("no collection", vec![0x05, 0x01, 0x09, 0x05]),
            ("cut inside an item", GAMEPAD[..33].to_vec()),
            ("cut inside a collection", GAMEPAD[..40].to_vec()),
            ("an end too many", [&GAMEPAD[..], &[0xC0]].concat()),
            ("a page put back that was never kept", vec![0xB4]),
            (
                "a long item",
                [&GAMEPAD[..], &[0xFE, 0x01, 0x10, 0x00]].concat(),
            ),
            (
                "a row that ends before it starts",
                vec![0x05, 0x09, 0x19, 0x08, 0x29, 0x04, 0xA1, 0x01, 0xC0],
            ),
        ] {
            assert!(types_or_points(&descriptor), "{case}");
        }
    }
}
