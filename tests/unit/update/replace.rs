//! The launcher replaces its own file: the checks SU-1 to SU-6 of `self-update.md`, the steps of
//! the replacement, the backup's end and Relaunch. The stand-in program is a small script in a
//! folder of the test's own; nothing here starts a real update or touches the test program.

#[cfg(target_os = "linux")]
use std::cell::RefCell;
use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{self, Command, Stdio};
#[cfg(target_os = "linux")]
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::unix::fs::{PermissionsExt, symlink};
#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;
#[cfg(windows)]
use std::sync::{Arc, Mutex};

use aws_lc_rs::digest;
use serde_json::{Value, json};

use super::*;
use crate::engine::fetch::{Cancel, Conduct, FetchError, Sha256};
use crate::engine::list::{CardMaker, Lists};
use crate::engine::state::{DataFolder, Folders, Settings, State};
use crate::engine::update::CleanError;
use crate::engine::update::replace::record;
use crate::engine::update::replace::{Step, hook, take_lock};
#[cfg(target_os = "linux")]
use crate::engine::update::replace::{flush_file, flush_folder};
use crate::engine::update::versions::OWN_VERSION;
use crate::engine::update::{
    Event, Installation, LauncherError, LauncherOffer, RelaunchError, ReplaceError, Replaced,
    RetireError, Running, SwapGate, Unclear, Updates, first_usable_state, relaunch, window_started,
};

const ROOT: &str = "SIXSTAR_UPDATE_ROOT";
const DOOR: &str = "SIXSTAR_UPDATE_DOOR";
const STEP: &str = "SIXSTAR_UPDATE_STEP";
const COPY: &str = "SIXSTAR_UPDATE_COPY";
#[cfg(unix)]
const LAUNCH_ROOT: &str = "SIXSTAR_LAUNCH_ROOT";
#[cfg(unix)]
const LAUNCH_DUMP: &str = "SIXSTAR_LAUNCH_DUMP";

fn sha256(bytes: &[u8]) -> Sha256 {
    let digest: [u8; 32] = digest::digest(&digest::SHA256, bytes)
        .as_ref()
        .try_into()
        .unwrap();
    Sha256::from(digest)
}

fn hex_sha(bytes: &[u8]) -> String {
    digest::digest(&digest::SHA256, bytes)
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(unix)]
fn app_name() -> &'static str {
    "sixstar-0.1.0.AppImage"
}

#[cfg(windows)]
fn app_name() -> &'static str {
    "sixstar-0.1.0.cmd"
}

fn server_name_for(version: &str) -> String {
    #[cfg(unix)]
    {
        format!("sixstar-{version}.AppImage")
    }
    #[cfg(windows)]
    {
        format!("sixstar-{version}-windows.cmd")
    }
}

fn server_name() -> String {
    server_name_for("0.2.0")
}

/// A stand-in launcher script of the test's own that prints `marker` when started.
fn script(marker: &str) -> Vec<u8> {
    #[cfg(unix)]
    {
        format!("#!/bin/sh\necho {marker}\n").into_bytes()
    }
    #[cfg(windows)]
    {
        format!("@echo off\r\necho {marker}\r\n").into_bytes()
    }
}

/// A stand-in of about `size` bytes, for a disk that fills up while it is written.
#[cfg(target_os = "linux")]
fn padded_script(marker: &str, size: usize) -> Vec<u8> {
    let head = "#!/bin/sh\n# ".to_owned();
    let tail = format!("\necho {marker}\n");
    let fill = size.saturating_sub(head.len() + tail.len());
    let mut bytes = head.into_bytes();
    bytes.extend(std::iter::repeat_n(b'x', fill));
    bytes.extend(tail.into_bytes());
    bytes
}

/// Writes a stand-in launcher at `path`, executable on Unix.
fn write_launcher(path: &Path, marker: &str) {
    fs::write(path, script(marker)).unwrap();
    #[cfg(unix)]
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// Runs the stand-in program at `path` and gives what it printed.
fn run_launcher(path: &Path) -> String {
    let output = Command::new(path)
        .output()
        .expect("start the stand-in launcher");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn backup_named(path: &Path, counter: u32) -> OsString {
    let mut name = path.file_name().unwrap().to_os_string();
    name.push(".old");
    if counter > 0 {
        name.push(format!(".{counter}"));
    }
    name
}

fn names_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// A folder for the launcher of the test's own, with config, data and a stand-in game beside it.
struct Place {
    scratch: Scratch,
    config: PathBuf,
    data: PathBuf,
    game: PathBuf,
    app: PathBuf,
    launcher: PathBuf,
}

impl Place {
    fn new(name: &str) -> Self {
        let scratch = Scratch::new(name);
        let root = scratch.path().to_owned();
        let config = root.join("config");
        let data = root.join("data");
        let game = root.join("game");
        let app = root.join("app");
        fs::create_dir_all(&config).unwrap();
        fs::create_dir_all(&app).unwrap();
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join("game.exe"), b"MZ").unwrap();
        let launcher = app.join(app_name());
        write_launcher(&launcher, "old");
        Self {
            scratch,
            config,
            data,
            game,
            app,
            launcher,
        }
    }

    #[cfg(unix)]
    fn folder(&self) -> &Path {
        &self.app
    }

    fn backup_name(&self) -> OsString {
        backup_named(&self.launcher, 0)
    }

    fn backup_path(&self) -> PathBuf {
        self.app.join(self.backup_name())
    }

    fn temp_path(&self) -> PathBuf {
        self.app
            .join(crate::engine::update::replace::temporary_name(&self.launcher).unwrap())
    }

    fn record_file(&self) -> PathBuf {
        record::path_in(&self.config)
    }

    fn entries(&self) -> Vec<String> {
        names_in(&self.app)
    }
}

fn launcher_file(name: &str, bytes: &[u8]) -> Value {
    json!({
        "addresses": [format!("https://sixstar.example/{name}")],
        "size": u64::try_from(bytes.len()).unwrap(),
        "sha256": hex_sha(bytes),
        "kind": "plain",
    })
}

/// The list entry that names the file `name` with `bytes` for this system.
fn launcher_entry(name: &str, bytes: &[u8]) -> Value {
    json!({
        "system": SYSTEM_NAME,
        "file": launcher_file(name, bytes),
    })
}

/// A task of the replacement test: a launcher that offers `new_bytes` as `version` in list `serial`.
struct Stage {
    place: Place,
    host: Host,
    key: Key,
    built_in: String,
    new_bytes: Vec<u8>,
    updates: Updates,
    offer: LauncherOffer,
    door: SocketAddr,
}

impl Stage {
    fn new(name: &str) -> Self {
        Self::with_new(name, &script("new"))
    }

    fn with_new(name: &str, new_bytes: &[u8]) -> Self {
        let place = Place::new(name);
        let host = Host::new();
        let file_name = server_name();
        host.put(&file_name, new_bytes);
        let key = Key::new();
        let built_in = list(10).to_string();
        let mut value = list(11);
        value["launcher"]["version"] = json!("0.2.0");
        value["launcher"]["files"] = json!([launcher_entry(&file_name, new_bytes)]);
        let list_bytes = value.to_string().into_bytes();
        let signature = key.sign(&list_bytes);
        let mut lists = Lists::open_from(&place.config, &key.public, &built_in).unwrap();
        lists.accept(&list_bytes, &signature).unwrap();
        let door = host.server.door;
        let (sender, _events) = mpsc::channel::<Event>();
        let told = move |event| {
            if let Err(_gone) = sender.send(event) {}
        };
        let updates = Updates::start_with(
            lists,
            &place.config,
            Some(CardMaker::Amd),
            false,
            false,
            (
                Vec::new(),
                pace(Duration::from_hours(24)),
                Conduct::through(door),
            ),
            told,
        )
        .unwrap();
        updates.set_door(door);
        let offer = updates
            .launcher_offer()
            .expect("the list offers a launcher");
        Self {
            place,
            host,
            key,
            built_in,
            new_bytes: new_bytes.to_vec(),
            updates,
            offer,
            door,
        }
    }

    /// Signs a newer list that offers `version` with the file `new_bytes`, puts it on the host and
    /// keeps it in the config folder, as a check would, and gives the offer.
    fn next_offer(&self, version: &str, serial: u64, new_bytes: &[u8]) -> LauncherOffer {
        let file_name = server_name_for(version);
        self.host.put(&file_name, new_bytes);
        let mut value = list(serial);
        value["launcher"]["version"] = json!(version);
        value["launcher"]["files"] = json!([launcher_entry(&file_name, new_bytes)]);
        let bytes = value.to_string().into_bytes();
        let signature = self.key.sign(&bytes);
        let mut lists =
            Lists::open_from(&self.place.config, &self.key.public, &self.built_in).unwrap();
        lists.accept(&bytes, &signature).unwrap();
        self.updates
            .launcher_offer()
            .expect("the newer list offers a launcher")
    }

    /// Writes what the child process of a kill test needs to start its own launcher.
    fn write_feed(&self) {
        let feed = self.place.scratch.path().join("feed");
        fs::create_dir_all(&feed).unwrap();
        fs::write(feed.join("built_in.json"), &self.built_in).unwrap();
        fs::write(feed.join("key.pub"), &self.key.public).unwrap();
    }

    fn judged(&self) -> (State, DataFolder) {
        let place = &self.place;
        let mut settings = Settings::default();
        settings.game_folder = Some(place.game.clone());
        settings.game_exe = Some(place.game.join("game.exe"));
        settings.save(&place.config).unwrap();
        let folders = Folders {
            config: place.config.clone(),
            data: place.data.clone(),
        };
        let mut state = State::open(folders).expect("open the folders");
        let data = state.judge().expect("judge the data folder");
        (state, data)
    }

    fn running(&self) -> Running {
        Running::at(&self.place.launcher).unwrap()
    }

    fn replace(&self) -> Result<Replaced, ReplaceError> {
        let running = self.running();
        self.replace_running(&running)
    }

    fn replace_running(&self, running: &Running) -> Result<Replaced, ReplaceError> {
        let (state, data) = self.judged();
        let result = self.updates.replace_self(
            running,
            &data,
            &self.offer,
            &Cancel::default(),
            &SwapGate::default(),
            &mut |_| {},
        );
        drop((data, state));
        result
    }
}

/// A record of a replacement that stopped after its record was written, before its swap.
fn stopped_record(place: &Place) -> record::Record {
    record::Record {
        format: record::FORMAT,
        path: place.launcher.clone(),
        old_version: OWN_VERSION.to_owned(),
        old_sha256: sha256(&script("old")),
        backup: record::Name(place.backup_name()),
        temporary: record::Name(
            crate::engine::update::replace::temporary_name(&place.launcher).unwrap(),
        ),
        staging: None,
        new_version: "0.2.0".to_owned(),
        new_sha256: sha256(&script("new")),
        aside: None,
        aside_sha256: None,
    }
}

/// The record of the test's config folder.
fn the_record(config: &Path) -> record::Record {
    let record::Read::Some(record) = record::read(config) else {
        panic!("the config folder holds no record");
    };
    *record
}

fn child_test(test: &str) -> Command {
    let mut command = Command::new(env::current_exe().expect("this test program"));
    command.args([test, "--exact", "--ignored", "--nocapture"]);
    command
}

/// Runs `command` to its end, ending it after `longest` so that a hang fails the test.
fn output_within(command: &mut Command, longest: Duration) -> process::Output {
    let mut other = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run the other process");
    let stdout = other.stdout.take().expect("the child's stdout is piped");
    let stderr = other.stderr.take().expect("the child's stderr is piped");
    let read_out = thread::spawn(move || read_pipe(stdout));
    let read_err = thread::spawn(move || read_pipe(stderr));
    let started = Instant::now();
    let status = loop {
        if let Some(status) = other.try_wait().expect("watch the other process") {
            break status;
        }
        if started.elapsed() >= longest {
            drop(other.kill());
            drop(other.wait());
            panic!("the child ran longer than {} seconds", longest.as_secs());
        }
        thread::sleep(Duration::from_millis(10));
    };
    process::Output {
        status,
        stdout: read_out.join().expect("the stdout reader"),
        stderr: read_err.join().expect("the stderr reader"),
    }
}

fn read_pipe(mut pipe: impl Read) -> Vec<u8> {
    let mut bytes = Vec::new();
    drop(pipe.read_to_end(&mut bytes));
    bytes
}

fn step_name(step: Step) -> &'static str {
    match step {
        Step::Offered => "offered",
        Step::Locked => "locked",
        Step::Downloaded => "downloaded",
        Step::Recorded => "recorded",
        Step::Written => "written",
        Step::Temporary => "temporary",
        Step::Backup => "backup",
        #[cfg(not(windows))]
        Step::Linked => "linked",
        #[cfg(not(windows))]
        Step::BackupCopy => "backup_copy",
        Step::BeforeSwap => "before_swap",
        Step::Flushed => "flushed",
        #[cfg(target_os = "linux")]
        Step::FolderFlushed => "folder_flushed",
        #[cfg(windows)]
        Step::Aside => "aside",
        #[cfg(windows)]
        Step::SecondSwap => "second_swap",
        Step::Swapped => "swapped",
    }
}

