//! Everything the check reads from a Linux system. Another system brings a file like this one, with
//! the same names in it.

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Signal, set_parent_process_death_signal};

use super::cards::{Maker, abandon};
use super::check::{NamespaceRule, PIPEWIRE, PYTHON, SOUND_PROGRAMS, Space, TOOLS};
use super::display;
use crate::engine::list::Size;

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
/// Where the kernel says which of the processor's threads are online, as ranges such as `0-23`.
const CPU_ONLINE: &str = "/sys/devices/system/cpu/online";
/// The name of the running kernel, which its modules lie under.
const KERNEL_RELEASE: &str = "/proc/sys/kernel/osrelease";
const MODULES: &str = "/usr/lib/modules";
/// `1` while AppArmor lets only the programs it names make user namespaces.
const APPARMOR_USERNS: &str = "/proc/sys/kernel/apparmor_restrict_unprivileged_userns";
/// AppArmor's profiles, and the folder of links that keep those of the same names from loading.
const APPARMOR_PROFILES: &str = "/etc/apparmor.d";
const APPARMOR_DISABLED: &str = "/etc/apparmor.d/disable";
/// What a profile attaches to bubblewrap with, and the profile that Ubuntu's own
/// `bwrap-userns-restrict` hands everything bubblewrap starts, which denies a nested bubblewrap
/// its capabilities.
const BUBBLEWRAP: &str = "/usr/bin/bwrap";
const RESTRICTED_BUBBLEWRAP: &str = "unpriv_bwrap";
const LONGEST_PROFILE: u64 = 1 << 20;
/// How long a program gets to say its version; a few milliseconds are usual.
const VERSION_PATIENCE: Duration = Duration::from_secs(1);
const LONGEST_VERSION: u64 = 4096;
/// `Y` while NVIDIA's driver sets the screen's mode itself, which a Wayland window on its card
/// needs.
const NVIDIA_MODESET: &str = "/sys/module/nvidia_drm/parameters/modeset";
/// NVIDIA's own tool that loads its modules and makes their device nodes.
const NVIDIA_MODPROBE: &str = "nvidia-modprobe";
/// How long `nvidia-modprobe` gets before the check goes on without it.
const MODPROBE_PATIENCE: Duration = Duration::from_secs(10);
/// The device nodes of NVIDIA's driver that the game opens, each with the call of
/// [`NVIDIA_MODPROBE`] that makes it, as Steam's container calls it.
const NVIDIA_NODES: [NvidiaNode; 4] = [
    NvidiaNode {
        path: "/dev/nvidiactl",
        call: &["-c=0"],
        module: None,
    },
    NvidiaNode {
        path: "/dev/nvidia0",
        call: &["-c=0"],
        module: None,
    },
    NvidiaNode {
        path: "/dev/nvidia-uvm",
        call: &["-u", "-c=0"],
        // The node alone can outlive its module.
        module: Some("/sys/module/nvidia_uvm"),
    },
    NvidiaNode {
        path: "/dev/nvidia-modeset",
        call: &["-m"],
        module: None,
    },
];
/// The folder of each card's render node, `renderD` and a number.
const RENDER_NODES: &str = "/dev/dri";
const RENDER_NODE: &str = "renderD";
/// What Flatpak puts at the root of each sandbox it makes, and what pressure-vessel, Steam's own
/// container, looks for to know it is in one (`wrap-context.c`). Its `[Application]` part names
/// the app the sandbox is for.
const FLATPAK_INFO: &str = "/.flatpak-info";
const LONGEST_FLATPAK_INFO: u64 = 1 << 20;
/// Flathub's Steam.
const FLATPAK_STEAM: &str = "com.valvesoftware.Steam";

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
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a fact of its own that the check reads once, no state"
)]
pub(super) struct Facts {
    /// The socket of a Wayland session that answers.
    pub(super) wayland: Option<PathBuf>,
    /// Bytes.
    pub(super) memory: Option<u64>,
    /// The processor's threads.
    pub(super) threads: Option<u32>,
    /// The session's largest output, in pixels.
    pub(super) display: Option<Size>,
    pub(super) space: Space,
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
    drivers: Vec<Maker>,
    pub(super) python: Installed,
    pub(super) pipewire: Installed,
    /// PulseAudio's own sound server is installed.
    pub(super) pulseaudio: bool,
    pub(super) namespace_rule: NamespaceRule,
    distribution: Option<Distribution>,
    kernel: Kernel,
    /// The running kernel lists a module of NVIDIA's; `None` when its list cannot be read.
    nvidia_module: Option<bool>,
    /// The Flatpak sandbox this program runs in, where it runs in one.
    pub(super) flatpak: Option<Flatpak>,
}

