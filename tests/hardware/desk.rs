//! A computer in a folder: everything the check reads, with nothing missing until a test takes it
//! away.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};

use sixstar::engine::hardware::{
    Card, Computer, Driver, DriverId, Kind, Maker, Needs, Problem, Report, Sandbox, check,
};
use sixstar::engine::setup;
use tempfile::TempDir;

use crate::compositor::Compositor;

pub(crate) const GIB: u64 = 1 << 30;

const PROGRAMS: [&str; 5] = [
    "pipewire",
    "wireplumber",
    "pipewire-pulse",
    "pactl",
    "pacat",
];

pub(crate) struct Desk {
    folder: TempDir,
    pub(crate) computer: Computer,
    pub(crate) needs: Needs,
    /// A socket that takes the connection and answers nobody, while a test wants one.
    silent: Option<UnixListener>,
}

impl Desk {
    /// Arch Linux with one good card.
    pub(crate) fn new() -> Self {
        let folder = TempDir::with_prefix("desk").unwrap();
        let at = folder.path();
        let computer = Computer {
            root: at.to_owned(),
            launcher: at.join("launcher"),
            wayland_display: Some("wayland-5".into()),
            runtime_folder: Some(at.into()),
            data_folders: None,
        };
        let desk = Self {
            silent: None,
            needs: Needs {
                sandbox: Sandbox::Works,
                data_folder: at.join("not/made/yet"),
                nvidia_shader_cache: setup::nvidia_shader_cache(&at.join("not/made/yet"), None),
                to_download: 0,
                for_shaders: 0,
                cpu_features: &[],
                hdr: false,
            },
            computer,
            folder,
        };
        // The session's socket answers at once with no output, until the test gives it some.
        Compositor::listen(&desk.path().join("wayland-5"), &[]);
        let stand_in = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/hardware/launcher.sh");
        symlink(stand_in, &desk.computer.launcher).unwrap();
        desk.write("etc/os-release", "NAME=\"Arch Linux\"\nID=arch\n");
        desk.write("proc/sys/kernel/osrelease", "7.3.8-arch1-1\n");
        desk.write("usr/lib/modules/7.3.8-arch1-1/pkgbase", "linux\n");
        desk.memory(32 * GIB);
        desk.write("dev/ntsync", "");
        desk.write(
            "usr/share/dbus-1/services/org.freedesktop.portal.Desktop.service",
            "",
        );
        desk.write(
            "usr/share/xdg-desktop-portal/portals/gtk.portal",
            "[portal]\nInterfaces=org.freedesktop.impl.portal.FileChooser;\n",
        );
        // Started for their versions; the others only have to be there.
        for program in PROGRAMS
            .into_iter()
            .filter(|program| *program != "pipewire")
        {
            let file = desk.write(&format!("usr/bin/{program}"), "");
            fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
        }
        desk.program(
            "usr/bin/pipewire",
            "echo pipewire\necho 'Compiled with libpipewire 1.6.12'\necho 'Linked with libpipewire 1.6.12'",
        );
        desk.program("usr/bin/python3", "echo 'Python 3.14.10'");
        desk.plug_in("0000:03:00.0", "0x030000", "0x1002");
        desk.cards(&[card("Good card")]);
        desk
    }

    pub(crate) fn path(&self) -> &Path {
        self.folder.path()
    }

    pub(crate) fn write(&self, path: &str, text: &str) -> PathBuf {
        let path = self.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    pub(crate) fn remove(&self, path: &str) {
        fs::remove_file(self.path().join(path)).unwrap();
    }

    /// Puts a program at `path` that runs `script` in shell.
    pub(crate) fn program(&self, path: &str, script: &str) {
        self.write(&format!("{path}.sh"), &format!("{script}\n"));
        let link = self.path().join(path);
        if fs::symlink_metadata(&link).is_err() {
            let stand_in = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/hardware/program.sh");
            symlink(stand_in, link).unwrap();
        }
    }

    pub(crate) fn memory(&self, bytes: u64) {
        let text = format!(
            "MemTotal:       {} kB\nMemFree:          12 kB\n",
            bytes / 1024
        );
        self.write("proc/meminfo", &text);
    }

    /// The kernel has this many threads online, numbered from 0.
    pub(crate) fn threads(&self, count: u32) {
        self.write(
            "sys/devices/system/cpu/online",
            &format!("0-{}\n", count - 1),
        );
    }

    /// Replaces the session's socket with one that takes the connection and answers nobody.
    pub(crate) fn silent(&mut self) {
        let socket = self.path().join("wayland-5");
        fs::remove_file(&socket).expect("take the answering socket away");
        self.silent = Some(UnixListener::bind(&socket).expect("listen"));
    }

    /// Takes the session's socket away and answers there with one output of each of `modes`.
    pub(crate) fn output(&mut self, modes: &[(i32, i32)]) -> Compositor {
        let socket = self.path().join("wayland-5");
        drop(self.silent.take());
        fs::remove_file(&socket).expect("take the socket away");
        Compositor::listen(&socket, modes)
    }

    /// Puts a device on the PCI bus.
    pub(crate) fn plug_in(&self, address: &str, class: &str, vendor: &str) {
        let device = format!("sys/bus/pci/devices/{address}");
        self.write(&format!("{device}/class"), &format!("{class}\n"));
        self.write(&format!("{device}/vendor"), &format!("{vendor}\n"));
    }

    /// NVIDIA's device nodes, its modules and its kernel mode setting, all in place.
    pub(crate) fn nvidia_hardware(&self) {
        for node in [
            "dev/nvidiactl",
            "dev/nvidia0",
            "dev/nvidia-uvm",
            "dev/nvidia-modeset",
            "dev/dri/renderD128",
        ] {
            self.write(node, "");
        }
        fs::create_dir_all(self.path().join("sys/module/nvidia_uvm")).unwrap();
        self.write("sys/module/nvidia_drm/parameters/modeset", "Y\n");
    }

    /// Says in shell what the drivers do when they are asked.
    pub(crate) fn driver(&self, script: &str) {
        self.write("driver.sh", script);
    }

    pub(crate) fn cards(&self, cards: &[Card]) {
        let json = serde_json::to_string(cards).unwrap();
        self.answer(&format!(r#"{{"Cards":{json}}}"#));
    }

    pub(crate) fn answer(&self, json: &str) {
        self.write("answer", &format!("sixstar-cards {json}\n"));
        self.driver("cat \"${0%/*}/answer\"");
    }

    pub(crate) fn report(&self) -> Report {
        check(&self.computer, &self.needs)
    }

    pub(crate) fn problems(&self) -> Vec<Problem> {
        self.report().problems
    }
}

/// A card that has everything, on a driver that is new enough.
pub(crate) fn card(name: &str) -> Card {
    Card {
        name: name.to_owned(),
        maker: Maker::Amd,
        kind: Kind::Own,
        video_memory: 16 * GIB,
        driver: Driver {
            id: DriverId::Radv,
            name: "radv".to_owned(),
            version: "Mesa 26.3.1".to_owned(),
            number: [26, 3, 1],
        },
        missing: Vec::new(),
        full_ray_tracing: true,
        uuid: Some([1; 16]),
    }
}
