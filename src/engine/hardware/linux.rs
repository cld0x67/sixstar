//! Everything the check reads from a Linux system. Another system brings a file like this one, with
//! the same names in it.

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use rustix::process::{Signal, set_parent_process_death_signal};

use super::cards::Maker;
use super::check::SOUND_PROGRAMS;

/// The folders the sandbox finds programs in.
const PROGRAM_FOLDERS: [&str; 3] = ["/usr/local/bin", "/usr/bin", "/bin"];
/// Where drivers tell the Vulkan loader about themselves.
const DRIVER_FOLDERS: [&str; 3] = [
    "/usr/share/vulkan/icd.d",
    "/usr/local/share/vulkan/icd.d",
    "/etc/vulkan/icd.d",
];
/// Searched besides what `XDG_DATA_DIRS` names.
const DATA_FOLDERS: &str = "/usr/local/share:/usr/share";
const PORTAL: &str = "dbus-1/services/org.freedesktop.portal.Desktop.service";
const PORTAL_PARTS: &str = "xdg-desktop-portal/portals";
const FILE_CHOOSER: &str = "org.freedesktop.impl.portal.FileChooser";
/// The first kernel with `/dev/ntsync`.
const NTSYNC_KERNEL: (u32, u32) = (6, 14);

/// The computer and the session to look at.
#[derive(Debug, Clone)]
pub struct Computer {
    /// `/`, or a folder laid out like it.
    pub root: PathBuf,
    /// This program, which is started a second time to ask the graphics drivers.
    pub launcher: PathBuf,
    /// `WAYLAND_DISPLAY`
    pub wayland_display: Option<OsString>,
    /// `XDG_RUNTIME_DIR`
    pub runtime_folder: Option<OsString>,
    /// `XDG_DATA_DIRS`
    pub data_folders: Option<OsString>,
}

impl Computer {
    /// The one this program runs on.
    #[must_use]
    pub fn this() -> Self {
        Self {
            root: "/".into(),
            // The running program itself, also after an update has replaced its file.
            launcher: "/proc/self/exe".into(),
            wayland_display: env::var_os("WAYLAND_DISPLAY"),
            runtime_folder: env::var_os("XDG_RUNTIME_DIR"),
            data_folders: env::var_os("XDG_DATA_DIRS"),
        }
    }

    /// Where a full path lies under [`Self::root`].
    fn at(&self, path: impl AsRef<Path>) -> PathBuf {
        let path = path.as_ref();
        self.root.join(path.strip_prefix("/").unwrap_or(path))
    }

    fn line(&self, path: &str) -> Option<String> {
        let text = fs::read_to_string(self.at(path)).ok()?;
        Some(text.trim_end().to_owned())
    }
}

/// What the check has to know about the system. `None` is an amount nobody could read.
#[derive(Debug)]
pub(super) struct Facts {
    /// The socket of a Wayland session that answers.
    pub(super) wayland: Option<PathBuf>,
    /// Bytes.
    pub(super) memory: Option<u64>,
    /// Bytes the person can still write where the data folder lies.
    pub(super) space: Option<u64>,
    /// Those of [`SOUND_PROGRAMS`] that are there.
    pub(super) programs: Vec<&'static str>,
    pub(super) ntsync: bool,
    pub(super) old_kernel: bool,
    /// The desktop can show a window to choose a file in.
    pub(super) portal: bool,
    /// The makers of the graphics cards that are plugged in, of those whose cards can run games.
    pub(super) card_makers: Vec<Maker>,
    /// The makers whose cards have a Vulkan driver installed that can run the game. Mesa's driver for
    /// NVIDIA cards cannot.
    pub(super) drivers: Vec<Maker>,
    distribution: Option<Distribution>,
}

/// A thing that a package can bring.
#[derive(Debug, Clone, Copy)]
pub(super) enum Thing {
    Program(&'static str),
    VulkanLoader,
    Portal,
    Driver(Maker),
}

/// A distribution with its descendants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Distribution {
    Arch,
    Debian,
    Fedora,
    OpenSuse,
}

