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

use super::controllers::{
    Devices, InputNode, Number, Sysfs, gamepad_alone, keyboard_or_mouse, numbered,
};
use super::input_id::{self, invalid};
use super::names;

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

/// What a HID device is to a game that may read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Verdict {
    Gamepad,
    /// It types or points.
    TypesOrPoints,
    /// Nothing shows it to be a gamepad so far, or something of it cannot be read.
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
    if hid.folder != folder || hid.judge(udev, &[]) != Verdict::Gamepad {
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

    /// What the device is now: the one rule for the choice before Play and for the watch after it.
    /// `passed` are the devices of the raw nodes the game was given.
    ///
    /// Its reports show a gamepad, or one of its input devices does by udev's mark or, until udev
    /// has taken it, by the kernel's description. The reports count on their own because some
    /// drivers ask a pad several things between its raw node and its input devices, over Bluetooth
    /// too (linux 7.3 `drivers/hid/hid-playstation.c` `ps_probe`). One sign of a keyboard or a mouse
    /// outweighs all of these, and an input device that could be one waits for udev's word.
    pub(super) fn judge(&self, udev: &Path, passed: &[RawPad]) -> Verdict {
        if self.is_valves() {
            return Verdict::TypesOrPoints;
        }
        let Some(application) = application(&self.descriptor) else {
            return Verdict::TypesOrPoints;
        };
        let Ok(inputs) = self.inputs() else {
            return Verdict::Undecided;
        };
        let mut gamepad = matches!(application, JOYSTICK | GAME_PAD)
            || passed.iter().any(|raw| self.is_model_of(&raw.hid));
        let mut all_known = true;
        for input in inputs {
            let Ok(description) = input_id::describe(&input) else {
                all_known = false;
                continue;
            };
            if description.sort().keyboard_or_mouse() {
                return Verdict::TypesOrPoints;
            }
            let Ok(entries) = own_entries(&input, udev) else {
                all_known = false;
                continue;
            };
            if entries.iter().any(|entry| keyboard_or_mouse(entry)) {
                return Verdict::TypesOrPoints;
            }
            if entries.is_empty() {
                all_known &= !description.writes_or_moves_a_pointer();
                gamepad |= description.vouches_for_a_gamepad();
            } else {
                gamepad |= entries.iter().any(|entry| gamepad_alone(entry));
            }
        }
        if gamepad && all_known {
            Verdict::Gamepad
        } else {
            Verdict::Undecided
        }
    }

    /// Whether Valve made it: the raw node of a Steam Controller or a Steam Deck's own controls
    /// hangs from a second HID device without input devices, and carries the keyboard and the mouse
    /// they also are (linux 7.3 `drivers/hid/hid-steam.c` `steam_create_client_hid`).
    fn is_valves(&self) -> bool {
        self.model()
            .and_then(|model| model.split_once(':'))
            .is_some_and(|(vendor, _)| vendor.eq_ignore_ascii_case(VALVE))
    }

    /// Its maker and product, without the bus: a pad has the same by cable and by Bluetooth.
    fn model(&self) -> Option<&str> {
        Some(self.id.split_once(':')?.1)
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

    /// Whether both are the same model of pad. The interfaces of one USB device share its maker and
    /// product, a keyboard's analog keys beside its gamepad among them, so what the reports are for
    /// must be the same too; the reports themselves differ between cable and Bluetooth.
    fn is_model_of(&self, other: &Self) -> bool {
        self.model() == other.model()
            && application(&self.descriptor) == application(&other.descriptor)
    }
}

/// udev's own entries for the event nodes of the input device at `input`.
fn own_entries(input: &Path, udev: &Path) -> io::Result<Vec<String>> {
    names(input)?
        .iter()
        .filter(|name| numbered("event", name))
        .filter_map(|event| {
            Number::read(&input.join(event).join("dev"))
                .ok_or_else(|| invalid("the event node has no device number"))
                .and_then(|number| number.own_entry(udev, input))
                .transpose()
        })
        .collect()
}

/// Whether `id` has the kernel's form, `0003:0000054C:00000CE6`.
fn is_id(id: &str) -> bool {
    id.split(':').map(str::len).eq([4, 8, 8])
        && id
            .bytes()
            .all(|byte| byte == b':' || byte.is_ascii_hexdigit())
}

/// Valve's maker id, as `HID_ID` spells it.
const VALVE: &str = "000028DE";

/// The Generic Desktop usages of a joystick and a game pad (HID Usage Tables 1.5, section 4), with
/// the page in the upper half.
const JOYSTICK: u32 = 0x0001_0004;
const GAME_PAD: u32 = 0x0001_0005;

/// The Generic Desktop usages of a mouse, a keyboard and a keypad, and the page of the keys
/// themselves (HID Usage Tables 1.5, sections 4 and 10), each with its page in the upper half.
const TYPING_AND_POINTING: [(u32, u32); 3] = [
    (0x0001_0002, 0x0001_0002),
    (0x0001_0006, 0x0001_0007),
    (0x0007_0000, 0x0007_FFFF),
];
const KEYS_PAGE: u32 = 0x07;
/// The kind of a collection that groups what one use of the device needs.
const APPLICATION: u32 = 0x01;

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

/// What a device's reports are for, by their descriptor: the usage of its first collection, or 0
/// when that is no application's.
///
/// `None` when any part names a mouse, a keyboard, a keypad or a key, and for a descriptor without
/// a collection or of another form than the HID specification's (1.11, section 6.2.2), which could
/// hide one.
fn application(descriptor: &[u8]) -> Option<u32> {
    let mut page = 0;
    let mut pages = Vec::new();
    let mut usages: Vec<(Usage, Usage)> = Vec::new();
    let mut minimum = Usage::default();
    let mut depth = 0_usize;
    let mut application = None;
    let mut types_or_points = false;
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
                types_or_points |= page == KEYS_PAGE;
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
                let usages = mem::take(&mut usages);
                for (first, last) in &usages {
                    let (first, last) = (first.on(page), last.on(page));
                    if first > last {
                        return None;
                    }
                    types_or_points |= TYPING_AND_POINTING
                        .iter()
                        .any(|&(from, to)| first <= to && from <= last);
                }
                minimum = Usage::default();
                match main {
                    0xA0 => {
                        depth += 1;
                        application.get_or_insert_with(|| match usages.first() {
                            Some((usage, _)) if value == APPLICATION => usage.on(page),
                            _ => 0,
                        });
                    }
                    0xC0 => depth = depth.checked_sub(1)?,
                    _ => {}
                }
            }
            _ => {}
        }
    }
    application.filter(|_| depth == 0 && !types_or_points)
}