/// A Flatpak sandbox, as its [`FLATPAK_INFO`] describes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Flatpak {
    /// Its app is Flathub's Steam.
    pub(super) steam: bool,
}

/// A program whose version counts.
#[derive(Debug)]
pub(super) enum Installed {
    Absent,
    /// `None` when it named no version that can be read.
    There(Option<Version>),
}

#[derive(Debug)]
pub(super) struct Version {
    /// In the program's own words.
    pub(super) text: String,
    pub(super) number: [u32; 3],
}

/// A device node of NVIDIA's driver, the arguments of [`NVIDIA_MODPROBE`] that make it, and the
/// folder of its kernel module where that can be missing on its own.
struct NvidiaNode {
    path: &'static str,
    call: &'static [&'static str],
    module: Option<&'static str>,
}

impl NvidiaNode {
    fn is_there(&self, computer: &Computer) -> bool {
        computer.at(self.path).exists()
            && self
                .module
                .is_none_or(|module| computer.at(module).is_dir())
    }
}

/// What the sandbox needs of NVIDIA's driver. Paths are the system's own.
#[derive(Debug)]
pub(super) struct NvidiaDevices {
    pub(super) modeset: bool,
    /// Device nodes still missing after [`NVIDIA_MODPROBE`] was asked to make them.
    pub(super) missing: Vec<PathBuf>,
    /// Device nodes this user may not read and write.
    pub(super) locked: Vec<PathBuf>,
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

/// What decides which Arch package brings NVIDIA's driver to the running kernel.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Kernel {
    /// Arch's two kernels that NVIDIA's driver comes built for.
    Linux,
    LinuxLts,
    /// Any other kernel with its headers, which dkms builds the driver against.
    WithHeaders,
    /// Any other kernel without them, from the package of this name.
    Named(String),
    /// One without headers whose package nobody can read, also one whose modules are gone.
    Unknown,
}

impl Facts {
    pub(super) fn package(&self, thing: Thing) -> Option<&'static str> {
        package(self.distribution?, &self.kernel, thing)
    }

    pub(super) fn driver_package(&self, maker: Maker) -> Option<&'static str> {
        self.package(Thing::Driver(maker))
    }

    /// The package of the headers that [`Self::driver_package`] builds its module against, where
    /// they are missing. Arch names it after the kernel's own package.
    pub(super) fn headers_package(&self, maker: Maker) -> Option<String> {
        match (self.distribution?, maker, &self.kernel) {
            (Distribution::Arch, Maker::Nvidia, Kernel::Named(name)) => {
                Some(format!("{name}-headers"))
            }
            _ => None,
        }
    }

    /// The driver is there and only waits for a restart. Where the check names the package that
    /// brings NVIDIA's module, a restart helps only once the running kernel has one.
    pub(super) fn driver_installed(&self, maker: Maker) -> bool {
        let module_missing = maker == Maker::Nvidia
            && self.distribution == Some(Distribution::Arch)
            && self.nvidia_module == Some(false);
        self.drivers.contains(&maker) && !module_missing
    }
}

pub(super) fn facts(computer: &Computer, data_folder: &Path) -> Facts {
    let modules = running_modules(computer);
    let wayland = wayland(computer);
    let display = wayland.as_deref().and_then(display::size);
    Facts {
        wayland,
        memory: memory(computer),
        threads: threads(computer),
        display,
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
        python: installed(computer, PYTHON, "Python "),
        pipewire: installed(computer, PIPEWIRE, "Linked with libpipewire "),
        pulseaudio: has_program(computer, "pulseaudio"),
        namespace_rule: namespace_rule(computer),
        distribution: distribution(computer),
        kernel: kernel_package(modules.as_deref(), nvidia_dkms(computer)),
        nvidia_module: nvidia_module(modules.as_deref()),
        flatpak: flatpak(computer),
    }
}

