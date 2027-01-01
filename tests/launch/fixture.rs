//! A person's computer in a folder of its own: a home, the launcher's data folder with a finished
//! setup whose umu is a script of the test's own, an original game folder, and a Wayland socket
//! that answers nobody. Nothing here is the person's who runs the tests.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sixstar::engine::find::join::Joined;
use sixstar::engine::hardware::Card;
use sixstar::engine::launch::{self, Desktop, Inputs, Start};
use sixstar::engine::list::Setting;
use sixstar::engine::mods::Tools;
use sixstar::engine::setup::{Host, Ready};
use sixstar::engine::state::{DataFolder, Folders, Settings, StartError, State};
use tempfile::TempDir;

pub(crate) const PROCESSORS: usize = 24;

/// The text of the signed list the program carries, which the ready setup below matches.
pub(crate) const BUILT_IN: &str = include_str!("../../src/engine/list/built-in.json");

/// The shell variables `env | sort` adds in a stand-in game's log, which the game's own
/// environment does not hold.
const SHELLS_OWN: [&str; 3] = ["PWD", "SHLVL", "_"];

/// The variables the stand-in game printed with `env | sort`, apart from its shell's.
pub(crate) fn environment(log: &str) -> BTreeMap<String, String> {
    log.lines()
        .filter_map(|line| {
            let (name, value) = line.split_once('=')?;
            let name_like = !name.is_empty()
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
            (name_like && !SHELLS_OWN.contains(&name)).then(|| (name.to_owned(), value.to_owned()))
        })
        .collect()
}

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
            "data/game/cache/larp",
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
            ("data/tools/.setup/larp/1/bin/SDL3.dll", "SDL3 controllers"),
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
            ("disk/Game Folder/MicrosoftGame.Config", "<config/>"),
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
            caches: self.path("data/game/cache/larp"),
            tools: Tools::find(&self.data()).expect("the tools folder"),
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
            build: None,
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

    pub(crate) fn assert_no_start(&self) {
        assert!(!launch::is_running(&self.data()).expect("ask the lock"));
        assert_eq!(self.log_text(), "");
        // The lock files outlive their holders, even when the game exits immediately.
        for name in ["game.lock", "instance.lock", "game/sixstar-start.cmd"] {
            let path = self.data().join(name);
            assert_eq!(
                fs::symlink_metadata(&path).expect_err("no start").kind(),
                std::io::ErrorKind::NotFound,
                "{}",
                path.display()
            );
        }
        let mut logs = fs::read_dir(self.path("data/logs")).expect("read the logs folder");
        assert_eq!(
            logs.next()
                .transpose()
                .expect("read a log entry")
                .map(|entry| entry.path()),
            None
        );
    }

    /// What the latest run log holds: the launcher numbers them one after the other.
    pub(crate) fn latest_log_text(&self) -> String {
        let latest = fs::read_dir(self.path("data/logs"))
            .expect("read the logs folder")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("sixstar-run-"))
            .max()
            .expect("a run log");
        fs::read_to_string(self.path(&format!("data/logs/{latest}"))).unwrap_or_default()
    }

    /// Removes the latest run log, so that the next start gets the same log name again, as a
    /// cleaned-up data folder gives it.
    pub(crate) fn remove_latest_log(&self) {
        let latest = fs::read_dir(self.path("data/logs"))
            .expect("read the logs folder")
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("sixstar-run-"))
            })
            .max()
            .expect("a run log");
        fs::remove_file(latest).expect("remove the run log");
    }

    /// The launcher's two folders for this fixture.
    pub(crate) fn folders(&self) -> Folders {
        Folders {
            config: self.path("home/.config/sixstar"),
            data: self.data(),
        }
    }

    /// Records `settings.data_folder` as used by the same normal-play judgement the launcher
    /// makes: writes `settings` first and releases the claim before returning.
    pub(crate) fn record_used_folder(&self, settings: &Settings) {
        drop(self.judged(settings));
    }

    /// The fixture's data folder claimed as normal play claims it, judged against a stand-in game.
    /// The claim lasts as long as the returned folder.
    pub(crate) fn data_folder(&self) -> DataFolder {
        let mut settings = Settings::default();
        settings.game_folder = Some(self.path("disk/Game Folder"));
        settings.game_exe = Some(self.path("disk/Game Folder/game.exe"));
        self.judged(&settings)
    }

    fn judged(&self, settings: &Settings) -> DataFolder {
        self.write_settings(settings);
        let folders = self.folders();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut state = loop {
            match State::open(folders.clone()) {
                Err(StartError::ConfigInUse { .. } | StartError::DataInUse { .. })
                    if Instant::now() < deadline =>
                {
                    thread::sleep(Duration::from_millis(5));
                }
                other => break other.expect("open the folders"),
            }
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        let data = loop {
            match state.judge() {
                Err(StartError::DataInUse { .. }) if Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(5));
                }
                other => break other.expect("record the chosen folder"),
            }
        };
        drop(state);
        data
    }

    /// Writes the person's settings file for the program to read.
    pub(crate) fn write_settings(&self, settings: &Settings) {
        let folder = self.path("home/.config/sixstar");
        fs::create_dir_all(&folder).expect("make the config folder");
        fs::write(
            folder.join("settings.json"),
            serde_json::to_vec(settings).expect("the settings as JSON"),
        )
        .expect("write the settings");
    }

    /// A file of the fixture's own, its folders made, with its mode.
    fn file_at(&self, path: &str, content: &[u8], mode: u32) {
        let full = self.path(path);
        fs::create_dir_all(full.parent().expect("a parent")).expect("make the folder");
        fs::write(&full, content).expect("write the file");
        fs::set_permissions(&full, fs::Permissions::from_mode(mode)).expect("set the mode");
    }

    /// A path below the fixture's root, as the data folder spells it.
    fn relative(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .expect("below the fixture")
            .to_str()
            .expect("a Unicode path")
            .to_owned()
    }

    /// A version of the signed list's files as a finished fetch leaves it: its record names the
    /// download and no entry, and its files lie where setup finds them.
    pub(crate) fn version(
        &self,
        name: &str,
        version: &str,
        package: &Value,
        kind: &Value,
    ) -> PathBuf {
        let folder = self.path(&format!("data/tools/{name}/{version}"));
        fs::create_dir_all(folder.join("files")).expect("make the version's folder");
        let record = json!({
            "sha256": package["sha256"],
            "kind": kind,
            "entries": [],
        });
        fs::write(
            folder.join("record.json"),
            serde_json::to_vec(&record).expect("the record as JSON"),
        )
        .expect("write the record");
        folder
    }

    /// Fills the data folder as a finished setup leaves it, matching the list the program
    /// carries, with umu a shell script `body`: `--play` and `bench` find it ready and download
    /// nothing.
    pub(crate) fn set_up(&self, body: &str) {
        let list: Value = serde_json::from_str(BUILT_IN).expect("the program's list");
        let text = |value: &Value| value.as_str().expect("a string").to_owned();
        // larp
        let larp = list["larp"]
            .as_array()
            .expect("larps")
            .iter()
            .find(|larp| larp["system"] == "linux")
            .expect("a larp for Linux");
        let larp_version = text(&larp["version"]);
        let larp = self.version("larp", &larp_version, &larp["file"], &json!("Zip"));
        let larp_rel = self.relative(&larp);
        self.file_at(&format!("{larp_rel}/files/bin/larp.exe"), b"MZ", 0o644);
        // sdl3
        let sdl3_version = text(&list["sdl3"]["version"]);
        let sdl3 = self.version(
            "sdl3",
            &sdl3_version,
            &list["sdl3"]["files"][0],
            &json!("Zip"),
        );
        let sdl3_rel = self.relative(&sdl3);
        self.file_at(&format!("{sdl3_rel}/files/SDL3.dll"), b"MZ", 0o644);
        // umu and its runtime
        let umu_version = text(&list["umu"]["version"]);
        let umu = self.version("umu", &umu_version, &list["umu"]["files"][0], &json!("Tar"));
        let umu_rel = self.relative(&umu);
        self.file_at(
            &format!("{umu_rel}/files/umu/umu-run"),
            format!("#!/bin/sh\n{body}\n").as_bytes(),
            0o755,
        );
        let runtime = self.version(
            "runtime",
            &umu_version,
            &list["umu"]["files"][1],
            &json!("TarXz"),
        );
        let runtime_rel = self.relative(&runtime);
        self.file_at(
            &format!("{runtime_rel}/files/SteamLinuxRuntime_4/_v2-entry-point"),
            b"#!/bin/sh\nexit 0\n",
            0o755,
        );
        // proton
        let proton_version = text(&list["proton"]["version"]);
        let proton = self.version(
            "proton",
            &proton_version,
            &list["proton"]["files"][0],
            &json!("TarGz"),
        );
        let proton_files = proton.join("files");
        let proton_rel = self.relative(&proton_files);
        self.file_at(
            &format!("{proton_rel}/proton"),
            b"#!/bin/sh\nexit 0\n",
            0o755,
        );
        self.file_at(
            &format!("{proton_rel}/toolmanifest.vdf"),
            b"\"manifest\"\n{\n  \"require_tool_appid\" \"4183110\"\n}\n",
            0o644,
        );
        // Microsoft's shader compiler, taken out of the cabinet the list names
        let compiler_version = text(&list["d3dcompiler"]["version"]);
        let compiler = self.version(
            "d3dcompiler",
            &compiler_version,
            &list["d3dcompiler"]["files"][0],
            &json!({
                "CabinetMember": {
                    "member": "fil3585cb2ea5db13cc0838f8d06b5c9679",
                    "name": "d3dcompiler_47.dll",
                    "size": 4_753_904,
                    "sha256": "3e56c1a0867aa04cbca948b3664fcac5d51275865cd044a45a3fd6ce636ee914",
                }
            }),
        );
        let compiler_rel = self.relative(&compiler.join("files"));
        self.file_at(
            &format!("{compiler_rel}/d3dcompiler_47.dll"),
            b"the compiler's bytes of a test",
            0o644,
        );
        // the prefix, finished, with larp's two settings
        let prefix = self.path("data/game/prefix");
        fs::create_dir_all(prefix.join("pfx/drive_c/windows/system32")).expect("make the prefix");
        fs::write(
            prefix.join(".sixstar-made"),
            proton_files.as_os_str().as_bytes(),
        )
        .expect("mark the prefix");
        fs::write(
            prefix.join("pfx/user.reg"),
            "WINE REGISTRY Version 2\n\n\
             [Software\\\\Wine\\\\AppDefaults\\\\larp.exe] 1797178870\n\
             \"Version\"=\"win11\"\n\n\
             [Software\\\\Wine\\\\DllOverrides] 1797178870\n\
             \"d3dcompiler_47\"=\"native\"\n",
        )
        .expect("write the registry");
        // the joined folder is made anew by the start, from the picked game folder
        if let Err(error) = fs::remove_dir_all(self.path("data/game/joined"))
            && error.kind() != std::io::ErrorKind::NotFound
        {
            panic!("clear the joined folder: {error}");
        }
    }
}