impl Facts {
    pub(super) fn package(&self, thing: Thing) -> Option<&'static str> {
        package(self.distribution?, thing)
    }

    pub(super) fn driver_package(&self, maker: Maker) -> Option<&'static str> {
        self.package(Thing::Driver(maker))
    }
}

pub(super) fn facts(computer: &Computer, data_folder: &Path) -> Facts {
    Facts {
        wayland: wayland(computer),
        memory: memory(computer),
        space: space(data_folder),
        programs: SOUND_PROGRAMS
            .into_iter()
            .filter(|program| has_program(computer, program))
            .collect(),
        ntsync: computer.at("/dev/ntsync").exists(),
        old_kernel: kernel(computer).is_some_and(|version| version < NTSYNC_KERNEL),
        portal: portal(computer),
        card_makers: card_makers(computer),
        drivers: drivers(computer),
        distribution: distribution(computer),
    }
}

/// Makes the system end this process together with the one that started it: a driver that hangs
/// would otherwise keep it forever.
pub(super) fn end_with_parent() {
    // Without it a process can stay behind and everything else still works.
    let _ = set_parent_process_death_signal(Some(Signal::KILL));
}

fn wayland(computer: &Computer) -> Option<PathBuf> {
    let name = computer.wayland_display.as_deref()?;
    if name.is_empty() {
        return None;
    }
    let folder = computer.runtime_folder.as_deref().unwrap_or_default();
    let socket = Path::new(folder).join(name);
    (socket.is_absolute() && UnixStream::connect(&socket).is_ok()).then_some(socket)
}

fn memory(computer: &Computer) -> Option<u64> {
    let text = fs::read_to_string(computer.at("/proc/meminfo")).ok()?;
    let total = text
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:"))?;
    let kibibytes: u64 = total.trim().strip_suffix("kB")?.trim_end().parse().ok()?;
    kibibytes.checked_mul(1024)
}

fn space(folder: &Path) -> Option<u64> {
    let space = folder
        .ancestors()
        .find_map(|folder| rustix::fs::statvfs(folder).ok())?;
    Some(space.f_bavail.saturating_mul(space.f_frsize))
}

fn has_program(computer: &Computer, name: &str) -> bool {
    PROGRAM_FOLDERS.into_iter().any(|folder| {
        fs::metadata(computer.at(folder).join(name))
            .is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0)
    })
}

fn kernel(computer: &Computer) -> Option<(u32, u32)> {
    let release = computer.line("/proc/sys/kernel/osrelease")?;
    let mut numbers = release.split(|character: char| !character.is_ascii_digit());
    Some((numbers.next()?.parse().ok()?, numbers.next()?.parse().ok()?))
}

/// The portal alone shows nothing: one of its parts for the desktop has to know file windows.
fn portal(computer: &Computer) -> bool {
    let named = computer.data_folders.as_deref().unwrap_or_default();
    let folders: Vec<PathBuf> = env::split_paths(named)
        .chain(env::split_paths(OsStr::new(DATA_FOLDERS)))
        .filter(|folder| folder.is_absolute())
        .map(|folder| computer.at(folder))
        .collect();
    folders.iter().any(|folder| folder.join(PORTAL).is_file())
        && folders
            .iter()
            .flat_map(|folder| files(&folder.join(PORTAL_PARTS)))
            .any(|part| fs::read_to_string(part).is_ok_and(|text| text.contains(FILE_CHOOSER)))
}

fn card_makers(computer: &Computer) -> Vec<Maker> {
    let mut makers = Vec::new();
    for device in files(&computer.at("/sys/bus/pci/devices")) {
        let number = |name: &str| {
            let text = fs::read_to_string(device.join(name)).ok()?;
            u32::from_str_radix(text.trim().strip_prefix("0x")?, 16).ok()
        };
        // Class 3 is everything that draws.
        if number("class").is_none_or(|class| class >> 16 != 3) {
            continue;
        }
        let maker = number("vendor").map_or(Maker::Other, Maker::of_vendor);
        if maker != Maker::Other && !makers.contains(&maker) {
            makers.push(maker);
        }
    }
    // The card of its own before the one that may sit in the processor.
    makers.sort_by_key(|maker| *maker != Maker::Nvidia);
    makers
}