/// The Flatpak sandbox this program runs in, known by its [`FLATPAK_INFO`] alone: the program's
/// variables can come from anywhere. A file that cannot be read still shows the sandbox.
fn flatpak(computer: &Computer) -> Option<Flatpak> {
    let info = computer.at(FLATPAK_INFO);
    fs::symlink_metadata(&info).ok()?;
    let text = fs::File::open(&info)
        .and_then(|file| {
            let mut text = String::new();
            file.take(LONGEST_FLATPAK_INFO).read_to_string(&mut text)?;
            Ok(text)
        })
        .unwrap_or_default();
    // Read as GLib reads its key files: a `[part]` line opens a part, and the spaces around `=`
    // do not count.
    let mut part = "";
    let mut app = None;
    for line in text.lines() {
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            part = name;
        } else if part == "Application"
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "name"
        {
            app = Some(value.trim());
        }
    }
    Some(Flatpak {
        steam: app == Some(FLATPAK_STEAM),
    })
}

/// Makes the system end this process together with the one that started it: a driver that hangs
/// would otherwise keep it forever.
pub(super) fn end_with_parent() {
    // Without it a process can stay behind and everything else still works.
    let _ = set_parent_process_death_signal(Some(Signal::KILL));
}

/// Has [`NVIDIA_MODPROBE`] make each missing device node first, outside the sandbox: inside it no
/// program can make one.
pub(super) fn nvidia_devices(computer: &Computer) -> NvidiaDevices {
    let mut calls: Vec<&[&str]> = Vec::new();
    for node in NVIDIA_NODES.iter().filter(|node| !node.is_there(computer)) {
        if !calls.contains(&node.call) {
            calls.push(node.call);
        }
    }
    if !calls.is_empty()
        && let Some(tool) = program(computer, NVIDIA_MODPROBE)
    {
        for call in calls {
            run_briefly(&tool, call);
        }
    }
    let mut missing: Vec<PathBuf> = NVIDIA_NODES
        .iter()
        .filter(|node| !node.is_there(computer))
        .map(|node| PathBuf::from(node.path))
        .collect();
    let rendering = files(&computer.at(RENDER_NODES)).iter().any(|node| {
        node.file_name()
            .is_some_and(|name| name.as_encoded_bytes().starts_with(RENDER_NODE.as_bytes()))
    });
    if !rendering {
        missing.push(Path::new(RENDER_NODES).join(format!("{RENDER_NODE}*")));
    }
    NvidiaDevices {
        modeset: computer.line(NVIDIA_MODESET).as_deref() == Some("Y"),
        missing,
        locked: locked_nodes(computer),
    }
}

/// What it says and how it ends count for nothing: the caller reads again what it was to make.
fn run_briefly(program: &Path, arguments: &[&str]) {
    let Ok(mut child) = Command::new(program)
        .args(arguments)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return;
    };
    let start = Instant::now();
    while start.elapsed() < MODPROBE_PATIENCE {
        match child.try_wait() {
            Ok(None) => thread::sleep(Duration::from_millis(5)),
            Ok(Some(_)) | Err(_) => return,
        }
    }
    abandon(child);
}

/// Those of [`NVIDIA_NODES`] and every card's `/dev/nvidia<number>` that are there and that this
/// user may not read and write.
fn locked_nodes(computer: &Computer) -> Vec<PathBuf> {
    let user = rustix::process::getuid().as_raw();
    // The sandbox's user namespace keeps every group of the user: unmapped there, they still open
    // what they open outside (measured 2026-12-17 through a nested bubblewrap).
    let groups: Vec<u32> = rustix::process::getgroups()
        .unwrap_or_default()
        .into_iter()
        .chain([rustix::process::getgid()])
        .map(rustix::fs::Gid::as_raw)
        .collect();
    let dev = Path::new("/dev");
    files(&computer.at(dev))
        .into_iter()
        .filter_map(|path| {
            let name = path.file_name()?.to_str()?;
            let node = dev.join(name);
            let card = name.strip_prefix("nvidia").is_some_and(|number| {
                !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
            });
            let known = NVIDIA_NODES
                .iter()
                .any(|known| node == Path::new(known.path));
            let file = fs::metadata(&path).ok()?;
            let opens = may_open((user, &groups), file.mode(), (file.uid(), file.gid()));
            ((card || known) && !opens).then_some(node)
        })
        .collect()
}