fn step_from_name(name: &str) -> Step {
    match name {
        "offered" => Step::Offered,
        "locked" => Step::Locked,
        "downloaded" => Step::Downloaded,
        "recorded" => Step::Recorded,
        "written" => Step::Written,
        "temporary" => Step::Temporary,
        "backup" => Step::Backup,
        #[cfg(not(windows))]
        "linked" => Step::Linked,
        #[cfg(not(windows))]
        "backup_copy" => Step::BackupCopy,
        "before_swap" => Step::BeforeSwap,
        "flushed" => Step::Flushed,
        #[cfg(target_os = "linux")]
        "folder_flushed" => Step::FolderFlushed,
        #[cfg(windows)]
        "aside" => Step::Aside,
        #[cfg(windows)]
        "second_swap" => Step::SecondSwap,
        "swapped" => Step::Swapped,
        other => panic!("unknown step {other}"),
    }
}

/// Stops the replacement dead at `step` in a child process, as a power cut would.
fn kill_at(stage: &Stage, step: Step) -> process::Output {
    kill_at_with(stage, step, false)
}

/// Like [`kill_at`], on a drive that makes no hard links.
#[cfg(not(windows))]
fn kill_at_copy(stage: &Stage, step: Step) -> process::Output {
    kill_at_with(stage, step, true)
}

fn kill_at_with(stage: &Stage, step: Step, copy: bool) -> process::Output {
    stage.write_feed();
    let mut command = child_test("engine::update::tests::replace::stops_at_a_step");
    command
        .env(ROOT, stage.place.scratch.path())
        .env(DOOR, stage.door.to_string())
        .env(STEP, step_name(step));
    if copy {
        command.env(COPY, "1");
    }
    let output = output_within(&mut command, Duration::from_secs(90));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("SIXSTAR_KILL_MISSED"),
        "the replacement did not reach {}: {stderr}{}",
        step_name(step),
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(!output.status.success(), "{output:?}");
    output
}

fn wait_for(path: &Path) -> String {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok(text) = fs::read_to_string(path)
            && !text.is_empty()
        {
            return text;
        }
        assert!(
            Instant::now() < deadline,
            "{} was not written in time",
            path.display()
        );
        thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(unix)]
fn wait_for_contains(path: &Path, needle: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok(text) = fs::read_to_string(path)
            && text.contains(needle)
        {
            return text;
        }
        assert!(
            Instant::now() < deadline,
            "{} did not hold {needle:?} in time",
            path.display()
        );
        thread::sleep(Duration::from_millis(20));
    }
}

/// Writes `content` over `path`, trying again while an exiting program still holds it.
fn replace_marker(path: &Path, content: &[u8]) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match fs::write(path, content) {
            Ok(()) => return,
            Err(error)
                if (error.kind() == io::ErrorKind::PermissionDenied
                    || error.raw_os_error() == Some(32))
                    && Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(10));
            }
            Err(error) => panic!("cannot write {}: {error}", path.display()),
        }
    }
}

#[test]
fn a_click_replaces_the_file_with_the_signed_bytes_and_keeps_the_old_one_as_a_backup() {
    let stage = Stage::new("replace-ok");
    let place = &stage.place;
    let old_bytes = script("old");
    let running = stage.running();
    let replaced = stage.replace_running(&running).expect("replace");
    assert_eq!(
        replaced,
        Replaced {
            version: "0.2.0".to_owned(),
            path: place.launcher.clone(),
        }
    );
    assert_eq!(fs::read(&place.launcher).unwrap(), stage.new_bytes);
    assert_eq!(run_launcher(&place.launcher), "new");
    #[cfg(unix)]
    {
        let mode = fs::metadata(&place.launcher).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
    }
    let backup = place.backup_path();
    assert_eq!(fs::read(&backup).unwrap(), old_bytes);
    assert!(!place.temp_path().exists());
    assert_eq!(
        place.entries(),
        vec![app_name().to_owned(), format!("{}.old", app_name())]
    );

    let record = the_record(&place.config);
    assert_eq!(record.path, place.launcher);
    assert_eq!(record.old_version, OWN_VERSION);
    assert_eq!(record.old_sha256, sha256(&old_bytes));
    assert_eq!(record.new_version, "0.2.0");
    assert_eq!(record.new_sha256, sha256(&stage.new_bytes));
    assert_eq!(record.backup.0, place.backup_name());
    assert_eq!(
        record.temporary.0,
        crate::engine::update::replace::temporary_name(&place.launcher).unwrap()
    );
    assert!(record.aside.is_none());

    // The new program's window start does not retire the backup; its first usable state does.
    let new_running = Running::at(&place.launcher).unwrap();
    window_started(&place.config, &new_running).unwrap();
    assert_eq!(fs::read(&backup).unwrap(), old_bytes);
    assert!(place.record_file().exists());
    first_usable_state(&place.config, &new_running).unwrap();
    assert!(!backup.exists());
    assert!(!place.record_file().exists());
    assert_eq!(fs::read(&place.launcher).unwrap(), stage.new_bytes);
    assert_eq!(stage.host.paths(), vec![format!("/{}", server_name())]);
}

/// A second click after the swap finds the listed update in place. The record and the backup of the
/// first one stay as they are: only that record names the backup. A record of another update is not
/// overwritten either, and then nothing is offered to start.
#[test]
fn a_second_click_after_the_swap_keeps_the_first_ones_record_and_backup() {
    let stage = Stage::new("replace-twice");
    let place = &stage.place;
    let old_running = stage.running();
    stage.replace_running(&old_running).unwrap();
    let new_bytes = fs::read(&place.launcher).unwrap();
    let backup_before = fs::read(place.backup_path()).unwrap();
    let first = the_record(&place.config);
    let again = stage.replace_running(&old_running);
    assert!(
        matches!(&again, Err(ReplaceError::AlreadyReplaced { path, .. }) if path == &place.launcher),
        "{again:?}"
    );
    assert_eq!(the_record(&place.config), first);

    let other = record::Record {
        new_version: "0.1.5".to_owned(),
        new_sha256: sha256(b"another update"),
        ..first
    };
    record::write(&place.config, &other).unwrap();
    let again = stage.replace_running(&old_running);
    assert!(
        matches!(
            &again,
            Err(ReplaceError::NotReplaceable {
                installation: Installation::Unclear {
                    reason: Unclear::PathChanged,
                    ..
                }
            })
        ),
        "{again:?}"
    );
    assert_eq!(the_record(&place.config), other);
    assert_eq!(fs::read(&place.launcher).unwrap(), new_bytes);
    assert_eq!(fs::read(place.backup_path()).unwrap(), backup_before);
    assert_eq!(place.entries().len(), 2);
    assert_eq!(stage.host.paths().len(), 1);
}

#[test]
fn a_saved_offer_does_not_replace_anything_once_the_list_names_another_file() {
    let stage = Stage::new("offer-changed");
    let place = &stage.place;
    let saved = stage.offer.clone();
    let other = script("other");
    let newer = stage.next_offer("0.2.1", 12, &other);
    assert_eq!(newer.version, "0.2.1");
    let running = stage.running();
    let result = stage.replace_running(&running);
    assert!(
        matches!(&result, Err(ReplaceError::OfferChanged)),
        "{result:?}"
    );
    assert_eq!(fs::read(&place.launcher).unwrap(), script("old"));
    assert!(!place.backup_path().exists());
    assert!(!place.temp_path().exists());
    assert!(!place.record_file().exists());
    assert_eq!(stage.host.paths(), Vec::<String>::new());
    assert_eq!(saved.version, "0.2.0");
}

#[test]
fn a_newer_list_that_names_the_same_file_still_replaces() {
    let stage = Stage::new("offer-same-file");
    let saved = stage.offer.clone();
    let file_name = server_name();
    let mut value = list(12);
    value["launcher"]["version"] = json!("0.2.0");
    value["launcher"]["news"] = json!("The same launcher, a newer list.");
    value["launcher"]["files"] = json!([launcher_entry(&file_name, &stage.new_bytes)]);
    let bytes = value.to_string().into_bytes();
    let signature = stage.key.sign(&bytes);
    let mut lists =
        Lists::open_from(&stage.place.config, &stage.key.public, &stage.built_in).unwrap();
    lists.accept(&bytes, &signature).unwrap();
    let now = stage.updates.launcher_offer().unwrap();
    assert_eq!(now.version, saved.version);
    assert_eq!(now.sha256, saved.sha256);
    assert!(now.serial > saved.serial);
    let running = stage.running();
    let (state, data) = stage.judged();
    let result = stage.updates.replace_self(
        &running,
        &data,
        &saved,
        &Cancel::default(),
        &SwapGate::default(),
        &mut |_| {},
    );
    drop((data, state));
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(fs::read(&stage.place.launcher).unwrap(), stage.new_bytes);
}

#[test]
fn a_second_launcher_cannot_replace_while_one_holds_the_update_lock() {
    let stage = Stage::new("lock");
    let place = &stage.place;
    let held = match take_lock(&place.config).unwrap() {
        crate::engine::update::replace::Lock::Held(lock) => lock,
        crate::engine::update::replace::Lock::Busy => panic!("the lock is free"),
    };
    let running = stage.running();
    let result = stage.replace_running(&running);
    assert!(matches!(&result, Err(ReplaceError::UnderWay)), "{result:?}");
    assert_eq!(fs::read(&place.launcher).unwrap(), script("old"));
    assert_eq!(place.entries(), vec![app_name().to_owned()]);
    assert!(!place.record_file().exists());
    assert_eq!(stage.host.paths(), Vec::<String>::new());
    drop(held);
    stage.replace_running(&running).unwrap();
    assert_eq!(fs::read(&place.launcher).unwrap(), stage.new_bytes);
}

