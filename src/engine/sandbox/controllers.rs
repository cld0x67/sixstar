//! Chooses the nodes of the gamepads that the game may reach.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use super::Error;
use super::hid::{self, RawEntry, RawPad};
use super::input_id::{self, Description, invalid};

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

/// Whether the game also gets each pad's own raw HID node, `/dev/hidrawN`, which only a program
/// that speaks the pad's own protocol reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawNodes {
    Passed,
    Withheld,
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
    /// What of `/sys` the node is found through; `None` for a real pad's event node.
    pub sysfs: Option<Sysfs>,
}

/// What the game sees of a node under `/sys`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sysfs {
    /// The host's own entries of a virtual pad's event node, read-only.
    Virtual(VirtualPad),
    /// Entries the sandbox makes itself for a raw HID node.
    Raw(RawEntry),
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

/// What a start gives the game: the event nodes of the pads, then their raw nodes.
#[derive(Debug, Default)]
pub(super) struct Chosen {
    pub(super) pads: Vec<Pad>,
    pub(super) raw: Vec<RawPad>,
}

impl Chosen {
    pub(super) fn nodes(&self) -> impl Iterator<Item = &InputNode> {
        self.pads
            .iter()
            .map(|pad| &pad.node)
            .chain(self.raw.iter().map(|raw| &raw.node))
    }

    /// Keeps `nodes` alone.
    pub(super) fn keep(&mut self, nodes: &[InputNode]) {
        self.pads.retain(|pad| nodes.contains(&pad.node));
        self.raw.retain(|raw| nodes.contains(&raw.node));
    }
}

/// The event nodes of the gamepads of `devices`: udev marks each as a joystick and neither as a
/// keyboard nor as a mouse, or, while it has no entry of that very device, the kernel's description
/// shows a pad that can neither type nor point. Without its data folder udev marks no device.
///
/// Without a Steam list crossing, Steam's virtual pad is left out beside any other pad: it doubles a
/// pad that Steam translates for itself, and alone it is the only pad there is.
///
/// With [`RawNodes::Passed`], the raw node of each pad follows whose HID device is a gamepad alone
/// and which the person may read and write.
pub fn select(devices: &Devices, steam: SteamLists, raw: RawNodes) -> Vec<InputNode> {
    choose(devices, steam, raw).nodes().cloned().collect()
}

/// [`select`], with each node's device number and the kernel's account of its device.
pub(super) fn choose(devices: &Devices, steam: SteamLists, raw: RawNodes) -> Chosen {
    let pads = pads(devices, steam);
    let mut chosen = Chosen {
        pads,
        raw: Vec::new(),
    };
    if raw == RawNodes::Passed {
        for pad in &chosen.pads {
            let beside = pad
                .node
                .host
                .file_name()
                .and_then(|event| hid::beside(devices, event));
            // Two pads on one adapter share its raw node.
            if let Some(raw) = beside
                && !chosen.raw.contains(&raw)
            {
                chosen.raw.push(raw);
            }
        }
    }
    chosen
}

