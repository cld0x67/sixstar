//! A person's computer in a folder of its own: a home, the launcher's data folder with a finished
//! setup whose umu is a script of the test's own, an original game folder, and a Wayland socket
//! that answers nobody. Nothing here is the person's who runs the tests.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use sixstar::engine::find::join::Joined;
use sixstar::engine::hardware::Card;
use sixstar::engine::launch::{self, Desktop, Inputs, Start};
use sixstar::engine::list::Setting;
use sixstar::engine::setup::{Host, Ready};
use sixstar::engine::state::Settings;
use tempfile::TempDir;

pub(crate) const PROCESSORS: usize = 24;

#[derive(Debug)]
pub(crate) struct Fixture {
    pub(crate) root: PathBuf,
    _folder: Option<TempDir>,
}

impl Fixture {
    pub(crate) fn new() -> Self {
        let folder = tempfile::Builder::new()
            .prefix("person-")
            .tempdir()
            .expect("make a folder for the test");
        let root = fs::canonicalize(folder.path()).expect("the folder exists");
        let fixture = Self {
            root,
            _folder: Some(folder),
        };
        for folder in [
            "home/.config/sixstar",
            "home/Documents",
            "data/game/prefix",
            "data/game/data",
            "data/game/cache",
            "data/game/umu",
            "data/game/joined",
            "data/logs",
            "data/tools/.setup/larp/1/bin/shader-replace",
            "data/tools/.setup/larp/1/bin/fsr",
            "data/tools/proton/P/files/lib/wine/x86_64-windows",
            "data/tools/umu/1",
            "disk/Game Folder",
            "run",
        ] {
            fs::create_dir_all(fixture.path(folder)).expect("make a folder");
        }
        for (file, content) in [
            ("home/Documents/letter", "private"),
            ("data/tools/.setup/larp/1/bin/larp.exe", "MZ"),
            (
                "data/tools/.setup/larp/1/bin/fsr/amd_fidelityfx_loader_dx12.dll",
                "MZ",
            ),
            (
                "data/tools/proton/P/proton",
                "if 'PROTON_FSR4_UPGRADE' in env:",
            ),
            (
                "data/tools/proton/P/files/lib/wine/x86_64-windows/amdxc64.dll",
                "MZ UpdateFfxApiProviderEx",
            ),
            ("disk/Game Folder/game.exe", "MZ"),
            ("data/game/joined/game.exe", "MZ"),
        ] {
            fs::write(fixture.path(file), content).expect("write a file");
        }
        fixture.umu("exit 0");
        // A compositor that hangs up on everyone: the stand-in opens no window.
        let wayland = UnixListener::bind(fixture.path("run/wayland-0")).expect("listen");
        thread::spawn(move || while wayland.accept().is_ok() {});
        fixture
    }

    /// The fixture another process of the test made, which that process removes.
    pub(crate) fn at(root: PathBuf) -> Self {
        Self {
            root,
            _folder: None,
        }
    }

    pub(crate) fn path(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }

    pub(crate) fn data(&self) -> PathBuf {
        self.path("data")
    }

    /// Makes umu a shell script with `body`. Its output goes to the run log, as umu's does.
    pub(crate) fn umu(&self, body: &str) {
        let umu = self.path("data/tools/umu/1/umu-run");
        fs::write(&umu, format!("#!/bin/sh\n{body}\n")).expect("write umu");
        fs::set_permissions(&umu, fs::Permissions::from_mode(0o755)).expect("make umu a program");
    }

    pub(crate) fn ready(&self) -> Ready {
        Ready {
            game: self.path("data/game"),
            read_only: vec![self.path("data/tools")],
            larp_exe: self.path("data/tools/.setup/larp/1/bin/larp.exe"),
            proton: self.path("data/tools/proton/P"),
            umu_run: self.path("data/tools/umu/1/umu-run"),
            umu_folders: self.path("data/game/umu"),
            prefix: self.path("data/game/prefix"),
            saves: self.path("data/game/data"),
            caches: self.path("data/game/cache"),
        }
    }

    pub(crate) fn joined(&self) -> Joined {
        Joined {
            folder: self.path("data/game/joined"),
            exe: self.path("data/game/joined/game.exe"),
            read_only: vec![self.path("disk/Game Folder")],
            kept: Vec::new(),
        }
    }

    pub(crate) fn log(&self) -> PathBuf {
        self.path("data/logs/sixstar-run-000001.log")
    }

    pub(crate) fn wayland(&self) -> PathBuf {
        self.path("run/wayland-0")
    }

    /// What the launcher makes of these values, with this fixture's paths.
    pub(crate) fn plan(
        &self,
        settings: &Settings,
        card: Option<&Card>,
        preset: &[Setting],
    ) -> Result<Start, launch::PlanError> {
        let ready = self.ready();
        let joined = self.joined();
        self.plan_with(settings, card, preset, &ready, &joined, PROCESSORS)
    }

    pub(crate) fn plan_with(
        &self,
        settings: &Settings,
        card: Option<&Card>,
        preset: &[Setting],
        ready: &Ready,
        joined: &Joined,
        processors: usize,
    ) -> Result<Start, launch::PlanError> {
        let log = self.log();
        let wayland = self.wayland();
        launch::plan(&Inputs {
            settings,
            card,
            preset,
            ready,
            game: joined,
            data_folder: &self.data(),
            log: &log,
            wayland: Some(&wayland),
            processors,
        })
    }

    /// A start with the sandbox and its sound off, as the person would rarely set it but a test
    /// needs: nothing plays on the computer that runs the tests.
    pub(crate) fn silent(&self) -> Start {
        let mut settings = Settings::default();
        settings.sound = false;
        self.plan(&settings, None, &[]).expect("a start")
    }

    pub(crate) fn desktop(&self) -> Desktop {
        Desktop {
            host: Host {
                person_home: self.path("home"),
                config: self.path("home/.config/sixstar"),
            },
            environment: BTreeMap::from([
                (OsString::from("HOME"), self.path("home").into_os_string()),
                (OsString::from("PATH"), OsString::from("/usr/bin:/bin")),
            ]),
            session_bus: None,
        }
    }

    pub(crate) fn log_text(&self) -> String {
        fs::read_to_string(self.log()).unwrap_or_default()
    }
}

/// The path as Wine shows it on drive `Z:`, spelled here and not by the launcher.
pub(crate) fn win(path: &Path) -> String {
    format!(
        "Z:{}",
        path.to_str().expect("a Unicode path").replace('/', "\\")
    )
}

/// Long enough for a busy machine, short enough to fail instead of hanging.
pub(crate) fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < deadline, "never: {what}");
        thread::sleep(Duration::from_millis(5));
    }
}