fn drivers(computer: &Computer) -> Vec<Maker> {
    let names: Vec<OsString> = DRIVER_FOLDERS
        .into_iter()
        .flat_map(|folder| files(&computer.at(folder)))
        .filter_map(|file| file.file_name().map(OsStr::to_owned))
        .collect();
    let known = [
        ("radeon", Maker::Amd),
        ("amd", Maker::Amd),
        ("nvidia", Maker::Nvidia),
        ("intel", Maker::Intel),
    ];
    known
        .into_iter()
        .filter(|(word, _)| {
            names
                .iter()
                .any(|name| name.to_string_lossy().starts_with(word))
        })
        .map(|(_, maker)| maker)
        .collect()
}

/// What lies in a folder, in a fixed order; a folder that cannot be read holds nothing.
fn files(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    files.sort_unstable();
    files
}

fn distribution(computer: &Computer) -> Option<Distribution> {
    let text = computer
        .line("/etc/os-release")
        .or_else(|| computer.line("/usr/lib/os-release"))?;
    let value = |name: &str| {
        text.lines()
            .filter_map(|line| line.split_once('='))
            .find(|(known, _)| *known == name)
            .map_or("", |(_, value)| value.trim_matches(['"', '\'']))
    };
    let own = value("ID").split_whitespace();
    own.chain(value("ID_LIKE").split_whitespace())
        .find_map(|id| match id {
            "arch" => Some(Distribution::Arch),
            "debian" | "ubuntu" => Some(Distribution::Debian),
            "fedora" => Some(Distribution::Fedora),
            "suse" | "opensuse" => Some(Distribution::OpenSuse),
            id if id.starts_with("opensuse-") => Some(Distribution::OpenSuse),
            _ => None,
        })
}

/// The names in the distributions' own package indexes, all looked up on 2026-12-11.
fn package(distribution: Distribution, thing: Thing) -> Option<&'static str> {
    use Distribution::{Arch, Debian, Fedora, OpenSuse};
    let name = match (thing, distribution) {
        (Thing::Program("bwrap"), _) => "bubblewrap",
        (Thing::Program("pipewire"), Debian) => "pipewire-bin",
        (Thing::Program("pipewire"), _) => "pipewire",
        (Thing::Program("wireplumber"), _) => "wireplumber",
        (Thing::Program("pipewire-pulse"), Arch | Debian) => "pipewire-pulse",
        (Thing::Program("pipewire-pulse"), Fedora | OpenSuse) => "pipewire-pulseaudio",
        (Thing::Program("pactl" | "pacat"), Arch) => "libpulse",
        (Thing::Program("pactl" | "pacat"), _) => "pulseaudio-utils",
        (Thing::VulkanLoader, Arch) => "vulkan-icd-loader",
        (Thing::VulkanLoader, Debian | OpenSuse) => "libvulkan1",
        (Thing::VulkanLoader, Fedora) => "vulkan-loader",
        // It brings the portal itself along.
        (Thing::Portal, _) => "xdg-desktop-portal-gtk",
        (Thing::Driver(Maker::Amd), Arch) => "vulkan-radeon",
        (Thing::Driver(Maker::Intel), Arch) => "vulkan-intel",
        // `nvidia-utils` alone has no kernel module and keeps the one of Mesa's driver from loading.
        (Thing::Driver(Maker::Nvidia), Arch) => "nvidia-open",
        (Thing::Driver(Maker::Amd), OpenSuse) => "libvulkan_radeon",
        (Thing::Driver(Maker::Intel), OpenSuse) => "libvulkan_intel",
        (Thing::Driver(Maker::Amd | Maker::Intel), Debian | Fedora) => "mesa-vulkan-drivers",
        // The other distributions do not carry NVIDIA's driver in their main index, or name it
        // after its version.
        (Thing::Driver(Maker::Nvidia | Maker::Other) | Thing::Program(_), _) => return None,
    };
    Some(name)
}