#[test]
fn a_window_start_leaves_a_record_alone_while_another_replacement_holds_the_lock() {
    let stage = Stage::new("lock-clean");
    let place = &stage.place;
    let record = stopped_record(place);
    fs::write(place.temp_path(), b"partial new bytes").unwrap();
    record::write(&place.config, &record).unwrap();
    let held = match take_lock(&place.config).unwrap() {
        crate::engine::update::replace::Lock::Held(lock) => lock,
        crate::engine::update::replace::Lock::Busy => panic!("the lock is free"),
    };
    let running = stage.running();
    window_started(&place.config, &running).unwrap();
    assert!(place.temp_path().exists());
    assert!(place.record_file().exists());
    drop(held);
    window_started(&place.config, &running).unwrap();
    assert!(!place.temp_path().exists());
    assert!(!place.record_file().exists());
}

#[test]
fn a_file_or_link_at_the_temporary_name_is_left_and_the_old_file_stays() {
    let as_link_cases: &[bool] = if cfg!(unix) { &[false, true] } else { &[false] };
    for &as_link in as_link_cases {
        let stage = Stage::new(&format!("temp-taken-{as_link}"));
        let place = &stage.place;
        let victim = place.scratch.path().join("victim");
        fs::write(&victim, b"the person's file").unwrap();
        let temp = place.temp_path();
        if as_link {
            #[cfg(unix)]
            symlink(&victim, &temp).unwrap();
        } else {
            fs::write(&temp, b"another file").unwrap();
        }
        let running = stage.running();
        let result = stage.replace_running(&running);
        assert!(
            matches!(&result, Err(ReplaceError::TemporaryTaken { path }) if path == &temp),
            "{result:?}"
        );
        assert_eq!(fs::read(&place.launcher).unwrap(), script("old"));
        assert_eq!(fs::read(&victim).unwrap(), b"the person's file");
        let kept = fs::symlink_metadata(&temp).unwrap();
        assert!(kept.is_file() || kept.file_type().is_symlink());
        assert_eq!(place.entries().len(), 2);
        assert!(!place.record_file().exists());
        assert_eq!(stage.host.paths(), Vec::<String>::new());
    }
}

#[test]
fn a_foreign_file_or_link_at_the_backup_name_is_left_and_another_name_is_taken() {
    let as_link_cases: &[bool] = if cfg!(unix) { &[false, true] } else { &[false] };
    for &as_link in as_link_cases {
        let stage = Stage::new(&format!("backup-taken-{as_link}"));
        let place = &stage.place;
        let victim = place.scratch.path().join("victim");
        fs::write(&victim, b"the person's file").unwrap();
        let foreign = place.backup_path();
        if as_link {
            #[cfg(unix)]
            symlink(&victim, &foreign).unwrap();
        } else {
            fs::write(&foreign, b"the person's file").unwrap();
        }
        let running = stage.running();
        stage.replace_running(&running).unwrap();
        assert_eq!(fs::read(&place.launcher).unwrap(), stage.new_bytes);
        assert_eq!(fs::read(&victim).unwrap(), b"the person's file");
        if as_link {
            #[cfg(unix)]
            assert!(
                fs::symlink_metadata(&foreign)
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
        } else {
            assert_eq!(fs::read(&foreign).unwrap(), b"the person's file");
        }
        let next = place.app.join(backup_named(&place.launcher, 1));
        assert_eq!(fs::read(&next).unwrap(), script("old"));
        let record = the_record(&place.config);
        assert_eq!(record.backup.0, backup_named(&place.launcher, 1));

        // Retiring removes our backup and leaves the foreign one alone.
        first_usable_state(&place.config, &Running::at(&place.launcher).unwrap()).unwrap();
        assert!(!next.exists());
        if as_link {
            #[cfg(unix)]
            assert!(
                fs::symlink_metadata(&foreign)
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
        } else {
            assert_eq!(fs::read(&foreign).unwrap(), b"the person's file");
        }
        assert_eq!(fs::read(&victim).unwrap(), b"the person's file");
        assert!(!place.record_file().exists());
    }
}

#[test]
fn wrong_bytes_from_the_host_or_the_disk_leave_the_old_file_and_remove_what_the_run_made() {
    // The host sends bytes the signed list does not name.
    let stage = Stage::new("wrong-host");
    let file_name = server_name();
    let mut damaged = stage.new_bytes.clone();
    let middle = damaged.len() / 2;
    damaged[middle] ^= 0xff;

    stage.host.put(&file_name, &damaged);
    let place = &stage.place;
    let running = stage.running();
    let result = stage.replace_running(&running);
    assert!(
        matches!(
            &result,
            Err(ReplaceError::Download(source))
                if matches!(&**source, LauncherError::Damaged { version, .. } if version == "0.2.0")
        ),
        "{result:?}"
    );
    assert_eq!(fs::read(&place.launcher).unwrap(), script("old"));
    assert_eq!(place.entries(), vec![app_name().to_owned()]);
    assert!(!place.record_file().exists());

    // The temporary file does not hold the signed bytes when it is checked again.
    let stage = Stage::new("wrong-temp");
    let place = &stage.place;
    let running = stage.running();
    let (state, data) = stage.judged();
    let temp = place.temp_path();
    let checked = temp.clone();
    let result = hook::during(
        move |step, path| {
            if step == Step::Written {
                assert_eq!(path, checked);
                fs::write(path, b"something else")?;
            }
            Ok(())
        },
        || {
            stage.updates.replace_self(
                &running,
                &data,
                &stage.offer,
                &Cancel::default(),
                &SwapGate::default(),
                &mut |_| {},
            )
        },
    );
    drop((data, state));
    assert!(
        matches!(&result, Err(ReplaceError::WrongBytes { path }) if path == &temp),
        "{result:?}"
    );
    assert_eq!(fs::read(&place.launcher).unwrap(), script("old"));
    assert_eq!(place.entries(), vec![app_name().to_owned()]);
    assert!(!place.record_file().exists());
}

#[test]
fn a_file_replaced_at_the_path_while_downloading_is_left_and_the_run_leaves_no_litter() {
    let stage = Stage::new("path-changed");
    let place = &stage.place;
    let running = stage.running();
    let (state, data) = stage.judged();
    let launcher = place.launcher.clone();
    let result = hook::during(
        move |step, _| {
            if step == Step::Downloaded {
                fs::remove_file(&launcher)?;
                fs::write(&launcher, b"another program")?;
            }
            Ok(())
        },
        || {
            stage.updates.replace_self(
                &running,
                &data,
                &stage.offer,
                &Cancel::default(),
                &SwapGate::default(),
                &mut |_| {},
            )
        },
    );
    drop((data, state));
    assert!(
        matches!(&result, Err(ReplaceError::PathChanged { .. })),
        "{result:?}"
    );
    assert_eq!(fs::read(&place.launcher).unwrap(), b"another program");
    assert_eq!(place.entries(), vec![app_name().to_owned()]);
    assert!(!place.record_file().exists());
    assert!(!place.backup_path().exists());
}

#[test]
fn a_file_replaced_at_the_path_before_the_swap_keeps_the_old_backup_and_the_foreign_file() {
    let stage = Stage::new("path-changed-swap");
    let place = &stage.place;
    let running = stage.running();
    let (state, data) = stage.judged();
    let launcher = place.launcher.clone();
    let result = hook::during(
        move |step, _| {
            if step == Step::BeforeSwap {
                fs::remove_file(&launcher)?;
                fs::write(&launcher, b"another program")?;
            }
            Ok(())
        },
        || {
            stage.updates.replace_self(
                &running,
                &data,
                &stage.offer,
                &Cancel::default(),
                &SwapGate::default(),
                &mut |_| {},
            )
        },
    );
    drop((data, state));
    assert!(
        matches!(&result, Err(ReplaceError::PathChanged { .. })),
        "{result:?}"
    );
    assert_eq!(fs::read(&place.launcher).unwrap(), b"another program");
    assert!(!place.temp_path().exists());
    // On Unix the backup is the only copy of the old bytes now: it and the record that names it
    // stay. On Windows the old file never was a backup yet, so the record is cleared again.
    #[cfg(not(windows))]
    {
        assert_eq!(fs::read(place.backup_path()).unwrap(), script("old"));
        assert!(place.record_file().exists());
    }
    #[cfg(windows)]
    {
        assert!(!place.backup_path().exists());
        assert!(!place.record_file().exists());
    }
}

/// A file at the path that is the listed update when another launcher put it there is told apart
/// from a foreign file: nothing is downloaded or swapped, the record names it for Relaunch, and
/// Relaunch starts it.
#[test]
fn a_file_that_is_the_listed_update_already_is_told_apart_and_relaunch_starts_it() {
    let marker_root = Scratch::new("already-listed-marker");
    let marker = marker_root.path().join("started.txt");
    let new_bytes = started_script(&marker);

    // Before the click: the other window had already put the listed update at the path.
    let stage = Stage::with_new("already-listed-before", &new_bytes);
    let place = &stage.place;
    let running = stage.running();
    fs::remove_file(&place.launcher).unwrap();
    fs::write(&place.launcher, &new_bytes).unwrap();
    #[cfg(unix)]
    fs::set_permissions(&place.launcher, fs::Permissions::from_mode(0o755)).unwrap();
    let result = stage.replace_running(&running);
    assert!(
        matches!(
            &result,
            Err(ReplaceError::AlreadyReplaced { path, version })
                if path == &place.launcher && version == "0.2.0"
        ),
        "{result:?}"
    );
    assert_eq!(
        stage.host.paths(),
        Vec::<String>::new(),
        "nothing was downloaded"
    );
    assert!(place.record_file().exists(), "the record for Relaunch");
    assert_eq!(place.entries(), vec![app_name().to_owned()]);
    relaunch(&place.config).expect("start the listed update");
    assert!(wait_for(&marker).contains("new"));
    drop(stage);

    // During the download: the other window's swap landed before this one looked again.
    let marker = marker_root.path().join("started-during.txt");
    let new_bytes = started_script(&marker);
    let stage = Stage::with_new("already-listed-during", &new_bytes);
    let place = &stage.place;
    let running = stage.running();
    let (state, data) = stage.judged();
    let launcher = place.launcher.clone();
    let result = hook::during(
        move |step, _| {
            if step == Step::Downloaded {
                fs::remove_file(&launcher)?;
                fs::write(&launcher, &new_bytes)?;
                #[cfg(unix)]
                fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755))?;
            }
            Ok(())
        },
        || {
            stage.updates.replace_self(
                &running,
                &data,
                &stage.offer,
                &Cancel::default(),
                &SwapGate::default(),
                &mut |_| {},
            )
        },
    );
    drop((data, state));
    assert!(
        matches!(
            &result,
            Err(ReplaceError::AlreadyReplaced { path, version })
                if path == &place.launcher && version == "0.2.0"
        ),
        "{result:?}"
    );
    assert_eq!(stage.host.paths().len(), 1);
    assert!(place.record_file().exists(), "the record for Relaunch");
    assert_eq!(place.entries(), vec![app_name().to_owned()]);
    relaunch(&place.config).expect("start the listed update");
    assert!(wait_for(&marker).contains("new"));
    drop(stage);
    drop(marker_root);
}