fn pads(devices: &Devices, steam: SteamLists) -> Vec<Pad> {
    let Devices { dev, udev, sys } = devices;
    let input = dev.join("input");
    // Each pad, and whether it is Steam's virtual pad.
    let mut pads: Vec<(Pad, bool)> = Vec::new();
    for name in super::names(&input).unwrap_or_default() {
        if !numbered("event", &name) {
            continue;
        }
        let Some(number) = Number::of(sys, "input", &name) else {
            continue;
        };
        let device = sys.join("class/input").join(&name).join("device");
        let description = input_id::describe(&device).ok();
        let is_pad = match number.own_entry(udev, &device) {
            // udev's hardware database and the person's own rules mark pads that the kernel's
            // description alone does not show as one, and clear devices that it does.
            Ok(Some(entry)) => gamepad_alone(&entry),
            // Plugged in a moment ago.
            Ok(None) => description
                .as_ref()
                .is_some_and(Description::vouches_for_a_gamepad),
            Err(_) => false,
        };
        if !is_pad {
            continue;
        }
        let sysfs = virtual_pad(sys, &name);
        let steams = sysfs.is_some() && is_steams(&device);
        let pad = Pad {
            node: InputNode {
                host: input.join(&name),
                inside: Path::new("/dev/input").join(&name),
                sysfs: sysfs.map(Sysfs::Virtual),
            },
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

/// udev's entry `name`, or `None` when its data folder has none of that name.
fn udev_entry(udev: &Path, name: &str) -> io::Result<Option<String>> {
    match fs::read(udev.join(name)) {
        // A value is any bytes.
        Ok(entry) => Ok(Some(String::from_utf8_lossy(&entry).into_owned())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            // Without the folder nobody says that the entry is still to come.
            fs::metadata(udev)?;
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

/// When udev first saw the device of `entry`, in microseconds since the system started.
fn first_seen(entry: &str) -> Option<u64> {
    entry
        .lines()
        .find_map(|line| line.strip_prefix("I:"))?
        .parse()
        .ok()
}

impl Number {
    /// The number of the node `name`, as `<sys>/class/<class>/<name>/dev` gives it.
    pub(super) fn of(sys: &Path, class: &str, name: &OsStr) -> Option<Self> {
        Self::read(&sys.join("class").join(class).join(name).join("dev"))
    }

    /// The number the kernel's file at `path` holds.
    pub(super) fn read(path: &Path) -> Option<Self> {
        let number = fs::read_to_string(path).ok()?;
        let (major, minor) = number.trim().split_once(':')?;
        Some(Self {
            major: major.parse().ok()?,
            minor: minor.parse().ok()?,
        })
    }

    /// udev's entry for the event node with this number, which hangs from the input device at
    /// `device`; `None` until udev has taken that node: there is no entry yet, or only the one of a
    /// device that left the number.
    ///
    /// udev stamps when it first saw a device. It takes an input device before its event node, and a
    /// device's removal before the next one of the same number (systemd v257
    /// `src/udev/udev-manager.c` `event_is_blocked`), so the entry of a device that left is older
    /// than everything of the one that came after it. The kernel gives each input device a name it
    /// never uses again (linux 7.3 `drivers/input/input.c` `input_allocate_device`), so the entry
    /// under that name is no other's.
    ///
    /// # Errors
    ///
    /// When an entry or udev's folder cannot be read, or nothing tells whose the entry is.
    pub(super) fn own_entry(self, udev: &Path, device: &Path) -> io::Result<Option<String>> {
        let Self { major, minor } = self;
        let Some(entry) = udev_entry(udev, &format!("c{major}:{minor}"))? else {
            return Ok(None);
        };
        let device = fs::canonicalize(device)?;
        let name = device
            .file_name()
            .filter(|name| numbered("input", name))
            .and_then(OsStr::to_str)
            .ok_or_else(|| invalid("the event node hangs from no input device"))?;
        let Some(own) = udev_entry(udev, &format!("+input:{name}"))? else {
            return Ok(None);
        };
        let (device, node) = first_seen(&own)
            .zip(first_seen(&entry))
            .ok_or_else(|| invalid("udev's entry does not say when it first saw the device"))?;
        Ok((device <= node).then_some(entry))
    }
}

/// Whether `name` is the word `prefix` with a number of digits after it.
pub(super) fn numbered(prefix: &str, name: &OsStr) -> bool {
    name.as_encoded_bytes()
        .strip_prefix(prefix.as_bytes())
        .is_some_and(|digits| !digits.is_empty() && digits.iter().all(u8::is_ascii_digit))
}

/// Whether a udev entry marks its device as a joystick and neither as a keyboard nor as a mouse.
pub(super) fn gamepad_alone(entry: &str) -> bool {
    marked(entry, "ID_INPUT_JOYSTICK") && !keyboard_or_mouse(entry)
}

/// Whether a udev entry marks its device as a keyboard or as a mouse.
pub(super) fn keyboard_or_mouse(entry: &str) -> bool {
    marked(entry, "ID_INPUT_KEYBOARD") || marked(entry, "ID_INPUT_MOUSE")
}

fn marked(entry: &str, property: &str) -> bool {
    entry.lines().any(|line| {
        line.strip_prefix("E:")
            .and_then(|line| line.split_once('='))
            .is_some_and(|(key, value)| key == property && value == "1")
    })
}

/// Refuses a node whose paths could show the game anything but that node: its path on the host is a
/// full one, its path inside lies under `/dev`, both name the same node, and what it shows of the
/// host's `/sys` is a virtual input device.
///
/// # Errors
///
/// [`Error::Node`] with the path that is wrong.
pub(super) fn check(nodes: &[InputNode]) -> Result<(), Error> {
    for InputNode {
        host,
        inside,
        sysfs,
    } in nodes
    {
        plain(host, "/")?;
        plain(inside, "/dev")?;
        if host.file_name() != inside.file_name() {
            return Err(Error::Node(inside.clone()));
        }
        if let Some(Sysfs::Virtual(pad)) = sysfs {
            plain(&pad.host, "/")?;
            plain(&pad.inside, "/sys/devices/virtual/input")?;
            plain(&pad.link, "/sys/class/input")?;
            // The same folder, wherever the host's `/sys` lies.
            let folder = pad.inside.strip_prefix("/sys").unwrap_or(&pad.inside);
            if !pad.host.ends_with(folder) {
                return Err(Error::Node(pad.host.clone()));
            }
            if pad.link.file_name() != inside.file_name() {
                return Err(Error::Node(pad.link.clone()));
            }
        }
    }
    Ok(())
}

/// Refuses a path that is not below `folder` or has a `..` part.
fn plain(path: &Path, folder: &str) -> Result<(), Error> {
    let below = path
        .strip_prefix(folder)
        .is_ok_and(|rest| rest != Path::new(""));
    if below && !path.components().any(|part| part == Component::ParentDir) {
        Ok(())
    } else {
        Err(Error::Node(path.to_path_buf()))
    }
}

/// The `/sys` entries Proton resolves a virtual pad's event node through: its input device's
/// folder and the class link that names the node, for a device under `devices/virtual/input`.
fn virtual_pad(sys: &Path, event: &OsStr) -> Option<VirtualPad> {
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