/// Whether a user of these groups may read and write a file of this mode, owner and group: the
/// owner's bits count for its owner, the group's bits for a member of its group, the others' bits
/// for everyone else.
fn may_open((user, groups): (u32, &[u32]), mode: u32, (owner, owners): (u32, u32)) -> bool {
    let bits = if owner == user {
        mode >> 6
    } else if groups.contains(&owners) {
        mode >> 3
    } else {
        mode
    };
    bits & 0o6 == 0o6
}

/// The bytes the files below `folder` take, links left out; nothing when it is not there.
pub(super) fn size_of(folder: &Path) -> u64 {
    let mut size = 0_u64;
    let mut folders = vec![folder.to_owned()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(found) = entry.metadata() else {
                continue;
            };
            if found.is_dir() {
                folders.push(entry.path());
            } else if found.is_file() {
                size = size.saturating_add(found.len());
            }
        }
    }
    size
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

/// The threads the kernel has online: the numbers in the ranges it names, such as `0-23` or
/// `0-3,8-11`.
fn threads(computer: &Computer) -> Option<u32> {
    let text = fs::read_to_string(computer.at(CPU_ONLINE)).ok()?;
    let online = |range: &str| -> Option<u32> {
        let mut ends = range.trim().split('-');
        let from: u32 = ends.next()?.parse().ok()?;
        // A number alone is one thread.
        let Some(to) = ends.next() else {
            return Some(1);
        };
        if ends.next().is_some() {
            return None;
        }
        to.parse::<u32>().ok()?.checked_sub(from)?.checked_add(1)
    };
    text.split(',').map(online).sum()
}

/// `tools` can be a link to a folder on another drive.
fn space(data_folder: &Path) -> Space {
    let drive = |folder: &Path| {
        folder.ancestors().find_map(|folder| {
            let space = rustix::fs::statvfs(folder).ok()?;
            let device = fs::metadata(folder).ok()?.dev();
            Some((device, space.f_bavail.saturating_mul(space.f_frsize)))
        })
    };
    let rest = drive(data_folder);
    let tools_folder = data_folder.join(TOOLS);
    match (drive(&tools_folder), rest) {
        (Some((tools, downloads)), Some((data, shaders))) if tools != data => Space {
            folder: fs::canonicalize(&tools_folder).unwrap_or(tools_folder),
            downloads: Some(downloads),
            shaders: Some(shaders),
        },
        _ => Space {
            folder: data_folder.to_owned(),
            downloads: rest.map(|(_device, free)| free),
            shaders: None,
        },
    }
}

fn has_program(computer: &Computer, name: &str) -> bool {
    program(computer, name).is_some()
}

fn program(computer: &Computer, name: &str) -> Option<PathBuf> {
    PROGRAM_FOLDERS
        .into_iter()
        .map(|folder| computer.at(folder).join(name))
        .find(|path| {
            fs::metadata(path)
                .is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0)
        })
}

/// Asks the program with `--version`, and reads the version off the line that starts with
/// `prefix`.
fn installed(computer: &Computer, name: &str, prefix: &str) -> Installed {
    let Some(path) = program(computer, name) else {
        return Installed::Absent;
    };
    let text = says(&path).unwrap_or_default();
    Installed::There(
        text.lines()
            .find_map(|line| line.strip_prefix(prefix))
            .and_then(version),
    )
}

/// What `program --version` writes on either output within [`VERSION_PATIENCE`]. Python before
/// 3.4 wrote it on the error output.
fn says(program: &Path) -> Option<String> {
    let (reader, writer) = io::pipe().ok()?;
    let child = Command::new(program)
        .arg("--version")
        // A variable can make it write: PipeWire opens the file in `PIPEWIRE_LOG` before it
        // answers.
        .env_clear()
        .stdin(Stdio::null())
        .stdout(writer.try_clone().ok()?)
        .stderr(writer)
        .spawn()
        .ok()?;
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let read = reader.take(LONGEST_VERSION).read_to_end(&mut bytes);
        // Nobody waits for it any more when the program was too slow.
        drop(sender.send(read.map(|_| bytes)));
    });
    let bytes = receiver.recv_timeout(VERSION_PATIENCE);
    // Also one that has answered: it may linger, and nothing waits for it.
    abandon(child);
    String::from_utf8(bytes.ok()?.ok()?).ok()
}