#[cfg(test)]
mod tests {
    use super::application;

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
        const MAKERS_OWN: [u8; 8] = [0x06, 0x01, 0xFF, 0x09, 0x06, 0xA1, 0x01, 0xC0];
        for (pad, descriptor, usage) in [
            ("a game pad", GAMEPAD.to_vec(), 0x0001_0005),
            ("a joystick", collection(0x04).to_vec(), 0x0001_0004),
            (
                "a multi-axis controller",
                collection(0x08).to_vec(),
                0x0001_0008,
            ),
            (
                "a vendor's page beside the pad",
                [&GAMEPAD[..], &MAKERS_OWN].concat(),
                0x0001_0005,
            ),
            (
                "a vendor's page before the pad",
                [&MAKERS_OWN[..], &GAMEPAD].concat(),
                0xFF01_0006,
            ),
            (
                "button 6 of a pad",
                vec![
                    0x05, 0x01, 0x09, 0x05, 0xA1, 0x01, 0x05, 0x09, 0x09, 0x06, 0x81, 0x02, 0xC0,
                ],
                0x0001_0005,
            ),
        ] {
            assert_eq!(application(&descriptor), Some(usage), "{pad}");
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
            assert_eq!(application(&descriptor), None, "{device}");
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
            assert_eq!(application(&descriptor), None, "{case}");
        }
    }
}
