//! Chooses the input nodes of a gamepad that the game may reach.

use std::fs;
use std::path::{Path, PathBuf};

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

/// The event nodes under `dev` that udev marks as a joystick and neither as a keyboard nor as a
/// mouse, each alone: no raw `hidraw` node is ever chosen.
pub fn select(dev: &Path, udev: &Path, sys: &Path) -> Vec<InputNode> {
    let input = dev.join("input");
    let mut nodes = Vec::new();
    for name in super::names(&input).unwrap_or_default() {
        let Some(event) = name.to_str().filter(|name| numbered("event", name)) else {
            continue;
        };
        if !marked_joystick(udev, sys, event) {
            continue;
        }
        let Some(mut node) = chosen(dev, input.join(event)) else {
            continue;
        };
        node.sysfs = virtual_pad(sys, event);
        nodes.push(node);
    }
    nodes
}

/// Whether `name` is `eventN`, with a number of digits after the word.
fn numbered(prefix: &str, name: &str) -> bool {
    name.strip_prefix(prefix).is_some_and(|digits| {
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    })
}

/// Whether the udev database marks the event node as a joystick and neither as a keyboard nor as
/// a mouse. A missing or unreadable device number, entry or database does not mark it.
fn marked_joystick(udev: &Path, sys: &Path, event: &str) -> bool {
    let Ok(number) = fs::read_to_string(sys.join("class/input").join(event).join("dev")) else {
        return false;
    };
    let Some((major, minor)) = number.trim().split_once(':') else {
        return false;
    };
    let (Ok(major), Ok(minor)) = (major.parse::<u32>(), minor.parse::<u32>()) else {
        return false;
    };
    let Ok(entry) = fs::read_to_string(udev.join(format!("c{major}:{minor}"))) else {
        return false;
    };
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