/// The settings of a person who picked the fixture's game folder and exe, with the sandbox off so
/// no Wayland session is needed.
pub(crate) fn sandbox_off_settings(fixture: &Fixture) -> Settings {
    let mut settings = Settings::default();
    settings.game_folder = Some(fixture.path("disk/Game Folder"));
    settings.game_exe = Some(fixture.path("disk/Game Folder/game.exe"));
    settings.sandbox_off = true;
    settings.sound = false;
    settings
}

/// Every entry below `root`, with whether it is a folder and its size in bytes, so that any
/// change in the tree shows.
pub(crate) fn tree(root: &Path) -> Vec<(PathBuf, bool, u64)> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries {
            let entry = entry.expect("an entry");
            let metadata = fs::symlink_metadata(entry.path()).expect("the entry's metadata");
            if metadata.is_dir() {
                folders.push(entry.path());
            }
            let size = if metadata.is_dir() { 0 } else { metadata.len() };
            found.push((entry.path(), metadata.is_dir(), size));
        }
    }
    found.sort();
    found
}

/// Copies every entry of `from` into `to`, keeping file modes.
pub(crate) fn copy_into(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("make the copy's folder");
    for entry in fs::read_dir(from).expect("read the source folder") {
        let entry = entry.expect("an entry");
        let kind = entry.file_type().expect("the entry's kind");
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_into(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("copy a file");
            let mode = fs::metadata(entry.path())
                .expect("the source's mode")
                .permissions();
            fs::set_permissions(&target, mode).expect("keep the mode");
        }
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