/// Three numbers as a program writes them, the last one with whatever follows it, such as
/// `3.13.0rc1` or `3.12.3+`.
fn version(text: &str) -> Option<Version> {
    let text = text.split_whitespace().next()?;
    let mut parts = text.split('.');
    let mut number = [0; 3];
    for (slot, last) in number.iter_mut().zip([false, false, true]) {
        let part = parts.next()?;
        let digits = if last {
            let end = part
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(part.len());
            part.get(..end)?
        } else {
            part
        };
        *slot = digits.parse().ok()?;
    }
    parts.next().is_none().then(|| Version {
        text: text.to_owned(),
        number,
    })
}

/// Only Ubuntu's kernel has the setting, and only while AppArmor runs; Ubuntu turns it on from
/// 24.04. A system built on Ubuntu may bring a kernel of its own without it. With the setting
/// turned off, a profile that restricts bubblewrap still refuses the nested one.
fn namespace_rule(computer: &Computer) -> NamespaceRule {
    match computer.line(APPARMOR_USERNS).as_deref() {
        Some("1") => NamespaceRule::AppArmor,
        Some("0") if restricts_bubblewrap(computer) => NamespaceRule::AppArmor,
        _ => NamespaceRule::Kernel,
    }
}

/// An enabled profile attaches to bubblewrap and hands what it starts to the restricted profile,
/// as Ubuntu's packaged `bwrap-userns-restrict` does from 26.04. A profile that only lets
/// bubblewrap make namespaces restricts nothing.
fn restricts_bubblewrap(computer: &Computer) -> bool {
    let disabled = computer.at(APPARMOR_DISABLED);
    files(&computer.at(APPARMOR_PROFILES))
        .into_iter()
        .filter(|profile| {
            profile.is_file()
                && profile
                    .file_name()
                    .is_some_and(|name| fs::symlink_metadata(disabled.join(name)).is_err())
        })
        .any(|profile| {
            let mut text = String::new();
            let read = fs::File::open(&profile)
                .and_then(|file| file.take(LONGEST_PROFILE).read_to_string(&mut text));
            // A comment attaches nothing.
            let rules: Vec<&str> = text
                .lines()
                .map(|line| line.split_once('#').map_or(line, |(rule, _)| rule))
                .collect();
            read.is_ok()
                && rules.iter().any(|rule| rule.contains(BUBBLEWRAP))
                && rules
                    .iter()
                    .any(|rule| rule.contains(RESTRICTED_BUBBLEWRAP))
        })
}

fn kernel(computer: &Computer) -> Option<(u32, u32)> {
    let release = computer.line(KERNEL_RELEASE)?;
    let mut numbers = release.split(|character: char| !character.is_ascii_digit());
    Some((numbers.next()?.parse().ok()?, numbers.next()?.parse().ok()?))
}

/// The folder of the running kernel's modules. An update of its package without a restart has
/// removed it.
fn running_modules(computer: &Computer) -> Option<PathBuf> {
    let release = computer.line(KERNEL_RELEASE)?;
    let mut parts = Path::new(&release).components();
    let (Some(Component::Normal(folder)), None) = (parts.next(), parts.next()) else {
        return None;
    };
    Some(computer.at(MODULES).join(folder))
}

/// Arch's kernel packages write their own name beside the modules, and their headers packages
/// put the headers there: the release alone names no package, and a kernel built by hand writes
/// none. Once dkms builds NVIDIA's module, Arch's two kernels want their headers too: the packages
/// built for them cannot be installed beside it.
fn kernel_package(modules: Option<&Path>, dkms: bool) -> Kernel {
    let Some(modules) = modules else {
        return Kernel::Unknown;
    };
    let name = fs::read_to_string(modules.join("pkgbase"));
    match name.as_deref().map_or("", str::trim_end) {
        "linux" if !dkms => Kernel::Linux,
        "linux-lts" if !dkms => Kernel::LinuxLts,
        // What dkms itself looks for before it builds.
        _ if modules.join("build/include").is_dir() => Kernel::WithHeaders,
        name if is_package_name(name) => Kernel::Named(name.to_owned()),
        _ => Kernel::Unknown,
    }
}

