//! Chooses the input nodes of a gamepad that the game may reach.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::input_id::{self, Description};

/// Where a computer keeps its device nodes, udev's marks for them and the kernel's account of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Devices {
    /// The device nodes, `/dev`.
    pub dev: PathBuf,
    /// udev's data folder, `/run/udev/data`.
    pub udev: PathBuf,
    /// The kernel's account, `/sys`.
    pub sys: PathBuf,
}

impl Devices {
    /// This computer's own.
    #[must_use]
    pub fn host() -> Self {
        Self {
            dev: PathBuf::from("/dev"),
            udev: PathBuf::from("/run/udev/data"),
            sys: PathBuf::from("/sys"),
        }
    }
}

/// Whether one of Steam's pad-hiding lists crosses into the game, which only a start from Steam
/// with Steam Input on sends. Steam's own virtual pad then stays beside the pads it translates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SteamLists {
    Crossing,
    Absent,
}

/// Steam's virtual pad, which it makes for each pad it translates, also for a program it did not
/// start (`ValveSoftware/steam-for-linux#13899`): its vendor and product as the kernel writes them
/// in `<sys>/class/input/<node>/device/id`.
const STEAM_PAD: [(&str, &str); 2] = [("vendor", "28de"), ("product", "11ff")];

/// One input node the game gets: its path on the host and its path inside the sandbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputNode {
    pub host: PathBuf,
    pub inside: PathBuf,
    /// What of `/sys` a virtual pad is found through, shown read-only; `None` for a real pad.
    pub sysfs: Option<VirtualPad>,
}

/// The `/sys` entries of a virtual pad: its input device's folder and the link inside
/// `/sys/class/input` that names the event node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VirtualPad {
    /// The input device's folder on the host.
    pub host: PathBuf,
    /// The same folder inside the sandbox.
    pub inside: PathBuf,
    /// The link inside the sandbox below `/sys/class/input`.
    pub link: PathBuf,
    /// What the host's class link names.
    pub target: PathBuf,
}

/// A chosen pad: its node, its device number and the kernel's description of its device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Pad {
    pub(super) node: InputNode,
    pub(super) number: Number,
    pub(super) description: Option<Description>,
}

/// A character device's number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Number {
    major: u32,
    minor: u32,
}

/// The event nodes under `dev` that udev marks as a joystick and neither as a keyboard nor as a
/// mouse, each alone: no raw `hidraw` node is ever chosen. Without a Steam list crossing, Steam's
/// virtual pad is left out beside any other pad: it doubles a pad that Steam translates for
/// itself, and alone it is the only pad there is.
pub fn select(dev: &Path, udev: &Path, sys: &Path, steam: SteamLists) -> Vec<InputNode> {
    pads(dev, udev, sys, steam)
        .into_iter()
        .map(|pad| pad.node)
        .collect()
}

/// [`select`], with each node's device number and kernel description.
pub(super) fn pads(dev: &Path, udev: &Path, sys: &Path, steam: SteamLists) -> Vec<Pad> {
    let input = dev.join("input");
    // Each pad, and whether it is Steam's virtual pad.
    let mut pads: Vec<(Pad, bool)> = Vec::new();
    for name in super::names(&input).unwrap_or_default() {
        let Some(event) = name.to_str().filter(|name| numbered("event", name)) else {
            continue;
        };
        // A missing or unreadable device number, entry or database does not mark the node.
        let Some(number) = Number::of(sys, OsStr::new(event)) else {
            continue;
        };
        let Ok(entry) = number.entry(udev) else {
            continue;
        };
        if !gamepad_alone(&entry) {
            continue;
        }
        let Some(mut node) = chosen(dev, input.join(event)) else {
            continue;
        };
        node.sysfs = virtual_pad(sys, event);
        let device = sys.join("class/input").join(event).join("device");
        let steams = node.sysfs.is_some() && is_steams(&device);
        let description = input_id::describe(&device).ok();
        let pad = Pad {
            node,
            number,
            description,
        };
        pads.push((pad, steams));
    }
    let another = pads.iter().any(|(_, steams)| !steams);
    pads.into_iter()
        .filter(|(_, steams)| !(*steams && another && steam == SteamLists::Absent))
        .map(|(pad, _)| pad)
        .collect()
}

/// Whether the input device `device` is Steam's virtual pad; ids that cannot be read, or read in
/// another form than the kernel's, say it is not.
fn is_steams(device: &Path) -> bool {
    STEAM_PAD.iter().all(|(file, id)| {
        fs::read_to_string(device.join("id").join(file))
            .is_ok_and(|read| read.strip_suffix('\n') == Some(*id))
    })
}

impl Number {
    /// The number of the input node `name`, as `<sys>/class/input/<name>/dev` gives it.
    pub(super) fn of(sys: &Path, name: &OsStr) -> Option<Self> {
        let number = fs::read_to_string(sys.join("class/input").join(name).join("dev")).ok()?;
        let (major, minor) = number.trim().split_once(':')?;
        Some(Self {
            major: major.parse().ok()?,
            minor: minor.parse().ok()?,
        })
    }

    /// udev's entry for the device with this number.
    pub(super) fn entry(self, udev: &Path) -> io::Result<String> {
        let Self { major, minor } = self;
        fs::read_to_string(udev.join(format!("c{major}:{minor}")))
    }
}

/// Whether `name` is `eventN`, with a number of digits after the word.
fn numbered(prefix: &str, name: &str) -> bool {
    name.strip_prefix(prefix).is_some_and(|digits| {
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    })
}

/// Whether a udev entry marks its device as a joystick and neither as a keyboard nor as a mouse.
pub(super) fn gamepad_alone(entry: &str) -> bool {
    let marked = |property: &str| {
        entry.lines().any(|line| {
            line.strip_prefix("E:")
                .and_then(|line| line.split_once('='))
                .is_some_and(|(key, value)| key == property && value == "1")
        })
    };
    marked("ID_INPUT_JOYSTICK") && !marked("ID_INPUT_KEYBOARD") && !marked("ID_INPUT_MOUSE")
}

/// The `/sys` entries Proton resolves a virtual pad's event node through: its input device's
/// folder and the class link that names the node, for a device under `devices/virtual/input`.
fn virtual_pad(sys: &Path, event: &str) -> Option<VirtualPad> {
    let root = fs::canonicalize(sys).ok()?;
    let class = sys.join("class/input");
    let device = fs::canonicalize(class.join(event).join("device")).ok()?;
    if !device.starts_with(root.join("devices/virtual/input")) {
        return None;
    }
    let link = class.join(event);
    let target = fs::read_link(&link).ok()?;
    if !target.is_relative() || fs::canonicalize(&link).ok()? != device.join(event) {
        return None;
    }
    Some(VirtualPad {
        host: device.clone(),
        inside: Path::new("/sys").join(device.strip_prefix(&root).ok()?),
        link: Path::new("/sys/class/input").join(event),
        target,
    })
}

/// The node as the game sees it: `/dev` joined with its path relative to the given `dev` root.
fn chosen(dev: &Path, host: PathBuf) -> Option<InputNode> {
    let inside = Path::new("/dev").join(host.strip_prefix(dev).ok()?);
    Some(InputNode {
        host,
        inside,
        sysfs: None,
    })
}