#[cfg(unix)]
#[test]
fn a_folder_that_loses_its_write_permission_leaves_the_old_file_and_its_reasons() {
    // Lost before the click: the installation is unclear, and nothing is downloaded.
    let stage = Stage::new("unwritable-before");
    let place = &stage.place;
    let folder = place.folder().to_owned();
    let running = stage.running();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();
    let result = stage.replace_running(&running);
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        matches!(
            &result,
            Err(ReplaceError::NotReplaceable {
                installation: Installation::Unclear {
                    reason: Unclear::NotWritable,
                    ..
                }
            })
        ),
        "{result:?}"
    );
    assert_eq!(fs::read(&place.launcher).unwrap(), script("old"));
    assert_eq!(stage.host.paths(), Vec::<String>::new());

    // Lost after the record was written, before the new file is made.
    let stage = Stage::new("unwritable-after");
    let place = &stage.place;
    let running = stage.running();
    let (state, data) = stage.judged();
    let folder = place.folder().to_owned();
    let result = hook::during(
        {
            let folder = folder.clone();
            move |step, _| {
                if step == Step::Recorded {
                    fs::set_permissions(&folder, fs::Permissions::from_mode(0o555))?;
                }
                Ok(())
            }
        },
        || {
            stage.updates.replace_self(
                &running,
                &data,
                &stage.offer,
                &Cancel::default(),
                &SwapGate::default(),
                &mut |_| {},
            )
        },
    );
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
    drop((data, state));
    assert!(
        matches!(&result, Err(ReplaceError::NotWritable { .. })),
        "{result:?}"
    );
    assert_eq!(fs::read(&place.launcher).unwrap(), script("old"));
    assert_eq!(place.entries(), vec![app_name().to_owned()]);
    assert!(!place.record_file().exists());

    // Lost right after the backup lies beside the launcher: the swap fails and nothing can be
    // removed yet; the record stays so the next window start cleans up once it is writable.
    let stage = Stage::new("unwritable-swap");
    let place = &stage.place;
    let running = stage.running();
    let (state, data) = stage.judged();
    let folder = place.folder().to_owned();
    let result = hook::during(
        {
            let folder = folder.clone();
            move |step, _| {
                if step == Step::Backup {
                    fs::set_permissions(&folder, fs::Permissions::from_mode(0o555))?;
                }
                Ok(())
            }
        },
        || {
            stage.updates.replace_self(
                &running,
                &data,
                &stage.offer,
                &Cancel::default(),
                &SwapGate::default(),
                &mut |_| {},
            )
        },
    );
    drop((data, state));
    assert!(
        matches!(&result, Err(ReplaceError::NotWritable { .. })),
        "{result:?}"
    );
    assert!(place.record_file().exists());
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
    window_started(&place.config, &running).unwrap();
    assert_eq!(fs::read(&place.launcher).unwrap(), script("old"));
    assert_eq!(place.entries(), vec![app_name().to_owned()]);
    assert!(!place.record_file().exists());
}

#[cfg(unix)]
#[test]
fn a_read_only_launcher_is_replaced_and_stays_executable() {
    let stage = Stage::new("read-only");
    let place = &stage.place;
    fs::set_permissions(&place.launcher, fs::Permissions::from_mode(0o444)).unwrap();
    let running = stage.running();
    stage.replace_running(&running).expect("replace");
    assert_eq!(fs::read(&place.launcher).unwrap(), stage.new_bytes);
    let mode = fs::metadata(&place.launcher).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o555);
    assert_eq!(run_launcher(&place.launcher), "new");
    assert_eq!(fs::read(place.backup_path()).unwrap(), script("old"));
}

#[cfg(windows)]
#[test]
fn a_read_only_launcher_is_replaced_and_its_backup_retired() {
    let stage = Stage::new("read-only-win");
    let place = &stage.place;
    let mut permissions = fs::metadata(&place.launcher).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&place.launcher, permissions).unwrap();
    let running = stage.running();
    stage.replace_running(&running).expect("replace");
    assert_eq!(fs::read(&place.launcher).unwrap(), stage.new_bytes);
    first_usable_state(&place.config, &Running::at(&place.launcher).unwrap()).unwrap();
    assert!(!place.backup_path().exists());
    assert!(!place.record_file().exists());
    assert_eq!(run_launcher(&place.launcher), "new");
}

#[test]
fn a_temporary_file_replaced_before_the_swap_is_not_installed_and_is_left_alone() {
    let stage = Stage::new("temp-changed");
    let place = &stage.place;
    let running = stage.running();
    let (state, data) = stage.judged();
    let temp = place.temp_path();
    let result = hook::during(
        move |step, _| {
            if step == Step::BeforeSwap {
                fs::remove_file(&temp)?;
                fs::write(&temp, b"not the signed bytes")?;
            }
            Ok(())
        },
        || {
            stage.updates.replace_self(
                &running,
                &data,
                &stage.offer,
                &Cancel::default(),
                &SwapGate::default(),
                &mut |_| {},
            )
        },
    );
    drop((data, state));
    assert!(
        matches!(&result, Err(ReplaceError::TemporaryChanged { path }) if path == &place.temp_path()),
        "{result:?}"
    );
    assert_eq!(fs::read(&place.launcher).unwrap(), script("old"));
    assert_eq!(
        fs::read(place.temp_path()).unwrap(),
        b"not the signed bytes"
    );
    assert!(!place.record_file().exists());
    #[cfg(not(windows))]
    assert!(!place.backup_path().exists());
}

#[test]
fn a_failed_swap_removes_the_temporary_and_backup_and_keeps_the_old_file() {
    let stage = Stage::new("swap-fail");
    let place = &stage.place;
    let running = stage.running();
    let (state, data) = stage.judged();
    let result = hook::during(
        |step, _| {
            if step == Step::BeforeSwap {
                Err(io::ErrorKind::PermissionDenied.into())
            } else {
                Ok(())
            }
        },
        || {
            stage.updates.replace_self(
                &running,
                &data,
                &stage.offer,
                &Cancel::default(),
                &SwapGate::default(),
                &mut |_| {},
            )
        },
    );
    drop((data, state));
    assert!(
        matches!(&result, Err(ReplaceError::NotWritable { .. })),
        "{result:?}"
    );
    assert_eq!(fs::read(&place.launcher).unwrap(), script("old"));
    assert_eq!(place.entries(), vec![app_name().to_owned()]);
    assert!(!place.record_file().exists());
}

#[cfg(unix)]
#[test]
fn without_hard_links_a_checked_copy_holds_the_backup() {
    let stage = Stage::new("no-link");
    let place = &stage.place;
    let running = stage.running();
    let (state, data) = stage.judged();
    let result = hook::during(
        |step, _| {
            if step == Step::Linked {
                Err(io::ErrorKind::Unsupported.into())
            } else {
                Ok(())
            }
        },
        || {
            stage.updates.replace_self(
                &running,
                &data,
                &stage.offer,
                &Cancel::default(),
                &SwapGate::default(),
                &mut |_| {},
            )
        },
    );
    drop((data, state));
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(fs::read(&place.launcher).unwrap(), stage.new_bytes);
    assert_eq!(fs::read(place.backup_path()).unwrap(), script("old"));
    assert_eq!(run_launcher(&place.launcher), "new");
    first_usable_state(&place.config, &Running::at(&place.launcher).unwrap()).unwrap();
    assert!(!place.backup_path().exists());
    assert!(!place.record_file().exists());
}

#[cfg(windows)]
#[test]
fn a_failed_second_rename_puts_the_old_file_back() {
    let stage = Stage::new("swap-undo");
    let place = &stage.place;
    let running = stage.running();
    let (state, data) = stage.judged();
    let result = hook::during(
        |step, _| {
            if step == Step::SecondSwap {
                Err(io::ErrorKind::PermissionDenied.into())
            } else {
                Ok(())
            }
        },
        || {
            stage.updates.replace_self(
                &running,
                &data,
                &stage.offer,
                &Cancel::default(),
                &SwapGate::default(),
                &mut |_| {},
            )
        },
    );
    drop((data, state));
    assert!(
        matches!(&result, Err(ReplaceError::NotWritable { .. })),
        "{result:?}"
    );
    assert_eq!(fs::read(&place.launcher).unwrap(), script("old"));
    assert_eq!(run_launcher(&place.launcher), "old");
    assert_eq!(place.entries(), vec![app_name().to_owned()]);
    assert!(!place.record_file().exists());
    assert!(!place.backup_path().exists());
}