/// The sources that dkms builds NVIDIA's module from are installed.
fn nvidia_dkms(computer: &Computer) -> bool {
    files(&computer.at("/usr/src")).iter().any(|sources| {
        sources
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(|name| name.starts_with("nvidia-"))
            && sources.join("dkms.conf").is_file()
    })
}

/// Arch's rule for the name of a package.
fn is_package_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['-', '.'])
        && name.bytes().all(
            |byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'@' | b'.' | b'_' | b'+' | b'-'),
        )
}

/// Reads the list that loads the kernel's modules, in which each line starts with a module's path
/// and a colon.
fn nvidia_module(modules: Option<&Path>) -> Option<bool> {
    let listed = fs::read_to_string(modules?.join("modules.dep")).ok()?;
    Some(listed.lines().any(|line| {
        let module = line.split_once(':').map_or(line, |(module, _)| module);
        Path::new(module)
            .file_name()
            .and_then(OsStr::to_str)
            .and_then(|name| name.strip_prefix("nvidia.ko"))
            .is_some_and(|packed| ["", ".gz", ".xz", ".zst"].contains(&packed))
    }))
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

/// The names in the distributions' own package indexes, looked up on 2026-12-11, Arch's for NVIDIA
/// on 2026-12-13.
fn package(distribution: Distribution, kernel: &Kernel, thing: Thing) -> Option<&'static str> {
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
        (Thing::Program(PYTHON), Arch) => "python",
        (Thing::Program(PYTHON), _) => "python3",
        (Thing::VulkanLoader, Arch) => "vulkan-icd-loader",
        (Thing::VulkanLoader, Debian | OpenSuse) => "libvulkan1",
        (Thing::VulkanLoader, Fedora) => "vulkan-loader",
        // It brings the portal itself along.
        (Thing::Portal, _) => "xdg-desktop-portal-gtk",
        (Thing::Driver(Maker::Amd), Arch) => "vulkan-radeon",
        (Thing::Driver(Maker::Intel), Arch) => "vulkan-intel",
        // Each brings the kernel module, which `nvidia-utils` alone lacks while it keeps the one of
        // Mesa's driver from loading. Arch builds it for its own two kernels only; for every other
        // kernel it is built on the computer, which needs that kernel's headers.
        (Thing::Driver(Maker::Nvidia), Arch) => match kernel {
            Kernel::Linux => "nvidia-open",
            Kernel::LinuxLts => "nvidia-open-lts",
            Kernel::WithHeaders | Kernel::Named(_) => "nvidia-open-dkms",
            Kernel::Unknown => return None,
        },
        (Thing::Driver(Maker::Amd), OpenSuse) => "libvulkan_radeon",
        (Thing::Driver(Maker::Intel), OpenSuse) => "libvulkan_intel",
        (Thing::Driver(Maker::Amd | Maker::Intel), Debian | Fedora) => "mesa-vulkan-drivers",
        // The other distributions do not carry NVIDIA's driver in their main index, or name it
        // after its version.
        (Thing::Driver(Maker::Nvidia | Maker::Other) | Thing::Program(_), _) => return None,
    };
    Some(name)
}

#[cfg(test)]
mod tests {
    use super::may_open;

    /// A user 1000 whose own group is 1000, also a member of the video group 44 and of no group 45.
    #[test]
    fn only_the_owner_its_groups_or_everyone_open_a_node() {
        let me = (1000, [1000, 44].as_slice());
        let cases = [
            (0o666, (0, 0), true),
            (0o660, (0, 44), true),
            (0o640, (0, 44), false),
            (0o660, (0, 45), false),
            (0o660, (0, 1000), true),
            (0o640, (0, 1000), false),
            (0o600, (1000, 44), true),
            (0o066, (1000, 1000), false),
            (0o664, (0, 45), false),
            (0o662, (0, 45), false),
        ];
        let found: Vec<bool> = cases
            .iter()
            .map(|&(mode, owner, _)| may_open(me, mode, owner))
            .collect();
        let expected: Vec<bool> = cases.iter().map(|&(_, _, opens)| opens).collect();
        assert_eq!(found, expected);
    }
}
