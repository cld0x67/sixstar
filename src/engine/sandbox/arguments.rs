//! Turns a checked description into bubblewrap's arguments.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Write};
use std::os::fd::{OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use command_fds::{CommandFdExt, FdMapping};

use super::folders::Mount;
use super::{InputNode, PROGRAM_FOLDERS, RawEntry, Sandbox, Sysfs, VirtualPad, names};

/// The host name and the user name inside.
const HOST: &str = "sandbox";
const USER: &str = "player";

/// The links or folders beside `/usr` that programs and their loader are found through.
const PROGRAMS: [&str; 6] = ["bin", "lib", "lib32", "lib64", "libx32", "sbin"];

/// What of `/etc` the graphics drivers, sound, fonts, certificates and names need. The rest tells
/// about the person (`fstab`, `NetworkManager`, `ssh`, what is installed) and can hold passwords;
/// of `pki` and `ssl` only the trust stores come, because keys lie beside them.
const CONFIGURATION: [&str; 40] = [
    "OpenCL",
    "alsa",
    "alternatives",
    "asound.conf",
    "ca-certificates",
    "ca-certificates.conf",
    "crypto-policies",
    "drirc",
    "egl",
    "fonts",
    "gai.conf",
    "glvnd",
    "host.conf",
    "ld.so.cache",
    "ld.so.conf",
    "ld.so.conf.d",
    "libva.conf",
    "locale.alias",
    "locale.conf",
    "localtime",
    "lsb-release",
    "nsswitch.conf",
    "nvidia",
    "openal",
    "os-release",
    "pipewire",
    "pki/ca-trust",
    "pki/tls/cert.pem",
    "pki/tls/certs",
    "pki/tls/openssl.cnf",
    "protocols",
    "pulse",
    "services",
    "ssl/cert.pem",
    "ssl/certs",
    "ssl/openssl.cnf",
    "timezone",
    "vulkan",
    "wireplumber",
    "xdg/vulkan",
];

/// What of `/sys` the graphics drivers and Wine need besides the cards themselves: the processors
/// and memory, and the links that lead from a device node to its card.
const HARDWARE: [&str; 4] = ["bus/pci", "class/drm", "dev/char", "devices/system"];
/// The kernel's modules of NVIDIA's driver, `nvidia` and those named after it, in `/sys/module`:
/// umu's runtime, Steam's container, reads the driver's version there to find its libraries.
const NVIDIA_MODULES: &str = "module";
const NVIDIA: &[u8] = b"nvidia";

/// Set to `0`, lets libudev read a folder below `/sys` that the kernel did not make, which it
/// otherwise refuses (systemd v257 `src/libsystemd/sd-device/sd-device.c` `device_set_syspath`).
const VERIFY_SYSFS: &str = "SYSTEMD_DEVICE_VERIFY_SYSFS";

/// Runs inside the sandbox before the game. It makes `HOME` there, where a link that an earlier
/// game left in its folder leads nowhere, then says so on its standard input, a socket, and waits
/// for the answer. The end of that socket instead of an answer means that the launcher is gone.
const GATE: &str = r#"mkdir -p -- "$HOME" && echo >&0 && read -r go && exec "$@" </dev/null 2>&1"#;

/// The number of the first file that bubblewrap reads: the numbers below it, the standard streams
/// aside, are the program's own, where a POSIX shell takes a descriptor by one digit.
const FIRST_FILE: i32 = 10;

pub(super) fn add(
    command: &mut Command,
    sandbox: &Sandbox,
    wayland: Option<&Path>,
    mounts: &[Mount],
    environment: &BTreeMap<OsString, OsString>,
    descriptors: Vec<(RawFd, OwnedFd)>,
) -> io::Result<()> {
    add_at(
        Path::new("/"),
        command,
        sandbox,
        wayland,
        mounts,
        environment,
        descriptors,
    )
}

/// [`add`] with the computer's system files read under `root`: `/` on the computer, or a test's
/// own folder.
fn add_at(
    root: &Path,
    command: &mut Command,
    sandbox: &Sandbox,
    wayland: Option<&Path>,
    mounts: &[Mount],
    environment: &BTreeMap<OsString, OsString>,
    descriptors: Vec<(RawFd, OwnedFd)>,
) -> io::Result<()> {
    let user = rustix::process::getuid().as_raw();
    let home = sandbox.game.join("home");
    let runtime = PathBuf::from(format!("/run/user/{user}"));
    let mut layout = Layout {
        command,
        files: Vec::new(),
        root,
    };

    layout.command.args(["--new-session", "--hostname", HOST]);
    layout.programs()?;
    layout.configuration(user, &home)?;
    layout.hardware(Path::new("/sys"))?;
    // Nothing may be mounted over a part of `/proc`: the kernel then refuses Proton's container
    // a `/proc` of its own (measured 2026-12-10 on Linux 7.3.8).
    layout.command.args(["--proc", "/proc"]);
    layout.devices(Path::new("/dev"), &sandbox.controllers)?;
    for folder in ["/dev/shm", "/run", "/tmp", "/var/tmp"] {
        layout.command.args(["--tmpfs", folder]);
    }
    // After `/run` is made: NixOS and Guix keep their system there, and their store beside it.
    layout.system_programs();
    layout.command.args(["--perms", "0700", "--dir"]);
    layout.command.arg(&runtime);
    if let Some(wayland) = wayland {
        layout.bind("--ro-bind", wayland, &runtime.join("wayland-0"));
    }
    layout.folders(mounts);
    if sandbox.saves.private.is_some() {
        // Keep the shared mount point visible but empty and read-only. Nothing in the private
        // set is mounted below this writable parent.
        let shared = sandbox.game.join("data");
        layout.command.arg("--tmpfs").arg(&shared);
        layout.command.arg("--remount-ro").arg(shared);
    }
    layout.command.args(["--remount-ro", "/"]);

    layout.command.arg("--clearenv");
    layout.variable("HOME", &home);
    layout.variable("LOGNAME", USER);
    layout.variable("PATH", PROGRAM_FOLDERS.join(":"));
    layout.variable("USER", USER);
    if wayland.is_some() {
        layout.variable("WAYLAND_DISPLAY", "wayland-0");
    }
    if sandbox
        .controllers
        .iter()
        .any(|node| matches!(node.sysfs, Some(Sysfs::Raw(_))))
    {
        layout.variable(VERIFY_SYSFS, "0");
    }
    layout.variable("XDG_RUNTIME_DIR", &runtime);
    for (name, value) in environment {
        layout.variable(name, value);
    }

    layout.command.arg("--chdir").arg(&sandbox.game);
    layout.command.args(["--", "/bin/sh", "-c", GATE, "sh"]);
    layout.command.arg(&sandbox.program);
    layout.command.args(&sandbox.arguments);

    let Layout {
        command, mut files, ..
    } = layout;
    // Below the numbers of the files; a clash is refused below.
    files.extend(
        descriptors
            .into_iter()
            .map(|(child_fd, parent_fd)| FdMapping {
                parent_fd,
                child_fd,
            }),
    );
    command.fd_mappings(files).map_err(io::Error::other)?;
    Ok(())
}

struct Layout<'a> {
    command: &'a mut Command,
    /// What [`Self::file`] wrote, for bubblewrap to read.
    files: Vec<FdMapping>,
    /// Where the computer's system files are read from: `/`, or a test's own root.
    root: &'a Path,
}