/// Windows: a scanner that still holds the just moved old file refuses the put-back for a moment;
/// the put-back waits and the old launcher returns to its path.
#[cfg(windows)]
#[test]
fn a_held_old_file_is_waited_for_when_it_is_put_back() {
    let stage = Stage::new("swap-held");
    let place = &stage.place;
    let running = stage.running();
    let (state, data) = stage.judged();
    let held: Arc<Mutex<Option<fs::File>>> = Arc::new(Mutex::new(None));
    let (opened, open_rx) = mpsc::channel::<()>();
    let waiting = Arc::clone(&held);
    let releaser = thread::spawn(move || {
        if open_rx.recv().is_err() {
            return;
        }
        thread::sleep(Duration::from_millis(200));
        let file = waiting.lock().unwrap().take();
        drop(file);
    });
    let opening = Arc::clone(&held);
    let result = hook::during(
        move |step, path| {
            if step == Step::Aside {
                // Shared for reading and writing, not deleting: the running file's own handle
                // allows this open, while a rename of the moved file has to wait for its end.
                let file = fs::OpenOptions::new()
                    .read(true)
                    .share_mode(0x1 | 0x2)
                    .open(path)?;
                *opening.lock().unwrap() = Some(file);
                let _ = opened.send(());
            }
            if step == Step::SecondSwap {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            Ok(())
        },
        || {
            stage.updates.replace_self(
                &running,
                &data,
                &stage.offer,
                &Cancel::default(),
                &SwapGate::default(),
                &mut |_| {},
            )
        },
    );
    drop((data, state));
    releaser.join().expect("the releaser");
    assert!(
        matches!(&result, Err(ReplaceError::NotWritable { .. })),
        "{result:?}"
    );
    assert_eq!(fs::read(&place.launcher).unwrap(), script("old"));
    assert_eq!(run_launcher(&place.launcher), "old");
    assert_eq!(place.entries(), vec![app_name().to_owned()]);
    assert!(!place.record_file().exists());
    assert!(!place.backup_path().exists());
}

/// Windows: another program holds the new file alone while the replacement gives up. The record
/// keeps naming it, and the next start removes both: a nameless one would refuse every later
/// update.
#[cfg(windows)]
#[test]
fn a_held_new_file_of_a_stopped_run_keeps_its_record_until_the_next_start() {
    let stage = Stage::new("temporary-held");
    let place = &stage.place;
    let running = stage.running();
    let (state, data) = stage.judged();
    let held: Arc<Mutex<Option<fs::File>>> = Arc::new(Mutex::new(None));
    let holding = Arc::clone(&held);
    let temporary = place.temp_path();
    let result = hook::during(
        move |step, _| {
            if step == Step::Backup {
                let file = fs::OpenOptions::new()
                    .read(true)
                    .share_mode(0)
                    .open(&temporary)?;
                *holding.lock().unwrap() = Some(file);
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            Ok(())
        },
        || {
            stage.updates.replace_self(
                &running,
                &data,
                &stage.offer,
                &Cancel::default(),
                &SwapGate::default(),
                &mut |_| {},
            )
        },
    );
    drop((data, state));
    assert!(result.is_err(), "{result:?}");
    let file = held.lock().unwrap().take();
    assert!(file.is_some(), "the new file was never held");
    assert_eq!(fs::read(&place.launcher).unwrap(), script("old"));
    assert!(place.temp_path().exists());
    assert!(place.record_file().exists(), "nothing names the new file");
    drop(file);

    window_started(&place.config, &running).unwrap();
    assert!(!place.record_file().exists());
    assert_eq!(place.entries(), vec![app_name().to_owned()]);
    assert_eq!(fs::read(&place.launcher).unwrap(), script("old"));
}

#[test]
fn a_cancel_stops_the_replacement_until_the_swap_begins() {
    let stage = Stage::new("cancel-before-swap");
    let place = &stage.place;
    let running = stage.running();
    let (state, data) = stage.judged();
    let cancel = Cancel::default();
    let stopped = cancel.clone();
    let result = hook::during(
        move |step, _| {
            if step == Step::BeforeSwap {
                stopped.cancel();
            }
            Ok(())
        },
        || {
            stage.updates.replace_self(
                &running,
                &data,
                &stage.offer,
                &cancel,
                &SwapGate::default(),
                &mut |_| {},
            )
        },
    );
    drop((data, state));
    assert!(
        matches!(
            &result,
            Err(ReplaceError::Download(source))
                if matches!(
                    source.as_ref(),
                    LauncherError::Fetch {
                        source: FetchError::Cancelled,
                        ..
                    }
                )
        ),
        "{result:?}"
    );
    assert_eq!(fs::read(&place.launcher).unwrap(), script("old"));
    assert_eq!(place.entries(), vec![app_name().to_owned()]);
    assert!(!place.record_file().exists());

    // A cancel once the swap has happened changes nothing.
    let stage = Stage::new("cancel-after-swap");
    let place = &stage.place;
    let running = stage.running();
    let (state, data) = stage.judged();
    let cancel = Cancel::default();
    let late = cancel.clone();
    let result = hook::during(
        move |step, _| {
            if step == Step::Swapped {
                late.cancel();
            }
            Ok(())
        },
        || {
            stage.updates.replace_self(
                &running,
                &data,
                &stage.offer,
                &cancel,
                &SwapGate::default(),
                &mut |_| {},
            )
        },
    );
    drop((data, state));
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(fs::read(&place.launcher).unwrap(), stage.new_bytes);
    assert_eq!(fs::read(place.backup_path()).unwrap(), script("old"));
    assert!(place.record_file().exists());
}

#[test]
#[ignore = "started with its variables by the kill tests"]
fn stops_at_a_step() {
    let root = PathBuf::from(env::var(ROOT).unwrap());
    let door: SocketAddr = env::var(DOOR).unwrap().parse().unwrap();
    let kill = step_from_name(&env::var(STEP).unwrap());
    let config = root.join("config");
    let data = root.join("data");
    let game = root.join("game");
    let built_in = fs::read_to_string(root.join("feed/built_in.json")).unwrap();
    let key_pub = fs::read_to_string(root.join("feed/key.pub")).unwrap();
    let lists = Lists::open_from(&config, &key_pub, &built_in).unwrap();
    let mut settings = Settings::default();
    settings.game_folder = Some(game.clone());
    settings.game_exe = Some(game.join("game.exe"));
    settings.save(&config).unwrap();
    let (sender, _events) = mpsc::channel::<Event>();
    let told = move |event| {
        if let Err(_gone) = sender.send(event) {}
    };
    let updates = Updates::start_with(
        lists,
        &config,
        Some(CardMaker::Amd),
        false,
        false,
        (
            Vec::new(),
            pace(Duration::from_hours(24)),
            Conduct::through(door),
        ),
        told,
    )
    .unwrap();
    updates.set_door(door);
    let offer = updates.launcher_offer().expect("an offer");
    let folders = Folders { config, data };
    let mut state = State::open(folders).expect("open the folders");
    let data_folder = state.judge().expect("judge the data folder");
    let launcher = root.join("app").join(app_name());
    let running = Running::at(&launcher).unwrap();
    #[cfg(not(windows))]
    let copy = env::var_os(COPY).is_some();
    let done = hook::during(
        move |step, _| {
            #[cfg(not(windows))]
            if copy && step == Step::Linked {
                return Err(io::ErrorKind::Unsupported.into());
            }
            if step == kill {
                process::abort();
            }
            Ok(())
        },
        || {
            updates.replace_self(
                &running,
                &data_folder,
                &offer,
                &Cancel::default(),
                &SwapGate::default(),
                &mut |_| {},
            )
        },
    );
    drop((data_folder, state));
    if let Err(error) = done {
        panic!("SIXSTAR_KILL_MISSED: {error}");
    }
    panic!("SIXSTAR_KILL_MISSED: the replacement ended before the step");
}

#[test]
fn a_kill_at_every_step_leaves_a_launcher_that_starts_and_a_next_start_cleans_up() {
    for step in [
        Step::Offered,
        Step::Locked,
        Step::Downloaded,
        Step::Recorded,
        Step::Written,
        Step::Temporary,
        Step::Backup,
        Step::BeforeSwap,
    ] {
        let stage = Stage::new(&format!("kill-{}", step_name(step)));
        let place = &stage.place;
        kill_at(&stage, step);
        let running = Running::at(&place.launcher).expect("the old launcher is at its path");
        window_started(&place.config, &running).expect("clean up");
        assert_eq!(
            fs::read(&place.launcher).unwrap(),
            script("old"),
            "{}",
            step_name(step)
        );
        assert_eq!(run_launcher(&place.launcher), "old", "{}", step_name(step));
        assert_eq!(
            place.entries(),
            vec![app_name().to_owned()],
            "{}",
            step_name(step)
        );
        assert!(!place.record_file().exists(), "{}", step_name(step));
        assert!(!place.backup_path().exists(), "{}", step_name(step));
    }
    // After the swap the new file is at the path and starts; the backup stays until its first
    // usable state.
    let stage = Stage::new("kill-swapped");
    let place = &stage.place;
    kill_at(&stage, Step::Swapped);
    let running = Running::at(&place.launcher).unwrap();
    window_started(&place.config, &running).unwrap();
    assert_eq!(fs::read(&place.launcher).unwrap(), stage.new_bytes);
    assert_eq!(run_launcher(&place.launcher), "new");
    assert_eq!(fs::read(place.backup_path()).unwrap(), script("old"));
    assert!(place.record_file().exists());
    first_usable_state(&place.config, &running).unwrap();
    assert!(!place.backup_path().exists());
    assert!(!place.record_file().exists());
}

#[cfg(windows)]
#[test]
fn a_kill_between_the_two_renames_puts_the_old_file_back_from_the_backup() {
    let stage = Stage::new("kill-aside");
    let place = &stage.place;
    kill_at(&stage, Step::Aside);
    assert!(!place.launcher.exists());
    let backup = place.backup_path();
    assert_eq!(fs::read(&backup).unwrap(), script("old"));
    let running = Running::at(&backup).unwrap();
    let running = window_started(&place.config, &running).unwrap();
    assert_eq!(running.path(), &place.launcher);
    assert_eq!(
        running.installation(),
        Installation::Replaceable {
            path: place.launcher.clone()
        }
    );
    assert_eq!(fs::read(&place.launcher).unwrap(), script("old"));
    assert!(!backup.exists());
    assert!(!place.temp_path().exists());
    assert!(!place.record_file().exists());
    assert_eq!(run_launcher(&place.launcher), "old");
}

#[cfg(target_os = "linux")]
const SMALL_DISK: u64 = 2 << 20;

#[cfg(target_os = "linux")]
#[test]
fn a_full_disk_leaves_the_old_file_and_removes_what_the_run_made() {
    let big = padded_script("new", 3 << 20);
    let stage = Stage::with_new("disk-full", &big);
    let place = &stage.place;
    fs::remove_file(&place.launcher).unwrap();
    stage.write_feed();
    let mount = format!(
        "mount -t tmpfs -o size={SMALL_DISK} sixstar-test \"${{{ROOT}}}/app\" && exec \"$0\" \"$@\""
    );
    let mut command = Command::new("unshare");
    command
        .args(["--user", "--map-root-user", "--mount", "sh", "-c", &mount])
        .arg(env::current_exe().unwrap())
        .args([
            "engine::update::tests::replace::fills_a_launcher_folder",
            "--exact",
            "--ignored",
            "--nocapture",
        ])
        .env(ROOT, place.scratch.path())
        .env(DOOR, stage.door.to_string());
    let output = output_within(&mut command, Duration::from_secs(120));
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "started on a small disk by the test above"]
fn fills_a_launcher_folder() {
    let root = PathBuf::from(env::var(ROOT).unwrap());
    let door: SocketAddr = env::var(DOOR).unwrap().parse().unwrap();
    let config = root.join("config");
    let data = root.join("data");
    let game = root.join("game");
    let app = root.join("app");
    let built_in = fs::read_to_string(root.join("feed/built_in.json")).unwrap();
    let key_pub = fs::read_to_string(root.join("feed/key.pub")).unwrap();
    let lists = Lists::open_from(&config, &key_pub, &built_in).unwrap();
    let mut settings = Settings::default();
    settings.game_folder = Some(game.clone());
    settings.game_exe = Some(game.join("game.exe"));
    settings.save(&config).unwrap();
    let launcher = app.join(app_name());
    write_launcher(&launcher, "old");
    let (sender, _events) = mpsc::channel::<Event>();
    let told = move |event| {
        if let Err(_gone) = sender.send(event) {}
    };
    let updates = Updates::start_with(
        lists,
        &config,
        Some(CardMaker::Amd),
        false,
        false,
        (
            Vec::new(),
            pace(Duration::from_hours(24)),
            Conduct::through(door),
        ),
        told,
    )
    .unwrap();
    updates.set_door(door);
    let offer = updates.launcher_offer().expect("an offer");
    let mut state = State::open(Folders {
        config: config.clone(),
        data,
    })
    .expect("open the folders");
    let data_folder = state.judge().expect("judge the data folder");
    let running = Running::at(&launcher).unwrap();
    let result = updates.replace_self(
        &running,
        &data_folder,
        &offer,
        &Cancel::default(),
        &SwapGate::default(),
        &mut |_| {},
    );
    assert!(
        matches!(&result, Err(ReplaceError::DiskFull { .. })),
        "{result:?}"
    );
    assert_eq!(fs::read(&launcher).unwrap(), script("old"));
    assert_eq!(names_in(&app), vec![app_name().to_owned()]);
    assert!(!record::path_in(&config).exists());
    drop((data_folder, state));
}

#[test]
fn only_the_matching_program_at_the_recorded_path_retires_the_backup() {
    let stage = Stage::new("retire-guards");
    let place = &stage.place;
    stage.replace().unwrap();
    let backup = place.backup_path();
    let record_file = place.record_file();
    let old = script("old");
    let new = stage.new_bytes.clone();

    let old_copy = place.scratch.path().join("old-copy");
    let new_copy = place.scratch.path().join("new-copy");
    fs::write(&old_copy, &old).unwrap();
    fs::write(&new_copy, &new).unwrap();
    #[cfg(unix)]
    for path in [&old_copy, &new_copy] {
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    first_usable_state(&place.config, &Running::at(&old_copy).unwrap()).unwrap();
    assert_eq!(fs::read(&backup).unwrap(), old);
    assert!(record_file.exists());
    first_usable_state(&place.config, &Running::at(&new_copy).unwrap()).unwrap();
    assert_eq!(fs::read(&backup).unwrap(), old);
    assert!(record_file.exists());

    let new_running = Running::at(&place.launcher).unwrap();
    window_started(&place.config, &new_running).unwrap();
    assert_eq!(fs::read(&backup).unwrap(), old);
    assert!(record_file.exists());
    first_usable_state(&place.config, &new_running).unwrap();
    assert!(!backup.exists());
    assert!(!record_file.exists());
    assert_eq!(fs::read(&place.launcher).unwrap(), new);
    first_usable_state(&place.config, &new_running).unwrap();
    assert_eq!(fs::read(&place.launcher).unwrap(), new);
}

#[test]
fn an_old_file_starting_while_a_record_names_it_removes_nothing_and_the_update_is_offered_again() {
    // Copied over the new file by hand: the backup and the record stay.
    let stage = Stage::new("back-by-copy");
    let place = &stage.place;
    stage.replace().unwrap();
    let backup = place.backup_path();
    let old = script("old");
    fs::copy(&backup, &place.launcher).unwrap();
    let old_running = Running::at(&place.launcher).unwrap();
    window_started(&place.config, &old_running).unwrap();
    assert_eq!(fs::read(&place.launcher).unwrap(), old);
    assert_eq!(fs::read(&backup).unwrap(), old);
    assert!(place.record_file().exists());
    first_usable_state(&place.config, &old_running).unwrap();
    assert_eq!(fs::read(&backup).unwrap(), old);
    assert!(place.record_file().exists());
    assert!(stage.updates.launcher_offer().is_some());

    // Renamed over the new file by hand: nothing of the person's is left to remove.
    let stage = Stage::new("back-by-rename");
    let place = &stage.place;
    stage.replace().unwrap();
    let backup = place.backup_path();
    fs::rename(&backup, &place.launcher).unwrap();
    let old_running = Running::at(&place.launcher).unwrap();
    window_started(&place.config, &old_running).unwrap();
    assert_eq!(fs::read(&place.launcher).unwrap(), old);
    assert!(!backup.exists());
    assert!(!place.record_file().exists());
    assert!(stage.updates.launcher_offer().is_some());
}

#[test]
fn a_backup_that_is_a_second_name_of_the_file_at_the_path_is_removed_with_its_record() {
    // A run stopped inside undo after removing the temporary, or a person deleting the temporary
    // after a stop: the old launcher is at its path and the backup is a second name of it.
    let stage = Stage::new("clean-linked-backup");
    let place = &stage.place;
    let record = stopped_record(place);
    fs::hard_link(&place.launcher, place.backup_path()).unwrap();
    record::write(&place.config, &record).unwrap();
    let running = stage.running();
    assert!(matches!(
        running.installation(),
        Installation::Unclear {
            reason: Unclear::Linked,
            ..
        }
    ));
    window_started(&place.config, &running).unwrap();
    assert_eq!(fs::read(&place.launcher).unwrap(), script("old"));
    assert_eq!(place.entries(), vec![app_name().to_owned()]);
    assert!(!place.record_file().exists());
    let running = Running::at(&place.launcher).unwrap();
    assert_eq!(
        running.installation(),
        Installation::Replaceable {
            path: place.launcher.clone()
        }
    );
    let replaced = stage
        .replace_running(&running)
        .expect("the next click replaces");
    assert_eq!(replaced.path, place.launcher);
    assert_eq!(fs::read(&place.launcher).unwrap(), stage.new_bytes);
}

/// Another window swaps the listed update in between this run's check of the path and its hard
/// link: the backup is a second name of the new file, and the first usable state still removes it.
#[cfg(not(windows))]
#[test]
fn a_backup_linked_to_the_swapped_in_file_is_removed_at_the_first_usable_state() {
    let stage = Stage::new("linked-new-backup");
    let place = &stage.place;
    let running = stage.running();
    let (state, data) = stage.judged();
    let elsewhere = place.scratch.path().join("elsewhere");
    let path = place.launcher.clone();
    let result = hook::during(
        move |step, _| {
            if step == Step::Linked {
                write_launcher(&elsewhere, "new");
                fs::rename(&elsewhere, &path)?;
            }
            Ok(())
        },
        || {
            stage.updates.replace_self(
                &running,
                &data,
                &stage.offer,
                &Cancel::default(),
                &SwapGate::default(),
                &mut |_| {},
            )
        },
    );
    drop((data, state));
    assert!(
        matches!(&result, Err(ReplaceError::AlreadyReplaced { .. })),
        "{result:?}"
    );
    assert!(place.record_file().exists());
    assert_eq!(fs::read(place.backup_path()).unwrap(), stage.new_bytes);
    let new_running = Running::at(&place.launcher).expect("the swapped in file");
    assert!(matches!(
        new_running.installation(),
        Installation::Unclear {
            reason: Unclear::Linked,
            ..
        }
    ));
    first_usable_state(&place.config, &new_running).expect("the second name is no foreign file");
    assert!(!place.backup_path().exists());
    assert!(!place.record_file().exists());
    assert_eq!(fs::read(&place.launcher).unwrap(), stage.new_bytes);
    assert_eq!(
        Running::at(&place.launcher).unwrap().installation(),
        Installation::Replaceable {
            path: place.launcher.clone()
        }
    );
}

/// A record whose folder is away for one start stays; when the folder comes back the next start
/// cleans what the stopped run left.
#[test]
fn a_record_whose_folder_is_away_stays_until_the_folder_is_back() {
    let stage = Stage::new("folder-away");
    let place = &stage.place;
    let record = stopped_record(place);
    fs::copy(&place.launcher, place.backup_path()).unwrap();
    fs::write(place.temp_path(), b"partial new bytes").unwrap();
    record::write(&place.config, &record).unwrap();
    let elsewhere = place.scratch.path().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    let other = elsewhere.join(app_name());
    write_launcher(&other, "other");
    let running = Running::at(&other).expect("another SixStar's running file");
    let away = place.scratch.path().join("away");
    fs::rename(&place.app, &away).unwrap();
    let after = window_started(&place.config, &running).expect("the start leaves the record alone");
    assert_eq!(after.path(), running.path());
    assert!(place.record_file().exists());
    assert_eq!(
        fs::read(away.join(place.backup_name())).unwrap(),
        script("old")
    );
    fs::rename(&away, &place.app).unwrap();
    window_started(&place.config, &running).expect("the next start cleans the stopped run");
    assert_eq!(fs::read(&place.launcher).unwrap(), script("old"));
    assert!(!place.backup_path().exists());
    assert!(!place.temp_path().exists());
    assert!(!place.record_file().exists());
    assert_eq!(
        Running::at(&place.launcher).unwrap().installation(),
        Installation::Replaceable {
            path: place.launcher.clone()
        }
    );
}

#[cfg(not(windows))]
#[test]
fn a_stopped_run_whose_temporary_was_deleted_by_hand_still_cleans_its_linked_backup() {
    let stage = Stage::new("clean-linked-deleted-temp");
    let place = &stage.place;
    kill_at(&stage, Step::BeforeSwap);
    assert!(place.temp_path().exists());
    assert!(place.backup_path().exists());
    fs::remove_file(place.temp_path()).unwrap();
    let running = Running::at(&place.launcher).expect("the old launcher is at its path");
    assert!(matches!(
        running.installation(),
        Installation::Unclear {
            reason: Unclear::Linked,
            ..
        }
    ));
    window_started(&place.config, &running).unwrap();
    assert_eq!(fs::read(&place.launcher).unwrap(), script("old"));
    assert_eq!(place.entries(), vec![app_name().to_owned()]);
    assert!(!place.record_file().exists());
    assert_eq!(run_launcher(&place.launcher), "old");
    let replaced = stage
        .replace_running(&Running::at(&place.launcher).unwrap())
        .expect("the next click replaces");
    assert_eq!(replaced.path, place.launcher);
    assert_eq!(fs::read(&place.launcher).unwrap(), stage.new_bytes);
}

#[test]
fn a_new_replacement_while_a_backup_stays_keeps_the_oldest_one_that_worked() {
    let stage = Stage::new("keep-oldest");
    let place = &stage.place;
    stage.replace().unwrap();
    let backup = place.backup_path();
    let old = script("old");
    let mid = script("new");
    assert_eq!(fs::read(&place.launcher).unwrap(), mid);
    assert_eq!(fs::read(&backup).unwrap(), old);
    assert!(place.record_file().exists());

    // The middle version never called its first usable state; a newer list offers another file.
    let newest = script("newest");
    let offer = stage.next_offer("0.3.0", 12, &newest);
    let running = Running::at(&place.launcher).unwrap();
    let (state, data) = stage.judged();
    let result = stage.updates.replace_self(
        &running,
        &data,
        &offer,
        &Cancel::default(),
        &SwapGate::default(),
        &mut |_| {},
    );
    drop((data, state));
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(fs::read(&place.launcher).unwrap(), newest);
    assert_eq!(fs::read(&backup).unwrap(), old);
    let record = the_record(&place.config);
    assert_eq!(record.backup.0, place.backup_name());
    assert_eq!(record.old_version, OWN_VERSION);
    assert_eq!(record.old_sha256, sha256(&old));
    assert_eq!(record.new_version, "0.3.0");
    assert_eq!(record.new_sha256, sha256(&newest));

    first_usable_state(&place.config, &Running::at(&place.launcher).unwrap()).unwrap();
    assert!(!backup.exists());
    assert!(!place.record_file().exists());
    assert_eq!(place.entries(), vec![app_name().to_owned()]);
}

fn started_script(marker: &Path) -> Vec<u8> {
    #[cfg(unix)]
    {
        format!("#!/bin/sh\nprintf '%s' new > '{}'\n", marker.display()).into_bytes()
    }
    #[cfg(windows)]
    {
        format!("@echo off\r\necho new> \"{}\"\r\n", marker.display()).into_bytes()
    }
}

#[test]
fn relaunch_starts_the_recorded_new_file_and_refuses_anything_else() {
    let stage = Stage::new("relaunch-none");
    assert!(matches!(
        relaunch(&stage.place.config),
        Err(RelaunchError::NoRecord)
    ));

    let marker_root = Scratch::new("relaunch-marker");
    let marker = marker_root.path().join("started.txt");
    let stage = Stage::with_new("relaunch-start", &started_script(&marker));
    let place = &stage.place;
    stage.replace().unwrap();
    relaunch(&place.config).expect("start the new launcher");
    let started = wait_for(&marker);
    assert!(started.contains("new"), "{started:?}");

    // A path whose bytes are not the recorded new file is never run.
    replace_marker(&marker, b"kept");
    replace_marker(&place.launcher, b"someone else's program");
    assert!(matches!(
        relaunch(&place.config),
        Err(RelaunchError::Changed { .. })
    ));
    assert_eq!(fs::read_to_string(&marker).unwrap(), "kept");

    fs::remove_file(place.record_file()).unwrap();
    assert!(matches!(
        relaunch(&place.config),
        Err(RelaunchError::NoRecord)
    ));
}

#[cfg(unix)]
#[test]
fn relaunch_starts_the_new_file_with_the_cleaned_host_environment() {
    let scratch = Scratch::new("relaunch-env-dump");
    let dump = scratch.path().join("env-dump.txt");
    let script_text = format!(
        "#!/bin/sh\nenv > '{path}'\necho SIXSTAR_ENV_DONE >> '{path}'\n",
        path = dump.display()
    )
    .into_bytes();
    let stage = Stage::with_new("relaunch-env", &script_text);
    let place = &stage.place;
    stage.replace().unwrap();
    let appdir = place.scratch.path().join("appdir");
    let mut command = child_test("engine::update::tests::replace::relaunches_with_its_environment");
    command
        .env_clear()
        .env("HOME", place.scratch.path().join("home"))
        .env("PATH", "/usr/bin:/bin")
        .env("APPIMAGE", "/fake/Sixstar.AppImage")
        .env("APPDIR", &appdir)
        .env(
            "LD_LIBRARY_PATH",
            format!("{}/lib:/usr/lib", appdir.display()),
        )
        .env(LAUNCH_ROOT, place.scratch.path())
        .env(LAUNCH_DUMP, &dump);
    let output = output_within(&mut command, Duration::from_secs(60));
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let dumped = wait_for_contains(&dump, "SIXSTAR_ENV_DONE");
    assert!(
        !dumped.lines().any(|line| line.starts_with("APPIMAGE=")),
        "{dumped}"
    );
    assert!(
        !dumped.lines().any(|line| line.starts_with("APPDIR=")),
        "{dumped}"
    );
    assert!(
        dumped
            .lines()
            .any(|line| line == "LD_LIBRARY_PATH=/usr/lib"),
        "{dumped}"
    );
    assert!(
        dumped.lines().any(|line| line.starts_with("HOME=")),
        "{dumped}"
    );
    assert!(
        dumped.lines().any(|line| line.starts_with("PATH=")),
        "{dumped}"
    );
    drop(stage);
    drop(scratch);
}

#[cfg(unix)]
#[test]
#[ignore = "started with its environment by the test above"]
fn relaunches_with_its_environment() {
    let root = PathBuf::from(env::var(LAUNCH_ROOT).unwrap());
    relaunch(&root.join("config")).expect("relaunch");
    let dump = PathBuf::from(env::var(LAUNCH_DUMP).unwrap());
    wait_for(&dump);
}

#[test]
fn a_record_this_launcher_cannot_read_is_never_acted_on() {
    let stage = Stage::new("bad-record");
    let place = &stage.place;
    stage.replace().unwrap();
    let record_file = place.record_file();
    let backup = place.backup_path();
    let text = fs::read_to_string(&record_file)
        .unwrap()
        .replace("\"format\":1", "\"format\":2");
    fs::write(&record_file, text).unwrap();
    let new_running = Running::at(&place.launcher).unwrap();
    window_started(&place.config, &new_running).unwrap();
    assert!(record_file.exists());
    assert!(matches!(
        first_usable_state(&place.config, &new_running),
        Err(RetireError::RecordUnreadable { .. })
    ));
    assert_eq!(fs::read(&backup).unwrap(), script("old"));
    let (state, data) = stage.judged();
    let result = stage.updates.replace_self(
        &new_running,
        &data,
        &stage.offer,
        &Cancel::default(),
        &SwapGate::default(),
        &mut |_| {},
    );
    drop((data, state));
    assert!(
        matches!(&result, Err(ReplaceError::RecordUnreadable { .. })),
        "{result:?}"
    );
    assert_eq!(fs::read(&backup).unwrap(), script("old"));
    assert!(record_file.exists());
    assert!(matches!(
        relaunch(&place.config),
        Err(RelaunchError::RecordUnreadable { .. })
    ));

    // A record whose backup name climbs out of the folder is not one this launcher wrote.
    let outside = place.scratch.path().join("victim");
    fs::write(&outside, b"keep me").unwrap();
    let mut bad = stopped_record(place);
    bad.backup = record::Name(OsString::from(format!(
        "../{}",
        outside.file_name().unwrap().to_string_lossy()
    )));
    record::write(&place.config, &bad).unwrap();
    window_started(&place.config, &new_running).unwrap();
    assert!(matches!(
        first_usable_state(&place.config, &new_running),
        Err(RetireError::RecordUnreadable { .. })
    ));
    assert_eq!(fs::read(&outside).unwrap(), b"keep me");
    assert!(record_file.exists());

    // A record from a newer launcher that carries a field this one does not know.
    fs::write(&record_file, br#"{"format":1,"unknown":true}"#).unwrap();
    window_started(&place.config, &new_running).unwrap();
    assert!(record_file.exists());
    assert!(matches!(
        first_usable_state(&place.config, &new_running),
        Err(RetireError::RecordUnreadable { .. })
    ));
}

#[test]
fn the_backup_is_removed_only_when_it_is_the_plain_file_this_update_kept() {
    let stage = Stage::new("backup-foreign");
    let place = &stage.place;
    stage.replace().unwrap();
    let backup = place.backup_path();
    fs::write(&backup, b"the person's file").unwrap();
    let new_running = Running::at(&place.launcher).unwrap();
    let result = first_usable_state(&place.config, &new_running);
    assert!(
        matches!(&result, Err(RetireError::Foreign { path }) if path == &backup),
        "{result:?}"
    );
    assert_eq!(fs::read(&backup).unwrap(), b"the person's file");
    assert!(place.record_file().exists());

    #[cfg(unix)]
    {
        let stage = Stage::new("backup-link");
        let place = &stage.place;
        stage.replace().unwrap();
        let backup = place.backup_path();
        let victim = place.scratch.path().join("victim");
        fs::write(&victim, b"keep me").unwrap();
        fs::remove_file(&backup).unwrap();
        symlink(&victim, &backup).unwrap();
        let new_running = Running::at(&place.launcher).unwrap();
        let result = first_usable_state(&place.config, &new_running);
        assert!(
            matches!(&result, Err(RetireError::NotRegular { path }) if path == &backup),
            "{result:?}"
        );
        assert_eq!(fs::read(&victim).unwrap(), b"keep me");
        assert!(
            fs::symlink_metadata(&backup)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(place.record_file().exists());
    }
}

#[test]
fn an_old_copy_elsewhere_still_offers_the_update_and_replaces_itself() {
    let stage = Stage::new("old-copy");
    let place = &stage.place;
    let other_app = place.scratch.path().join("elsewhere");
    fs::create_dir_all(&other_app).unwrap();
    let copy = other_app.join(app_name());
    write_launcher(&copy, "old");
    let copy_running = Running::at(&copy).unwrap();
    assert_eq!(
        copy_running.installation(),
        Installation::Replaceable { path: copy.clone() }
    );
    assert_eq!(stage.updates.launcher_offer(), Some(stage.offer.clone()));
    let (state, data) = stage.judged();
    let result = stage.updates.replace_self(
        &copy_running,
        &data,
        &stage.offer,
        &Cancel::default(),
        &SwapGate::default(),
        &mut |_| {},
    );
    drop((data, state));
    assert_eq!(result.unwrap().path, copy);
    assert_eq!(fs::read(&copy).unwrap(), stage.new_bytes);
    let copy_backup = other_app.join(backup_named(&copy, 0));
    assert_eq!(fs::read(&copy_backup).unwrap(), script("old"));
    let record = the_record(&place.config);
    assert_eq!(record.path, copy);
    assert_eq!(fs::read(&place.launcher).unwrap(), script("old"));
    assert!(!place.backup_path().exists());
}

#[test]
fn a_pending_update_at_another_path_is_not_overwritten() {
    let stage = Stage::new("pending-other");
    let place = &stage.place;
    let other_app = place.scratch.path().join("other");
    fs::create_dir_all(&other_app).unwrap();
    let other = other_app.join(app_name());
    fs::write(&other, &stage.new_bytes).unwrap();
    let other_backup = other_app.join(backup_named(&other, 0));
    fs::write(&other_backup, script("old")).unwrap();
    let mut record = stopped_record(place);
    record.path = other.clone();
    record.backup = record::Name(backup_named(&other, 0));
    record.temporary =
        record::Name(crate::engine::update::replace::temporary_name(&other).unwrap());
    record.new_sha256 = sha256(&stage.new_bytes);
    record.old_sha256 = sha256(&script("old"));
    record::write(&place.config, &record).unwrap();
    let running = stage.running();
    let result = stage.replace_running(&running);
    assert!(
        matches!(&result, Err(ReplaceError::PendingElsewhere { path }) if path == &other),
        "{result:?}"
    );
    assert_eq!(fs::read(&place.launcher).unwrap(), script("old"));
    assert!(place.record_file().exists());
    assert_eq!(stage.host.paths(), Vec::<String>::new());

    // The other path's new file is gone, but its backup still lies beside it: still pending.
    fs::remove_file(&other).unwrap();
    let result = stage.replace_running(&stage.running());
    assert!(
        matches!(&result, Err(ReplaceError::PendingElsewhere { path }) if path == &other),
        "{result:?}"
    );
    assert!(place.record_file().exists());
    assert_eq!(fs::read(&place.launcher).unwrap(), script("old"));
}

#[test]
fn a_window_start_removes_a_stopped_runs_temporary_and_backup_by_its_record() {
    let stage = Stage::new("clean-stopped");
    let place = &stage.place;
    let record = stopped_record(place);
    let backup = place.backup_path();
    fs::copy(&place.launcher, &backup).unwrap();
    fs::write(place.temp_path(), b"partial new bytes").unwrap();
    record::write(&place.config, &record).unwrap();
    let running = stage.running();
    window_started(&place.config, &running).unwrap();
    assert_eq!(fs::read(&place.launcher).unwrap(), script("old"));
    assert!(!backup.exists());
    assert!(!place.temp_path().exists());
    assert!(!place.record_file().exists());
    assert_eq!(place.entries(), vec![app_name().to_owned()]);
}

#[cfg(unix)]
#[test]
fn a_link_at_a_stopped_runs_temporary_name_is_left_and_its_record_kept() {
    let stage = Stage::new("clean-link");
    let place = &stage.place;
    let record = stopped_record(place);
    fs::copy(&place.launcher, place.backup_path()).unwrap();
    record::write(&place.config, &record).unwrap();
    let victim = place.scratch.path().join("victim");
    fs::write(&victim, b"keep me").unwrap();
    symlink(&victim, place.temp_path()).unwrap();
    let running = stage.running();
    let result = window_started(&place.config, &running);
    assert!(
        matches!(&result, Err(CleanError::Left { path }) if path == &place.temp_path()),
        "{result:?}"
    );
    assert_eq!(fs::read(&victim).unwrap(), b"keep me");
    assert!(
        fs::symlink_metadata(place.temp_path())
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read(place.backup_path()).unwrap(), script("old"));
    assert!(place.record_file().exists());
}

#[test]
fn a_link_or_folder_at_the_recorded_path_is_left_with_the_backup_and_record() {
    let kinds: &[&str] = if cfg!(unix) {
        &["symlink", "folder", "pipe"]
    } else {
        &["folder"]
    };
    for kind in kinds {
        let stage = Stage::new(&format!("path-not-plain-{kind}"));
        let place = &stage.place;
        let record = stopped_record(place);
        let backup = place.backup_path();
        fs::copy(&place.launcher, &backup).unwrap();
        fs::remove_file(&place.launcher).unwrap();
        let victim = place.scratch.path().join("victim");
        fs::write(&victim, b"keep me").unwrap();
        #[cfg(unix)]
        match *kind {
            "symlink" => symlink(&victim, &place.launcher).unwrap(),
            "folder" => fs::create_dir_all(&place.launcher).unwrap(),
            "pipe" => {
                let made = Command::new("mkfifo").arg(&place.launcher).status();
                assert!(made.expect("run mkfifo").success());
            }
            other => panic!("unknown kind {other}"),
        }
        #[cfg(not(unix))]
        match *kind {
            "folder" => fs::create_dir_all(&place.launcher).unwrap(),
            other => panic!("unknown kind {other}"),
        }
        record::write(&place.config, &record).unwrap();
        let running = Running::at(&backup).expect("the old launcher started from its backup");
        let result = window_started(&place.config, &running);
        assert!(
            matches!(&result, Err(CleanError::Left { path }) if path == &place.launcher),
            "{kind}: {result:?}"
        );
        assert_eq!(fs::read(&victim).unwrap(), b"keep me", "{kind}");
        assert_eq!(fs::read(&backup).unwrap(), script("old"), "{kind}");
        assert!(place.record_file().exists(), "{kind}");
        let kept = fs::symlink_metadata(&place.launcher).unwrap();
        match *kind {
            "symlink" => {
                #[cfg(unix)]
                assert!(kept.file_type().is_symlink(), "{kind}");
            }
            "folder" => assert!(kept.is_dir(), "{kind}"),
            "pipe" => {
                #[cfg(unix)]
                assert!(
                    std::os::unix::fs::FileTypeExt::is_fifo(&kept.file_type()),
                    "{kind}"
                );
            }
            other => panic!("unknown kind {other}"),
        }
    }
}

#[cfg(unix)]
#[test]
fn a_kill_during_the_backup_copy_never_leaves_a_half_file_under_the_backup_name() {
    let stage = Stage::new("kill-backup-copy");
    let place = &stage.place;
    let mut staging_name = place.backup_name();
    staging_name.push(".part");
    let staging = place.app.join(staging_name);
    kill_at_copy(&stage, Step::BackupCopy);
    assert!(
        !place.backup_path().exists(),
        "a file lies under the backup's name"
    );
    assert!(staging.exists());
    let running = Running::at(&place.launcher).expect("the old launcher is at its path");
    window_started(&place.config, &running).expect("clean up");
    assert_eq!(fs::read(&place.launcher).unwrap(), script("old"));
    assert_eq!(place.entries(), vec![app_name().to_owned()]);
    assert!(!place.record_file().exists());
}

/// Runs `run` with the step `refused` failing, and gives each flush in order: what was flushed,
/// then the names beside the launcher at that moment, `record` among them while the record
/// exists. The end of a swap is marked too.
#[cfg(target_os = "linux")]
fn flushes_during(place: &Place, refused: Option<Step>, run: impl FnOnce()) -> Vec<String> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&seen);
    let app = place.app.clone();
    let record = place.record_file();
    hook::during(
        move |step, path| {
            if Some(step) == refused {
                return Err(io::ErrorKind::Unsupported.into());
            }
            let what = match step {
                Step::Flushed => "file",
                Step::FolderFlushed => "folder",
                Step::Swapped => "swapped",
                _ => return Ok(()),
            };
            let name = path.file_name().unwrap().to_string_lossy();
            let mut names = names_in(&app);
            if record.exists() {
                names.push("record".to_owned());
            }
            let line = format!("{what} {name}: {}", names.join(" "));
            log.borrow_mut().push(line.replace(app_name(), "launcher"));
            Ok(())
        },
        run,
    );
    seen.take()
}

// A flush that is dropped or moved shows only after a power cut, on some file systems alone.
#[cfg(target_os = "linux")]
#[test]
fn an_update_flushes_every_change_before_the_step_that_relies_on_it() {
    let stage = Stage::new("flush-order");
    let place = &stage.place;
    let running = stage.running();
    let (state, data) = stage.judged();
    // Without hard links the backup is a copy, with flushes of its own.
    let flushes = flushes_during(place, Some(Step::Linked), || {
        stage
            .updates
            .replace_self(
                &running,
                &data,
                &stage.offer,
                &Cancel::default(),
                &SwapGate::default(),
                &mut |_| {},
            )
            .expect("replace");
        let new_running = Running::at(&place.launcher).unwrap();
        first_usable_state(&place.config, &new_running).unwrap();
    });
    drop((data, state));
    assert_eq!(
        flushes,
        [
            "file self-update.json: launcher record",
            "file launcher.new: launcher launcher.new record",
            "file launcher.old.part: launcher launcher.new launcher.old.part record",
            "folder app: launcher launcher.new launcher.old record",
            "file launcher.old: launcher launcher.new launcher.old record",
            "folder app: launcher launcher.old record",
            "file launcher: launcher launcher.old record",
            "swapped launcher: launcher launcher.old record",
            "folder app: launcher launcher.old record",
            "file launcher: launcher launcher.old record",
            "folder app: launcher record",
            "folder config: launcher",
        ]
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_put_back_launcher_is_flushed_before_its_folder_and_after_the_temporary_file_is_gone() {
    for from_backup in [true, false] {
        let stage = Stage::new(&format!("flush-put-back-{from_backup}"));
        let place = &stage.place;
        let record = stopped_record(place);
        let elsewhere = place.scratch.path().join("elsewhere");
        fs::copy(&place.launcher, &elsewhere).unwrap();
        fs::rename(&place.launcher, place.backup_path()).unwrap();
        fs::write(place.temp_path(), b"partial new bytes").unwrap();
        record::write(&place.config, &record).unwrap();
        let started = if from_backup {
            place.backup_path()
        } else {
            elsewhere
        };
        let running = Running::at(&started).unwrap();
        let flushes = flushes_during(place, None, || {
            window_started(&place.config, &running).expect("clean up");
        });
        assert_eq!(fs::read(&place.launcher).unwrap(), script("old"));
        assert_eq!(
            flushes,
            [
                "folder app: launcher.old record",
                "file launcher: launcher record",
                "folder app: launcher record",
                "folder config: launcher",
            ],
            "from its backup: {from_backup}"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn what_a_stopped_or_failed_update_left_is_gone_from_the_disk_before_its_record() {
    let last_two = ["folder app: launcher record", "folder config: launcher"];
    for left in ["temporary and copy", "second name", "record of a done swap"] {
        let stage = Stage::new(&format!("flush-clean-{}", left.replace(' ', "-")));
        let place = &stage.place;
        match left {
            "temporary and copy" => {
                fs::copy(&place.launcher, place.backup_path()).unwrap();
                fs::write(place.temp_path(), b"partial new bytes").unwrap();
            }
            "second name" => fs::hard_link(&place.launcher, place.backup_path()).unwrap(),
            _ => write_launcher(&place.launcher, "new"),
        }
        record::write(&place.config, &stopped_record(place)).unwrap();
        let running = stage.running();
        let flushes = flushes_during(place, None, || {
            window_started(&place.config, &running).expect("clean up");
        });
        assert_eq!(flushes, last_two, "{left}");
    }

    let stage = Stage::new("flush-undo");
    let place = &stage.place;
    let running = stage.running();
    let (state, data) = stage.judged();
    let flushes = flushes_during(place, Some(Step::BeforeSwap), || {
        let result = stage.updates.replace_self(
            &running,
            &data,
            &stage.offer,
            &Cancel::default(),
            &SwapGate::default(),
            &mut |_| {},
        );
        assert!(result.is_err(), "{result:?}");
    });
    drop((data, state));
    assert_eq!(
        flushes,
        [
            "file self-update.json: launcher record",
            "file launcher.new: launcher launcher.new record",
            last_two[0],
            last_two[1],
        ]
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_flush_the_drive_refuses_is_an_error() {
    // The null device opens like any file or folder and refuses every flush.
    let null = Path::new("/dev/null");
    let folder = flush_folder(null).map_err(|error| error.kind());
    assert_eq!(folder, Err(io::ErrorKind::InvalidInput));
    let file = flush_file(&fs::File::open(null).unwrap(), null).map_err(|error| error.kind());
    assert_eq!(file, Err(io::ErrorKind::InvalidInput));
}

#[cfg(not(windows))]
#[test]
fn a_flush_that_fails_before_the_backup_is_retired_keeps_it_and_the_record_for_the_next_start() {
    let stage = Stage::new("retire-flush-fail");
    let place = &stage.place;
    stage.replace().unwrap();
    let backup = place.backup_path();
    let new_running = Running::at(&place.launcher).unwrap();
    let flushes: &[Step] = &[
        #[cfg(target_os = "linux")]
        Step::FolderFlushed,
        Step::Flushed,
    ];
    for &refused in flushes {
        hook::during(
            move |step, _| {
                if step == refused {
                    Err(io::Error::other("no flush"))
                } else {
                    Ok(())
                }
            },
            || first_usable_state(&place.config, &new_running),
        )
        .expect("a failed flush does not fail the finished update");
        assert_eq!(fs::read(&backup).unwrap(), script("old"), "{refused:?}");
        assert!(place.record_file().exists(), "{refused:?}");
        assert_eq!(fs::read(&place.launcher).unwrap(), stage.new_bytes);
    }
    // The next start reaches its first usable state again and retires the backup and record.
    first_usable_state(&place.config, &new_running).unwrap();
    assert!(!backup.exists());
    assert!(!place.record_file().exists());
}

#[test]
fn running_current_keeps_the_file_it_started_from_even_after_the_path_holds_another() {
    // The running test program is not touched: a copy of it runs from a folder of its own, where
    // that copy is renamed and another file put at its path.
    let scratch = Scratch::new("current-once");
    let app = scratch.path().join("app");
    fs::create_dir_all(&app).unwrap();
    let program =
        std::path::absolute(app.join(format!("sixstar{}", env::consts::EXE_SUFFIX))).unwrap();
    fs::copy(env::current_exe().expect("this test program"), &program).unwrap();
    let mut command = Command::new(&program);
    command.args([
        "engine::update::tests::replace::asks_current_again_after_the_swap",
        "--exact",
        "--ignored",
        "--nocapture",
    ]);
    let output = output_within(&mut command, Duration::from_secs(90));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stdout}\n{stderr}");
    assert!(stdout.contains("1 passed"), "{stdout}\n{stderr}");
}

#[test]
#[ignore = "started by the test above from a copy of this program in its own folder"]
fn asks_current_again_after_the_swap() {
    let path = std::env::current_exe().expect("the copied test program");
    let first = Running::current().expect("the running file");
    assert_eq!(first.path(), &path);
    assert_eq!(
        first.installation(),
        Installation::Replaceable { path: path.clone() }
    );
    let moved = path.with_file_name("moved-sixstar");
    fs::rename(&path, &moved).expect("rename the running file");
    fs::write(&path, b"another program").expect("put another file at the path");
    let second = Running::current().expect("the running file again");
    assert_eq!(second.path(), &path);
    assert_eq!(
        second.installation(),
        Installation::Unclear {
            path,
            reason: Unclear::PathChanged,
        }
    );
}

#[test]
fn a_window_start_gives_back_the_running_file_at_the_restored_path() {
    let stage = Stage::new("clean-restore-running");
    let place = &stage.place;
    let record = stopped_record(place);
    let backup = place.backup_path();
    fs::copy(&place.launcher, &backup).unwrap();
    fs::remove_file(&place.launcher).unwrap();
    record::write(&place.config, &record).unwrap();
    let running = Running::at(&backup).expect("the old launcher started from its backup");
    let running = window_started(&place.config, &running).expect("clean up");
    assert_eq!(running.path(), &place.launcher);
    assert_eq!(
        running.installation(),
        Installation::Replaceable {
            path: place.launcher.clone()
        }
    );
    let replaced = stage
        .replace_running(&running)
        .expect("the next click replaces");
    assert_eq!(replaced.path, place.launcher);
    assert_eq!(fs::read(&place.launcher).unwrap(), stage.new_bytes);
}
