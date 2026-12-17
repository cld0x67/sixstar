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
use super::{InputNode, Sandbox, SoundServer, VirtualPad, names};

/// The host name and the user name inside.
const HOST: &str = "sandbox";
const USER: &str = "player";

/// Where in the runtime folder the desktop's programs look for the sound server's sockets when the
/// session names no other place: PipeWire's and PulseAudio's.
const PIPEWIRE_SOCKET: &str = "pipewire-0";
const PULSE_SOCKET: &str = "pulse/native";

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
    sound_server: Option<&SoundServer>,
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
    layout.command.args(["--perms", "0700", "--dir"]);
    layout.command.arg(&runtime);
    if let Some(wayland) = wayland {
        layout.bind("--ro-bind", wayland, &runtime.join("wayland-0"));
    }
    if let Some(server) = sound_server {
        layout.sound_server(server, &runtime);
    }
    layout.folders(mounts);
    layout.command.args(["--remount-ro", "/"]);

    layout.command.arg("--clearenv");
    layout.variable("HOME", &home);
    layout.variable("LOGNAME", USER);
    layout.variable("PATH", "/usr/local/bin:/usr/bin:/bin");
    layout.variable("USER", USER);
    if wayland.is_some() {
        layout.variable("WAYLAND_DISPLAY", "wayland-0");
    }
    layout.variable("XDG_RUNTIME_DIR", &runtime);
    for (name, value) in environment {
        layout.variable(name, value);
    }

    layout.command.arg("--chdir").arg(&sandbox.game);
    layout.command.args(["--", "/bin/sh", "-c", GATE, "sh"]);
    layout.command.arg(&sandbox.program);
    layout.command.args(&sandbox.arguments);

    let Layout { command, mut files } = layout;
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
}

impl Layout<'_> {
    fn bind(&mut self, how: &str, from: &Path, to: &Path) {
        self.command.arg(how).arg(from).arg(to);
    }

    fn variable(&mut self, name: impl AsRef<OsStr>, value: impl AsRef<OsStr>) {
        self.command.arg("--setenv").arg(name).arg(value);
    }

    /// Shows a path of the host as it is, a link as a link. One that is not there is left out.
    fn same(&mut self, path: &Path) -> io::Result<()> {
        match fs::symlink_metadata(path) {
            Ok(found) if found.is_symlink() => {
                self.bind("--symlink", &fs::read_link(path)?, path);
                Ok(())
            }
            Ok(_) => {
                self.bind("--ro-bind", path, path);
                Ok(())
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// A file that only the sandbox has. `content` is far below the 64 KiB that a pipe holds, so
    /// writing it does not block.
    fn file(&mut self, path: &str, content: &[u8]) -> io::Result<()> {
        let (reader, mut writer) = io::pipe()?;
        writer.write_all(content)?;
        let child_fd = FIRST_FILE + i32::try_from(self.files.len()).map_err(io::Error::other)?;
        self.files.push(FdMapping {
            parent_fd: reader.into(),
            child_fd,
        });
        self.command
            .args(["--perms", "0444", "--file", &child_fd.to_string(), path]);
        Ok(())
    }

    fn programs(&mut self) -> io::Result<()> {
        self.same(Path::new("/usr"))?;
        for name in PROGRAMS {
            self.same(&Path::new("/").join(name))?;
        }
        Ok(())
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
        for card in cards(sys)? {
            self.same(&card)?;
        }
        let modules = sys.join(NVIDIA_MODULES);
        for name in names(&modules)? {
            if name.as_bytes().starts_with(NVIDIA) {
                self.same(&modules.join(name))?;
            }
        }
        Ok(())
    }

    fn devices(&mut self, dev: &Path, controllers: &[InputNode]) -> io::Result<()> {
        self.command.arg("--dev").arg(dev);
        for node in graphics_nodes(dev)? {
            self.bind("--dev-bind", &node, &node);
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
        }
        let virtual_pads: Vec<&VirtualPad> = controllers
            .iter()
            .filter_map(|node| node.sysfs.as_ref())
            .filter(|pad| pad.host.is_dir())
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

    /// Each socket of the desktop's sound server alone, where the desktop's programs look for it in
    /// `runtime`: the folders around them hold the session's other sockets.
    fn sound_server(&mut self, server: &SoundServer, runtime: &Path) {
        if let Some(pipewire) = &server.pipewire {
            self.bind("--ro-bind", pipewire, &runtime.join(PIPEWIRE_SOCKET));
        }
        if let Some(pulse) = &server.pulse {
            self.bind("--ro-bind", pulse, &runtime.join(PULSE_SOCKET));
        }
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
        };
        layout.hardware(&root.join("sys")).unwrap();
        layout.devices(&root.join("dev"), &[]).unwrap();

        let arguments: Vec<String> = command
            .get_args()
            .map(|argument| {
                argument
                    .to_str()
                    .unwrap()
                    .replace(root.to_str().unwrap(), "")
            })
            .collect();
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
            expected.extend(["--ro-bind", shown, shown]);
        }
        expected.extend(["--dev", "/dev"]);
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
            expected.extend(["--dev-bind", node, node]);
        }
        assert_eq!(arguments, expected);
    }

    /// Each socket alone where the desktop's programs look for it in the runtime folder, and
    /// nothing without one.
    #[test]
    fn the_sound_servers_sockets_are_bound_alone_where_programs_look() {
        let pipewire = Path::new("/run/user/7/pipewire-0");
        let pulse = Path::new("/run/user/7/pulse/native");
        let runtime = Path::new("/run/user/1000");
        for (server, expected) in [
            (
                SoundServer {
                    pipewire: Some(pipewire.to_owned()),
                    pulse: Some(pulse.to_owned()),
                },
                vec![
                    "--ro-bind",
                    "/run/user/7/pipewire-0",
                    "/run/user/1000/pipewire-0",
                    "--ro-bind",
                    "/run/user/7/pulse/native",
                    "/run/user/1000/pulse/native",
                ],
            ),
            (
                SoundServer {
                    pipewire: None,
                    pulse: Some(pulse.to_owned()),
                },
                vec![
                    "--ro-bind",
                    "/run/user/7/pulse/native",
                    "/run/user/1000/pulse/native",
                ],
            ),
            (SoundServer::default(), vec![]),
        ] {
            let mut command = Command::new("bwrap");
            let mut layout = Layout {
                command: &mut command,
                files: Vec::new(),
            };
            layout.sound_server(&server, runtime);
            let arguments: Vec<&OsStr> = command.get_args().collect();
            assert_eq!(arguments, expected, "{server:?}");
        }
    }

    #[test]
    fn home_that_would_break_the_user_list_is_left_out() {
        let fields = ["/data/game/home", "/a:b/home", "/a\nroot:x:0:0::/:/bin/sh"]
            .map(|home| passwd_field(Path::new(home)));
        assert_eq!(fields, [b"/data/game/home".as_slice(), b"/", b"/"]);
    }
}