impl Layout<'_> {
    fn bind(&mut self, how: &str, from: &Path, to: &Path) {
        self.command.arg(how).arg(from).arg(to);
    }

    fn variable(&mut self, name: impl AsRef<OsStr>, value: impl AsRef<OsStr>) {
        self.command.arg("--setenv").arg(name).arg(value);
    }

    /// The path on this computer a sandbox path names: the same path under `/`, or under a test's
    /// own root.
    fn on_host(&self, path: &Path) -> PathBuf {
        match path.strip_prefix("/") {
            Ok(rest) => self.root.join(rest),
            Err(_) => path.to_path_buf(),
        }
    }

    /// The sandbox path of a path on this computer found under the root.
    fn shown(&self, host: &Path) -> PathBuf {
        Path::new("/").join(host.strip_prefix(self.root).unwrap_or(host))
    }

    /// Shows a path of the host as it is, a link as a link. One that is not there is left out.
    fn same(&mut self, path: &Path) -> io::Result<()> {
        let source = self.on_host(path);
        self.same_host(&source, path)
    }

    /// Shows the host path `source` at `path` as it is, a link as a link.
    fn same_host(&mut self, source: &Path, path: &Path) -> io::Result<()> {
        match fs::symlink_metadata(source) {
            Ok(found) if found.is_symlink() => {
                self.bind("--symlink", &fs::read_link(source)?, path);
                Ok(())
            }
            Ok(_) => {
                self.bind("--ro-bind", source, path);
                Ok(())
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Shows an optional path when it is there and can be looked at: one that cannot be looked at
    /// counts as absent, so another user's folder in its way never stops a start. Answers whether
    /// it was shown.
    fn optional(&mut self, path: &Path) -> bool {
        let source = self.on_host(path);
        match fs::symlink_metadata(&source) {
            Ok(found) if found.is_symlink() => match fs::read_link(&source) {
                Ok(target) => {
                    self.bind("--symlink", &target, path);
                    true
                }
                Err(_) => false,
            },
            Ok(_) => {
                self.bind("--ro-bind", &source, path);
                true
            }
            Err(_) => false,
        }
    }

    /// A file that only the sandbox has. `content` is far below the 64 KiB that a pipe holds, so
    /// writing it does not block.
    fn file(&mut self, path: impl AsRef<OsStr>, content: &[u8]) -> io::Result<()> {
        let (reader, mut writer) = io::pipe()?;
        writer.write_all(content)?;
        let child_fd = FIRST_FILE + i32::try_from(self.files.len()).map_err(io::Error::other)?;
        self.files.push(FdMapping {
            parent_fd: reader.into(),
            child_fd,
        });
        self.command
            .args(["--perms", "0444", "--file", &child_fd.to_string()])
            .arg(path);
        Ok(())
    }

    fn programs(&mut self) -> io::Result<()> {
        self.same(Path::new("/usr"))?;
        for name in PROGRAMS {
            self.same(&Path::new("/").join(name))?;
        }
        Ok(())
    }

    /// Shows where NixOS and Guix keep their system profile and the store its programs run from,
    /// only on a computer whose system runs from one: `/run/current-system` holds that system's
    /// profile. Another computer's store, if it has one, serves no program the sandbox runs.
    fn system_programs(&mut self) {
        if !self.optional(Path::new("/run/current-system")) {
            return;
        }
        for (profile, store) in [
            ("/run/current-system/sw", "/nix/store"),
            ("/run/current-system/profile", "/gnu/store"),
        ] {
            if fs::symlink_metadata(self.on_host(Path::new(profile))).is_ok() {
                self.optional(Path::new(store));
            }
        }
    }

    fn configuration(&mut self, user: u32, home: &Path) -> io::Result<()> {
        for name in CONFIGURATION {
            self.same(&Path::new("/etc").join(name))?;
        }
        let group = rustix::process::getgid().as_raw();
        self.file("/etc/machine-id", b"")?;
        self.file("/etc/hostname", format!("{HOST}\n").as_bytes())?;
        self.file(
            "/etc/hosts",
            format!("127.0.0.1 localhost {HOST}\n::1 localhost\n").as_bytes(),
        )?;
        self.file(
            "/etc/group",
            format!("{USER}:x:{group}:\nnobody:x:65534:\n").as_bytes(),
        )?;
        let mut users = format!("{USER}:x:{user}:{group}::").into_bytes();
        users.extend(passwd_field(home));
        users.extend(b":/bin/sh\nnobody:x:65534:65534::/:/usr/bin/false\n");
        self.file("/etc/passwd", &users)
    }

    fn hardware(&mut self, sys: &Path) -> io::Result<()> {
        for name in HARDWARE {
            self.same(&sys.join(name))?;
        }
        for card in cards(&self.on_host(sys))? {
            let shown = self.shown(&card);
            self.same_host(&card, &shown)?;
        }
        let modules = sys.join(NVIDIA_MODULES);
        for name in names(&self.on_host(&modules))? {
            if name.as_bytes().starts_with(NVIDIA) {
                self.same(&modules.join(name))?;
            }
        }
        Ok(())
    }

    fn devices(&mut self, dev: &Path, controllers: &[InputNode]) -> io::Result<()> {
        self.command.arg("--dev").arg(dev);
        for node in graphics_nodes(&self.on_host(dev))? {
            let shown = self.shown(&node);
            self.bind("--dev-bind", &node, &shown);
        }
        let input = dev.join("input");
        if controllers
            .iter()
            .any(|node| node.inside.starts_with(&input))
        {
            self.command.arg("--dir").arg(&input);
        }
        for node in controllers {
            self.bind("--dev-bind-try", &node.host, &node.inside);
            if let Some(Sysfs::Raw(entry)) = &node.sysfs
                && node.host.exists()
            {
                self.raw_entry(&node.inside, entry)?;
            }
        }
        let virtual_pads: Vec<&VirtualPad> = controllers
            .iter()
            .filter_map(|node| match &node.sysfs {
                Some(Sysfs::Virtual(pad)) if pad.host.is_dir() => Some(pad),
                _ => None,
            })
            .collect();
        if !virtual_pads.is_empty() {
            self.command.args(["--dir", "/sys/class/input"]);
        }
        for pad in virtual_pads {
            self.bind("--ro-bind-try", &pad.host, &pad.inside);
            self.bind("--symlink", &pad.target, &pad.link);
        }
        Ok(())
    }

    /// The entries of a raw HID node under `/sys`, of the sandbox's own making: Wine's `winebus`
    /// asks libudev for the folder `/sys/class/hidraw/<node>` leads to, takes the node from its
    /// `uevent` and the pad's name and ids from the one of the HID device above it (Valve's wine
    /// `proton_11.0` `dlls/winebus.sys/bus_udev.c` `maybe_add_devnode`,
    /// `get_device_subsystem_info`).
    fn raw_entry(&mut self, node: &Path, entry: &RawEntry) -> io::Result<()> {
        let name = node
            .file_name()
            .ok_or_else(|| io::Error::other("a raw HID node without a name"))?;
        let device = Path::new("/sys/devices/virtual/hid").join(name);
        let folder = device.join("hidraw").join(name);

        let mut about = format!("HID_ID={}\nHID_NAME=", entry.id).into_bytes();
        about.extend_from_slice(entry.name.as_bytes());
        about.push(b'\n');
        self.file(device.join("uevent"), &about)?;
        self.bind(
            "--symlink",
            Path::new("/sys/bus/hid"),
            &device.join("subsystem"),
        );

        let mut about = b"DEVNAME=".to_vec();
        about.extend_from_slice(name.as_bytes());
        about.push(b'\n');
        self.file(folder.join("uevent"), &about)?;
        let class = Path::new("/sys/class/hidraw");
        self.bind("--symlink", class, &folder.join("subsystem"));
        self.bind("--symlink", &folder, &class.join(name));
        Ok(())
    }

    fn folders(&mut self, mounts: &[Mount]) {
        for mount in mounts {
            let how = if mount.writable {
                "--bind"
            } else {
                "--ro-bind"
            };
            self.bind(how, &mount.real, &mount.real);
        }
        // The description's spelling of a path that leads through a link. One below another
        // mount is there already.
        let links: BTreeMap<&Path, &Path> = mounts
            .iter()
            .filter(|mount| mount.given != mount.real)
            .map(|mount| (mount.given.as_path(), mount.real.as_path()))
            .collect();
        for (&link, real) in &links {
            let there = mounts.iter().any(|mount| link.starts_with(&mount.real))
                || links
                    .keys()
                    .any(|&other| other != link && link.starts_with(other));
            if !there {
                self.bind("--symlink", real, link);
            }
        }
    }
}

/// The home as a field of `passwd`, where `:` and a line break end it.
fn passwd_field(home: &Path) -> &[u8] {
    let home = home.as_os_str().as_bytes();
    if home.iter().any(|byte| b":\n".contains(byte)) {
        b"/"
    } else {
        home
    }
}

/// The nodes through which programs reach a graphics card, and the driver that Wine's
/// synchronisation uses when the host has it.
fn graphics_nodes(dev: &Path) -> io::Result<Vec<PathBuf>> {
    Ok(names(dev)?
        .into_iter()
        .filter(|name| name == "dri" || name == "ntsync" || name.as_bytes().starts_with(b"nvidia"))
        .map(|name| dev.join(name))
        .collect())
}

/// The folder of each graphics card. `class/drm` has every card that renders, the PCI list also one
/// whose driver keeps out of `class/drm`, as NVIDIA's can.
fn cards(sys: &Path) -> io::Result<BTreeSet<PathBuf>> {
    let class = sys.join("class/drm");
    let rendering = names(&class)?
        .into_iter()
        .filter(|name| name.as_bytes().starts_with(b"renderD"))
        .map(|name| class.join(name).join("device"));
    let devices = sys.join("bus/pci/devices");
    let displays = names(&devices)?
        .into_iter()
        .map(|name| devices.join(name))
        .filter(|device| {
            // PCI's class for display controllers.
            fs::read(device.join("class")).is_ok_and(|class| class.starts_with(b"0x03"))
        });
    Ok(rendering
        .chain(displays)
        .filter_map(|device| fs::canonicalize(device).ok())
        .collect())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn graphics_nodes_are_the_only_ones_taken() {
        let dev = tempfile::tempdir().unwrap();
        for name in [
            "dri",
            "nvidia-caps",
            "nvidia0",
            "nvidia1",
            "nvidiactl",
            "nvidia-uvm",
            "ntsync",
            "hidraw0",
            "input",
            "kmsg",
            "notnvidia0",
            "uinput",
            "video0",
        ] {
            fs::create_dir_all(dev.path().join(name)).unwrap();
        }
        let nodes = graphics_nodes(dev.path()).unwrap();
        let expected = [
            "dri",
            "ntsync",
            "nvidia-caps",
            "nvidia-uvm",
            "nvidia0",
            "nvidia1",
            "nvidiactl",
        ]
        .map(|name| dev.path().join(name));
        assert_eq!(nodes, expected);
        assert_eq!(
            graphics_nodes(&dev.path().join("gone")).unwrap(),
            Vec::<PathBuf>::new()
        );
    }

    #[test]
    fn cards_are_found_with_and_without_a_render_node() {
        let sys = tempfile::tempdir().unwrap();
        let sys = fs::canonicalize(sys.path()).unwrap();
        for (device, class) in [
            ("0000:03:00.0", "0x030000\n"),
            ("0000:04:00.0", "0x030200\n"),
            ("0000:05:00.0", "0x020000\n"),
        ] {
            let folder = sys.join("devices/pci0000:00").join(device);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("class"), class).unwrap();
            fs::create_dir_all(sys.join("bus/pci/devices")).unwrap();
            symlink(&folder, sys.join("bus/pci/devices").join(device)).unwrap();
        }
        let platform = sys.join("devices/platform/gpu");
        fs::create_dir_all(&platform).unwrap();
        for (node, device) in [
            ("renderD128", sys.join("devices/pci0000:00/0000:03:00.0")),
            ("renderD129", platform.clone()),
            ("card2", sys.join("devices/pci0000:00/0000:05:00.0")),
        ] {
            let folder = sys.join("class/drm").join(node);
            fs::create_dir_all(&folder).unwrap();
            symlink(device, folder.join("device")).unwrap();
        }
        let expected = BTreeSet::from([
            sys.join("devices/pci0000:00/0000:03:00.0"),
            sys.join("devices/pci0000:00/0000:04:00.0"),
            platform,
        ]);
        assert_eq!(cards(&sys).unwrap(), expected);
    }

    /// A computer with NVIDIA's card, its modules and its persistence daemon's socket, and devices
    /// and modules of others, in folders of the test's own.
    fn arguments(command: &Command) -> Vec<String> {
        command
            .get_args()
            .map(|argument| argument.to_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn nvidia_gets_its_nodes_and_modules_and_nothing_else() {
        let root = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(root.path()).unwrap();
        for folder in [
            "sys/bus/pci/devices",
            "sys/class/drm",
            "sys/class/net",
            "sys/dev/char",
            "sys/devices/system",
            "sys/module/amdgpu",
            "sys/module/nvidia/parameters",
            "sys/module/nvidia_drm/parameters",
            "sys/module/nvidia_modeset",
            "sys/module/nvidia_uvm",
            "sys/module/snd_hda_intel",
            "dev/dri",
            "dev/input",
            "dev/nvidia-caps",
            "dev/snd",
            "run/nvidia-persistenced",
        ] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        for (file, text) in [
            ("sys/module/nvidia/version", "620.85.02\n"),
            ("sys/module/nvidia_drm/parameters/modeset", "Y\n"),
            ("dev/hidraw0", ""),
            ("dev/kmsg", ""),
            ("dev/ntsync", ""),
            ("dev/nvidia-modeset", ""),
            ("dev/nvidia-uvm", ""),
            ("dev/nvidia-uvm-tools", ""),
            ("dev/nvidia0", ""),
            ("dev/nvidiactl", ""),
            ("dev/uinput", ""),
            ("run/nvidia-persistenced/socket", ""),
        ] {
            fs::write(root.join(file), text).unwrap();
        }
        let mut command = Command::new("bwrap");
        let mut layout = Layout {
            command: &mut command,
            files: Vec::new(),
            root: &root,
        };
        layout.hardware(Path::new("/sys")).unwrap();
        layout.devices(Path::new("/dev"), &[]).unwrap();

        let source = |path: &str| {
            root.join(path.trim_start_matches('/'))
                .to_str()
                .unwrap()
                .to_owned()
        };
        let mut expected = Vec::new();
        for shown in [
            "/sys/bus/pci",
            "/sys/class/drm",
            "/sys/dev/char",
            "/sys/devices/system",
            "/sys/module/nvidia",
            "/sys/module/nvidia_drm",
            "/sys/module/nvidia_modeset",
            "/sys/module/nvidia_uvm",
        ] {
            expected.extend(["--ro-bind".to_owned(), source(shown), shown.to_owned()]);
        }
        expected.extend(["--dev".to_owned(), "/dev".to_owned()]);
        for node in [
            "/dev/dri",
            "/dev/ntsync",
            "/dev/nvidia-caps",
            "/dev/nvidia-modeset",
            "/dev/nvidia-uvm",
            "/dev/nvidia-uvm-tools",
            "/dev/nvidia0",
            "/dev/nvidiactl",
        ] {
            expected.extend(["--dev-bind".to_owned(), source(node), node.to_owned()]);
        }
        assert_eq!(arguments(&command), expected);
    }

    #[test]
    fn nixos_and_guix_program_folders_and_stores_are_shown_inside() {
        let root = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(root.path()).unwrap();
        for folder in [
            "usr",
            "bin",
            "nix/store",
            "gnu/store",
            "run/current-system/sw/bin",
        ] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        let source = |path: &str| {
            root.join(path.trim_start_matches('/'))
                .to_str()
                .unwrap()
                .to_owned()
        };
        let mut command = Command::new("bwrap");
        let mut layout = Layout {
            command: &mut command,
            files: Vec::new(),
            root: &root,
        };
        layout.programs().unwrap();
        layout.system_programs();
        let mut expected = Vec::new();
        for shown in ["/usr", "/bin"] {
            expected.extend(["--ro-bind".to_owned(), source(shown), shown.to_owned()]);
        }
        for shown in ["/run/current-system", "/nix/store"] {
            expected.extend(["--ro-bind".to_owned(), source(shown), shown.to_owned()]);
        }
        assert_eq!(arguments(&command), expected);

        // A Guix system: the profile is under /run/current-system, so /gnu/store is the store
        // shown and the Nix store beside it is not.
        fs::remove_dir_all(root.join("run/current-system/sw")).unwrap();
        fs::create_dir_all(root.join("run/current-system/profile/bin")).unwrap();
        let mut command = Command::new("bwrap");
        let mut layout = Layout {
            command: &mut command,
            files: Vec::new(),
            root: &root,
        };
        layout.programs().unwrap();
        layout.system_programs();
        let mut expected = Vec::new();
        for shown in ["/usr", "/bin"] {
            expected.extend(["--ro-bind".to_owned(), source(shown), shown.to_owned()]);
        }
        for shown in ["/run/current-system", "/gnu/store"] {
            expected.extend(["--ro-bind".to_owned(), source(shown), shown.to_owned()]);
        }
        assert_eq!(arguments(&command), expected);

        // A current-system that is a link stays a link to its store, as NixOS and Guix write it.
        let root = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(root.path()).unwrap();
        fs::create_dir_all(root.join("run")).unwrap();
        fs::create_dir_all(root.join("nix/store/system/sw")).unwrap();
        symlink("../nix/store/system", root.join("run/current-system")).unwrap();
        let mut command = Command::new("bwrap");
        let mut layout = Layout {
            command: &mut command,
            files: Vec::new(),
            root: &root,
        };
        layout.system_programs();
        let mut expected = Vec::new();
        expected
            .extend(["--symlink", "../nix/store/system", "/run/current-system"].map(str::to_owned));
        expected.extend([
            "--ro-bind".to_owned(),
            root.join("nix/store").to_str().unwrap().to_owned(),
            "/nix/store".to_owned(),
        ]);
        assert_eq!(arguments(&command), expected);
    }

    #[test]
    fn an_unreadable_optional_path_counts_as_absent() {
        use std::os::unix::fs::PermissionsExt;
        if rustix::process::geteuid().is_root() {
            eprintln!("skipped: a root user cannot be refused a permission");
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(root.path()).unwrap();
        fs::create_dir_all(root.join("run/current-system/sw/bin")).unwrap();
        fs::create_dir_all(root.join("nix/store")).unwrap();
        // /nix belongs to another user, who does not let this one look into it.
        fs::set_permissions(root.join("nix"), fs::Permissions::from_mode(0o000)).unwrap();
        let mut command = Command::new("bwrap");
        let mut layout = Layout {
            command: &mut command,
            files: Vec::new(),
            root: &root,
        };
        layout.system_programs();
        fs::set_permissions(root.join("nix"), fs::Permissions::from_mode(0o755)).unwrap();
        let mut expected = vec!["--ro-bind".to_owned()];
        expected.push(root.join("run/current-system").to_str().unwrap().to_owned());
        expected.push("/run/current-system".to_owned());
        assert_eq!(arguments(&command), expected);

        // A /run/current-system that cannot be looked at counts as absent too.
        fs::set_permissions(root.join("run"), fs::Permissions::from_mode(0o000)).unwrap();
        let mut command = Command::new("bwrap");
        let mut layout = Layout {
            command: &mut command,
            files: Vec::new(),
            root: &root,
        };
        layout.system_programs();
        fs::set_permissions(root.join("run"), fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(arguments(&command), Vec::<String>::new());
    }

    #[test]
    fn a_stock_computer_gets_the_base_mount_arguments_in_the_same_order() {
        let made = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(made.path()).unwrap();
        for folder in [
            "usr",
            "bin",
            "sbin",
            "etc/alsa",
            "sys/bus/pci/devices",
            "sys/class/drm",
            "sys/dev/char",
            "sys/devices/system",
            "sys/module/nvidia",
            "sys/module/amdgpu",
            "dev/dri",
            "dev/ntsync",
            // Stores of a package manager another computer may have installed: no system runs
            // from them here, so the sandbox shows neither.
            "nix/store",
            "gnu/store",
        ] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        fs::write(root.join("etc/ld.so.cache"), b"").unwrap();
        symlink("usr/lib", root.join("lib")).unwrap();
        let game = root.join("game");
        let sandbox = Sandbox {
            person_home: root.join("home"),
            config: root.join("config"),
            game: game.clone(),
            saves: crate::engine::sandbox::SaveMounts::default(),
            read_only: Vec::new(),
            extra: Vec::new(),
            controllers: Vec::new(),
            wayland: None,
            environment: Vec::new(),
            overrides: crate::engine::list::Overrides::strict(),
            program: PathBuf::from("/bin/true"),
            arguments: vec!["arg".into()],
        };
        let mut command = Command::new("bwrap");
        let environment: BTreeMap<OsString, OsString> = BTreeMap::new();
        add_at(
            &root,
            &mut command,
            &sandbox,
            None,
            &[],
            &environment,
            Vec::new(),
        )
        .unwrap();
        let source = |path: &str| {
            root.join(path.trim_start_matches('/'))
                .to_str()
                .unwrap()
                .to_owned()
        };
        let uid = rustix::process::getuid().as_raw();
        let runtime = format!("/run/user/{uid}");
        let mut expected: Vec<String> = Vec::new();
        // The mounts of an ordinary computer, in the order they were made before NixOS and Guix
        // were added: the programs first, then /etc, sysfs, /proc, /dev and the tmpfs folders.
        expected.extend(["--new-session", "--hostname", HOST].map(str::to_owned));
        for shown in ["/usr", "/bin"] {
            expected.extend(["--ro-bind".to_owned(), source(shown), shown.to_owned()]);
        }
        expected.extend(["--symlink", "usr/lib", "/lib"].map(str::to_owned));
        expected.extend(["--ro-bind".to_owned(), source("/sbin"), "/sbin".to_owned()]);
        for shown in ["/etc/alsa", "/etc/ld.so.cache"] {
            expected.extend(["--ro-bind".to_owned(), source(shown), shown.to_owned()]);
        }
        for (offset, target) in [
            (0, "/etc/machine-id"),
            (1, "/etc/hostname"),
            (2, "/etc/hosts"),
            (3, "/etc/group"),
            (4, "/etc/passwd"),
        ] {
            expected.extend([
                "--perms".to_owned(),
                "0444".to_owned(),
                "--file".to_owned(),
                (FIRST_FILE + offset).to_string(),
                target.to_owned(),
            ]);
        }
        for shown in [
            "/sys/bus/pci",
            "/sys/class/drm",
            "/sys/dev/char",
            "/sys/devices/system",
            "/sys/module/nvidia",
        ] {
            expected.extend(["--ro-bind".to_owned(), source(shown), shown.to_owned()]);
        }
        expected.extend(["--proc", "/proc"].map(str::to_owned));
        expected.extend(["--dev", "/dev"].map(str::to_owned));
        for node in ["/dev/dri", "/dev/ntsync"] {
            expected.extend(["--dev-bind".to_owned(), source(node), node.to_owned()]);
        }
        for folder in ["/dev/shm", "/run", "/tmp", "/var/tmp"] {
            expected.extend(["--tmpfs", folder].map(str::to_owned));
        }
        expected.extend(["--perms", "0700", "--dir"].map(str::to_owned));
        expected.push(runtime.clone());
        expected.extend(["--remount-ro", "/"].map(str::to_owned));
        expected.push("--clearenv".to_owned());
        for (name, value) in [
            ("HOME", game.join("home").to_str().unwrap().to_owned()),
            ("LOGNAME", USER.to_owned()),
            ("PATH", PROGRAM_FOLDERS.join(":")),
            ("USER", USER.to_owned()),
            ("XDG_RUNTIME_DIR", runtime),
        ] {
            expected.extend(["--setenv".to_owned(), name.to_owned(), value]);
        }
        expected.extend(["--chdir".to_owned(), game.to_str().unwrap().to_owned()]);
        expected.extend(["--", "/bin/sh", "-c", GATE, "sh", "/bin/true", "arg"].map(str::to_owned));
        assert_eq!(arguments(&command), expected);
    }

    #[test]
    fn home_that_would_break_the_user_list_is_left_out() {
        let fields = ["/data/game/home", "/a:b/home", "/a\nroot:x:0:0::/:/bin/sh"]
            .map(|home| passwd_field(Path::new(home)));
        assert_eq!(fields, [b"/data/game/home".as_slice(), b"/", b"/"]);
    }
}
