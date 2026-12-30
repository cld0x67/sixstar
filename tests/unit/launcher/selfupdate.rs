//! The window half of self-updating SixStar, driven through the launcher's worker on a stand-in
//! program in a folder of the test's own. Nothing here replaces or starts the test program itself,
//! and no path outside the test's folders is written.

use std::fs;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

use aws_lc_rs::digest;
use serde_json::{Value, json};

use super::selfupdate::{Replacement, Stayed};
use super::updates::{Download, LauncherTold};
use super::{Launcher, Parts, Worker, test_day, test_person};
use crate::engine::builds::{InstallError, LookupError};
use crate::engine::fetch::Cancel;
use crate::engine::find;
#[cfg(target_os = "linux")]
use crate::engine::hardware::Sandbox;
use crate::engine::hardware::{
    Card, Driver, DriverId, Kind as CardKind, Maker, Needs, Report, SystemFacts,
};
use crate::engine::launch;
use crate::engine::list::Lists;
use crate::engine::setup::SetupError;
#[cfg(target_os = "linux")]
use crate::engine::setup::{Files, Host as SetupHost, Ready};
use crate::engine::state::{Answering, DataFolder, Folders, Settings, State, resolve};
use crate::engine::update::tests::{Host, Key};
use crate::engine::update::{
    Event as UpdateEvent, Installation, LauncherOffer, Running, SwapGate, Updates,
};
use crate::ui::Portal;
use crate::ui::screen::{
    Event, LauncherAction, NewLauncher, Page, Screen, Section, Slot, Stage, StorageClear, Which,
};
use crate::ui::words::{self, RelaunchWait};

const BUILT_IN: &str = include_str!("../../../src/engine/list/built-in.json");
const WAIT: Duration = Duration::from_secs(30);
const SYSTEM_NAME: &str = if cfg!(target_os = "linux") {
    "linux"
} else {
    "windows"
};

/// How many seconds the refusal tests move the worker's clock forward, so no test waits for the
/// clock the launcher asks again by.
static CLOCK_LATER: AtomicU64 = AtomicU64::new(0);

/// Holds the refusal tests apart: they share [`CLOCK_LATER`], and one test's clock is another's.
static CLOCK_TEST: Mutex<()> = Mutex::new(());

/// The clock of the refusal tests: the worker tests' `test_day`, moved by [`CLOCK_LATER`].
fn later_clock() -> SystemTime {
    test_day() + Duration::from_secs(CLOCK_LATER.load(Ordering::SeqCst))
}

#[cfg(target_os = "linux")]
const ROOT_ENV: &str = "SIXSTAR_WINDOW_UPDATE_ROOT";
#[cfg(target_os = "linux")]
const FEED_ENV: &str = "SIXSTAR_WINDOW_UPDATE_FEED";
#[cfg(target_os = "linux")]
const DOOR_ENV: &str = "SIXSTAR_WINDOW_UPDATE_DOOR";

fn app_name() -> &'static str {
    #[cfg(unix)]
    {
        "sixstar-0.1.0.AppImage"
    }
    #[cfg(windows)]
    {
        "sixstar-0.1.0.cmd"
    }
}

fn server_name(version: &str) -> String {
    #[cfg(unix)]
    {
        format!("sixstar-{version}.AppImage")
    }
    #[cfg(windows)]
    {
        format!("sixstar-{version}.cmd")
    }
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

/// A stand-in new launcher that leaves `report` behind when started, so a test knows Relaunch ran
/// it.
fn launching_script(report: &Path) -> Vec<u8> {
    #[cfg(unix)]
    {
        format!("#!/bin/sh\necho started > \"{}\"\n", report.display()).into_bytes()
    }
    #[cfg(windows)]
    {
        format!("@echo off\r\necho started> \"{}\"\r\n", report.display()).into_bytes()
    }
}

fn write_launcher(path: &Path, bytes: &[u8]) {
    fs::write(path, bytes).expect("write the stand-in launcher");
    #[cfg(unix)]
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("make it executable");
}

fn hex_sha(bytes: &[u8]) -> String {
    digest::digest(&digest::SHA256, bytes)
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn len_u64(bytes: &[u8]) -> u64 {
    u64::try_from(bytes.len()).expect("the bytes fit in a u64")
}

/// A list of the built-in shape whose launcher is `version` with `news`, naming `name` with `bytes`
/// for this system, at `https://sixstar.example/{name}`.
fn offer_list(serial: u64, version: &str, news: &str, name: &str, bytes: &[u8]) -> Value {
    let mut list: Value = serde_json::from_str(BUILT_IN).expect("the built-in list");
    list["serial"] = json!(serial);
    list["date"] = json!("2026-12-11");
    list["stale_after"] = json!("2027-06-11");
    list["hosts"] = json!([]);
    list["launcher"] = json!({
        "version": version,
        "news": news,
        "files": [{
            "system": SYSTEM_NAME,
            "file": {
                "addresses": [format!("https://sixstar.example/{name}")],
                "size": bytes.len(),
                "sha256": hex_sha(bytes),
                "kind": "plain",
            },
        }],
    });
    list
}

/// A click on the button drawn for `version` with `bytes` from the list `offer_list(11, ..)` makes.
fn click_on(version: &str, bytes: &[u8]) -> Event {
    Event::GetLauncher(LauncherOffer {
        serial: 11,
        version: version.to_owned(),
        size: len_u64(bytes),
        sha256: hex_sha(bytes).parse().expect("a SHA-256"),
    })
}

fn portal() -> Portal {
    #[cfg(target_os = "linux")]
    return Portal::at("unix:path=/nonexistent/sixstar-test-bus".to_owned());
    #[cfg(not(target_os = "linux"))]
    return Portal::with(|_, _| Ok(None));
}

fn card() -> Card {
    Card {
        name: "A graphics card".to_owned(),
        maker: Maker::Amd,
        kind: CardKind::Own,
        video_memory: 16 << 30,
        driver: Driver {
            id: DriverId::Other,
            name: "a driver".to_owned(),
            version: "1".to_owned(),
            number: [1, 0, 0],
        },
        missing: Vec::new(),
        full_ray_tracing: true,
        uuid: None,
    }
}

fn parts_at(
    root: &Path,
    folders: Folders,
    updates: Arc<Updates>,
    events: Option<mpsc::Receiver<UpdateEvent>>,
    log: Arc<Mutex<Vec<String>>>,
) -> Parts {
    Parts {
        folders: Ok(folders),
        home: Some(root.to_owned()),
        portal: portal(),
        exe_from_folder: find::exe_from_folder,
        folder_from_exe: find::folder_from_exe,
        look: Arc::new(|_, _| None),
        check: Arc::new(|_: &Needs| Report {
            cards: Vec::new(),
            card: Some(card()),
            wayland: None,
            memory: None,
            threads: Some(16),
            display: None,
            system: SystemFacts::default(),
            problems: Vec::new(),
        }),
        #[cfg(target_os = "linux")]
        trial: Arc::new(|| Sandbox::Works),
        log: Arc::new(move |line: &str| {
            log.lock().expect("the log").push(line.to_owned());
        }),
        #[cfg(target_os = "linux")]
        prepare: |_, _, _, _, _| Err(SetupError::Cancelled),
        #[cfg(windows)]
        prepare: |_, _, _, _| Err(SetupError::Cancelled),
        #[cfg(target_os = "linux")]
        reset: |_, _, _, _, _| Err(SetupError::Cancelled),
        #[cfg(target_os = "linux")]
        winecfg: |_, _, _, _, _, _| Err(SetupError::Cancelled),
        #[cfg(target_os = "linux")]
        start: |_, _, _| Err(launch::StartError::AlreadyRunning),
        #[cfg(windows)]
        start: |_| Err(launch::StartError::AlreadyRunning),
        #[cfg(windows)]
        raise_shader_heap: |_, mebibytes| {
            Err(crate::engine::hardware::HeapError::Size { mebibytes })
        },
        updates: Some(updates),
        update_events: events,
        clock: test_day,
        download_folder: Some(root.join("downloads")),
        person: test_person(),
        look_up: Arc::new(|_, _| Err(LookupError::Cancelled)),
        install_build: Arc::new(|_: &DataFolder, _, _, _, _| Err(InstallError::Cancelled)),
        ask_site: Arc::new(|| Some(200)),
        open_browser: Arc::new(|_| Ok(())),
    }
}

/// A launcher folder, a game folder and a stand-in running file of the test's own, with a signed
/// list host beside them.
struct Fixture {
    root: tempfile::TempDir,
    folders: Folders,
    game: PathBuf,
    app: PathBuf,
    launcher: PathBuf,
    report: PathBuf,
    host: Host,
    key: Key,
    logs: Arc<Mutex<Vec<String>>>,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("a test folder");
        let folders = Folders {
            config: root.path().join("config"),
            data: root.path().join("data"),
        };
        let game = root.path().join("game");
        fs::create_dir_all(&game).expect("make the game folder");
        fs::write(game.join("game.exe"), b"MZ").expect("write the game's exe");
        fs::write(game.join(find::CONFIG_FILE), b"<config/>").expect("write the game's config");
        let app = root.path().join("app");
        fs::create_dir_all(&app).expect("make the launcher folder");
        let launcher = app.join(app_name());
        write_launcher(&launcher, &script("old"));
        let report = root.path().join("started");
        let mut settings = Settings::default();
        settings.game_folder = Some(game.clone());
        settings.game_exe = Some(game.join("game.exe"));
        settings.daily_update_check = false;
        settings.save(&folders.config).expect("save the settings");
        Self {
            root,
            folders,
            game,
            app,
            launcher,
            report,
            host: Host::new(),
            key: Key::new(),
            logs: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn backup_path(&self) -> PathBuf {
        let mut name = self.launcher.file_name().expect("a name").to_os_string();
        name.push(".old");
        self.app.join(name)
    }

    fn temp_path(&self) -> PathBuf {
        let mut name = self.launcher.file_name().expect("a name").to_os_string();
        name.push(".new");
        self.app.join(name)
    }

    fn record_path(&self) -> PathBuf {
        self.folders.config.join("self-update.json")
    }

    fn lock_path(&self) -> PathBuf {
        self.folders.config.join("self-update.lock")
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.app)
            .expect("the launcher folder")
            .map(|entry| {
                entry
                    .expect("an entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    }

    fn settings(&self) -> Settings {
        Settings::load(&self.folders.config).settings
    }

    /// The game folder the settings file names. Windows spells one path in several ways.
    fn saved_game(&self) -> Option<PathBuf> {
        self.settings().game_folder.as_deref().map(resolve)
    }

    fn door(&self) -> SocketAddr {
        self.host
            .address()
            .trim_start_matches("http://")
            .trim_end_matches('/')
            .parse()
            .expect("the host's door")
    }

    /// Puts `bytes` on the stand-in host under the new version's name and answers a list naming
    /// them.
    fn offer(&self, version: &str, bytes: &[u8]) -> String {
        let name = server_name(version);
        self.host.put(&name, bytes);
        offer_list(11, version, "It flies.", &name, bytes).to_string()
    }

    fn start(&self, list: &str, running: Option<Running>, change: impl FnOnce(&mut Parts)) -> Run {
        self.start_with_door(list, running, self.door(), change)
    }

    fn start_with_door(
        &self,
        list: &str,
        running: Option<Running>,
        door: SocketAddr,
        change: impl FnOnce(&mut Parts),
    ) -> Run {
        let mut parts = self.parts(list, door);
        change(&mut parts);
        Run::of(|show| Launcher::start_with_running(parts, running, None, show))
    }

    /// The same window after a Relaunch that did not start the new file.
    fn go_on(&self, list: &str, stayed: Stayed) -> Run {
        let parts = self.parts(list, self.door());
        Run::of(|show| Launcher::start_after(parts, stayed, None, show))
    }

    fn parts(&self, list: &str, door: SocketAddr) -> Parts {
        let lists =
            Lists::open_from(&self.folders.config, &self.key.public, list).expect("the list");
        let (told, events) = mpsc::channel();
        let updates = Updates::start_through_door(
            lists,
            &self.folders.config,
            None,
            false,
            Vec::new(),
            door,
            move |event| drop(told.send(event)),
        )
        .expect("the update thread");
        parts_at(
            self.root.path(),
            self.folders.clone(),
            Arc::new(updates),
            Some(events),
            Arc::clone(&self.logs),
        )
    }
}

struct Run {
    launcher: Launcher,
    screens: mpsc::Receiver<Screen>,
    last: Option<Screen>,
}

impl Run {
    fn of(start: impl FnOnce(Box<dyn Fn(Screen) + Send>) -> io::Result<Launcher>) -> Self {
        let (sender, screens) = mpsc::channel();
        let launcher =
            start(Box::new(move |screen| drop(sender.send(screen)))).expect("start the launcher");
        Self {
            launcher,
            screens,
            last: None,
        }
    }

    fn handle(&mut self, event: Event) {
        self.launcher.handle(event);
    }

    /// Clicks the download button of the last screen.
    fn get(&mut self) {
        let offer = self.last.as_ref().and_then(notice).and_then(offered);
        let offer = offer.expect("a download button on the screen").clone();
        self.handle(Event::GetLauncher(offer));
    }

    /// Clicks Relaunch and waits until the window closes for it.
    fn relaunch(&mut self) {
        self.handle(Event::Relaunch);
        self.until("the window closed", |screen| screen.close);
    }

    /// Clicks Relaunch, which leaves the window open.
    fn relaunch_refused(&mut self) {
        self.handle(Event::Relaunch);
        let shown = self.during(Duration::from_millis(400));
        assert!(!shown.iter().any(|screen| screen.close));
    }

    fn until(&mut self, what: &str, wanted: impl Fn(&Screen) -> bool) -> Screen {
        let end = Instant::now() + WAIT;
        loop {
            if let Some(last) = self.last.as_ref().filter(|last| wanted(last)) {
                return last.clone();
            }
            let left = end.saturating_duration_since(Instant::now());
            match self.screens.recv_timeout(left) {
                Ok(screen) => self.last = Some(screen),
                Err(error) => panic!(
                    "{what}: no such screen ({error}); the last was {:?}",
                    self.last
                ),
            }
        }
    }

    fn during(&mut self, time: Duration) -> Vec<Screen> {
        let end = Instant::now() + time;
        let mut shown = Vec::new();
        while let Ok(screen) = self
            .screens
            .recv_timeout(end.saturating_duration_since(Instant::now()))
        {
            self.last = Some(screen.clone());
            shown.push(screen);
        }
        shown
    }
}

fn notice(screen: &Screen) -> Option<&NewLauncher> {
    screen.more.updates.new_launcher.as_ref()
}

/// The offer the notice's download button is drawn for.
fn offered(notice: &NewLauncher) -> Option<&LauncherOffer> {
    let LauncherAction::Get(offer) = &notice.action else {
        return None;
    };
    Some(offer)
}

/// Whether the notice's button downloads as much as `bytes`.
fn gets(notice: &NewLauncher, bytes: &[u8]) -> bool {
    offered(notice).is_some_and(|offer| offer.size == len_u64(bytes))
}

/// Whether Relaunch can be pressed, with nothing said beside it.
fn is_lit(screen: &Screen) -> bool {
    notice(screen).is_some_and(|notice| {
        notice.action == LauncherAction::Relaunch && notice.enabled && notice.line.is_none()
    })
}

/// Whether Relaunch is dimmed and a line says what it waits for.
fn is_dimmed(screen: &Screen) -> bool {
    notice(screen).is_some_and(|notice| {
        notice.action == LauncherAction::Relaunch
            && !notice.enabled
            && !notice.failed
            && notice.line.is_some()
    })
}

fn wait_until(what: &str, done: impl Fn() -> bool) {
    let end = Instant::now() + WAIT;
    while !done() {
        assert!(Instant::now() < end, "{what}");
        thread::sleep(Duration::from_millis(20));
    }
}

/// Moves a file just written. On Windows a scanner can hold it open for a moment, which refuses the
/// move.
fn move_once_free(from: &Path, to: &Path) {
    wait_until("the file is free to move", || fs::rename(from, to).is_ok());
}

fn failed_line(screen: &Screen) -> String {
    let notice = notice(screen).expect("a notice");
    assert!(notice.failed, "the line stands as a failure");
    notice.line.clone().expect("a failed line")
}

/// Starts the window on the offer, waits for the system check's answer, clicks through the
/// replacement and gives the run with the updated notice shown.
fn start_and_replace(fixture: &Fixture, list: &str, change: impl FnOnce(&mut Parts)) -> Run {
    let running = Running::at(&fixture.launcher).expect("the running file");
    let mut run = fixture.start(list, Some(running), change);
    run.until("the offer", |screen| {
        notice(screen).and_then(offered).is_some() && screen.check_answered
    });
    run.get();
    run.until("the updated notice", is_lit);
    run
}

/// Drives the window's click through a replacement and closes the window without Relaunch, which
/// starts nothing.
fn replaced(fixture: &Fixture, new_bytes: &[u8]) -> Vec<u8> {
    let old = fs::read(&fixture.launcher).expect("the old launcher");
    let list = fixture.offer("0.2.0", new_bytes);
    let running = Running::at(&fixture.launcher).expect("the running file");
    let mut run = fixture.start(&list, Some(running), |_| {});
    run.until("the offer", |screen| {
        notice(screen).and_then(offered).is_some()
    });
    run.get();
    run.until("the replacement", |screen| {
        notice(screen).is_some_and(|notice| notice.action == LauncherAction::Relaunch)
    });
    assert!(run.launcher.close().is_none(), "closed without Relaunch");
    old
}

/// One click replaces the file and Relaunch stands there; the window that closes for it has let go
/// of every folder before the new file starts, and the new version's window finds the same folders
/// and settings; the backup goes with the first usable state.
#[test]
fn a_click_replaces_the_running_file_and_relaunch_opens_the_new_one() {
    let fixture = Fixture::new();
    let new_bytes = launching_script(&fixture.report);
    let old_bytes = fs::read(&fixture.launcher).expect("the old launcher");
    let list = fixture.offer("0.2.0", &new_bytes);
    let running = Running::at(&fixture.launcher).expect("the running file");
    let mut run = fixture.start(&list, Some(running), |_| {});

    let shown = run.until("the offer", |screen| {
        notice(screen).is_some_and(|notice| gets(notice, &new_bytes))
    });
    let offer = notice(&shown).expect("the offer").clone();
    assert!(!offer.failed);
    assert!(offer.line.is_none());
    assert!(offer.enabled);
    assert_eq!(offer.version.as_deref(), Some("0.2.0"));
    assert_eq!(shown.more.updates.launcher, env!("CARGO_PKG_VERSION"));

    // Click: the percent line and CANCEL stand while it downloads.
    run.get();
    let downloading = run.until("the download", |screen| {
        notice(screen).is_some_and(|notice| notice.action == LauncherAction::Cancel)
    });
    let percent = notice(&downloading).expect("the download");
    assert!(percent.line.is_some());
    assert!(!percent.failed);

    // After it: Relaunch; the file is the signed bytes and the old one is kept.
    let done = run.until("the updated notice", |screen| {
        notice(screen).is_some_and(|notice| notice.action == LauncherAction::Relaunch)
    });
    let updated = notice(&done).expect("the updated notice").clone();
    assert_eq!(updated.version.as_deref(), Some("0.2.0"));
    assert!(!updated.failed);
    assert!(updated.line.is_none());
    assert!(updated.enabled);
    assert_eq!(done.more.updates.launcher, env!("CARGO_PKG_VERSION"));
    assert_eq!(
        fs::read(&fixture.launcher).expect("the new file"),
        new_bytes
    );
    assert_eq!(
        fs::read(fixture.backup_path()).expect("the backup"),
        old_bytes
    );
    assert!(fixture.record_path().exists());
    assert_eq!(
        fixture.names(),
        vec![app_name().to_owned(), format!("{}.old", app_name())]
    );

    // Relaunch closes the window as every close does, and only then the new file is started: by
    // then another launcher can take both folders at once.
    run.relaunch();
    let relaunch = run.launcher.close().expect("closed for Relaunch");
    let mut state = State::open(fixture.folders.clone()).expect("the settings are let go");
    state.judge().expect("the data folder is let go");
    drop(state);
    assert!(
        !fixture.report.exists(),
        "started before the window was gone"
    );
    relaunch.start().expect("the new file starts");
    wait_until("the new program started", || fixture.report.exists());

    // The new version's window opens the same folders and settings, with no "in use" sentence.
    let new_running = Running::at(&fixture.launcher).expect("the new running file");
    assert_eq!(
        new_running.installation(),
        Installation::Replaceable {
            path: fixture.launcher.clone()
        }
    );
    let mut second = fixture.start(&list, Some(new_running), |_| {});
    let opened = second.until("the new window's first screen", |screen| {
        screen.check_answered && screen.stage != Stage::Checking
    });
    assert!(
        !matches!(opened.stage, Stage::Blocked(_)),
        "the new window was refused: {:?}",
        opened.stage
    );
    assert!(
        opened.more.folders.data_folder_problem.is_none(),
        "{:?}",
        opened.more.folders.data_folder_problem
    );
    assert_eq!(fixture.saved_game(), Some(resolve(&fixture.game)));
    let data_folder = resolve(&fixture.folders.data);
    assert_eq!(
        opened.more.folders.data_folder.as_deref(),
        Some(data_folder.as_path())
    );
    // The window start alone leaves the backup; the first usable state retires it.
    assert!(fixture.backup_path().exists());
    assert!(fixture.record_path().exists());
    second.launcher.page_shown();
    wait_until("the backup retired", || {
        !fixture.backup_path().exists() && !fixture.record_path().exists()
    });
    assert_eq!(
        fs::read(&fixture.launcher).expect("the new file"),
        new_bytes
    );
    assert_eq!(fixture.names(), vec![app_name().to_owned()]);
}

/// A window beside another one paints its page too, but cannot open the settings: the old version
/// stays until the new one can be used, here once the other window has closed.
#[test]
fn a_window_that_cannot_open_its_settings_keeps_the_backup() {
    let fixture = Fixture::new();
    let new_bytes = script("new");
    replaced(&fixture, &new_bytes);
    let other = State::open(fixture.folders.clone()).expect("the other window");
    let list = fixture.offer("0.2.0", &new_bytes);
    let running = Running::at(&fixture.launcher).expect("the running file");
    let mut run = fixture.start(&list, Some(running), |_| {});
    run.until("the refused window", |screen| {
        screen.check_answered && matches!(screen.stage, Stage::Blocked(_))
    });
    run.launcher.page_shown();
    drop(run.during(Duration::from_millis(500)));
    assert!(fixture.backup_path().exists());
    assert!(fixture.record_path().exists());

    drop(other);
    run.launcher.came_to_front();
    wait_until("the backup retired", || {
        !fixture.backup_path().exists() && !fixture.record_path().exists()
    });
}

/// The settings can open while another launcher takes the data folder: that window says so too, and
/// the old version stays until the folder is free, which the window asks for by its clock.
#[test]
fn a_window_whose_data_folder_another_launcher_took_keeps_the_backup() {
    let _clock = CLOCK_TEST.lock().expect("the clock test");
    CLOCK_LATER.store(0, Ordering::SeqCst);
    let fixture = Fixture::new();
    let new_bytes = script("new");
    replaced(&fixture, &new_bytes);
    let with_game = fixture.settings();
    let mut no_game = with_game.clone();
    no_game.game_folder = None;
    no_game.game_exe = None;
    no_game
        .save(&fixture.folders.config)
        .expect("forget the game");
    let list = fixture.offer("0.2.0", &new_bytes);
    let running = Running::at(&fixture.launcher).expect("the running file");
    let mut run = fixture.start(&list, Some(running), |parts| parts.clock = later_clock);
    run.until("the open settings", |screen| screen.check_answered);

    let folders = Folders {
        config: fixture.root.path().join("config2"),
        data: fixture.folders.data.clone(),
    };
    with_game
        .save(&folders.config)
        .expect("save the other settings");
    let mut other = State::open(folders).expect("the other window");
    let held = other.judge().expect("the other window's data folder");
    run.handle(Event::Typed(Which::Folder, fixture.game.clone()));
    run.until("the taken data folder", |screen| {
        screen.stage == Stage::Blocked("Another SixStar window is already open.".to_owned())
    });
    // With a game chosen, judging the data folder meets the other window's claim too.
    let exe = fixture.game.join("game.exe");
    run.handle(Event::Typed(Which::Exe, exe.clone()));
    run.until("the game exe", |screen| {
        screen
            .exe
            .path()
            .is_some_and(|path| resolve(path) == resolve(&exe))
    });
    run.launcher.page_shown();
    drop(run.during(Duration::from_millis(500)));
    assert!(fixture.backup_path().exists());
    assert!(fixture.record_path().exists());

    drop((held, other));
    CLOCK_LATER.store(1, Ordering::SeqCst);
    run.launcher.page_shown();
    wait_until("the backup retired", || {
        !fixture.backup_path().exists() && !fixture.record_path().exists()
    });
}

/// While the replacement downloads, CANCEL stands; once the swap begins it is gone, since a cancel
/// does nothing there any more.
#[test]
fn the_cancel_button_is_gone_once_the_swap_begins() {
    let fixture = Fixture::new();
    let new_bytes = script("new");
    let list = fixture.offer("0.2.0", &new_bytes);
    let parts = fixture.parts(&list, fixture.door());
    let mut worker = Worker::new(parts, Box::new(|_| {}), mpsc::channel().0);
    worker.news.launcher = Some(Download {
        number: 1,
        version: "0.2.0".to_owned(),
        cancel: Cancel::default(),
        percent: 100,
        swapping: false,
    });
    let downloading = worker.replaceable_notice().expect("the download's notice");
    assert_eq!(downloading.action, LauncherAction::Cancel);
    assert!(downloading.line.is_some());
    worker.launcher_told(1, LauncherTold::Swapping);
    let swapping = worker.replaceable_notice().expect("the swap's notice");
    assert_eq!(swapping.action, LauncherAction::None);
    assert!(!swapping.failed);
    assert!(
        swapping
            .line
            .as_deref()
            .is_some_and(|line| line.ends_with("100%"))
    );
}

/// A close does not wait for a replacement that has not reached its swap, and waits until the swap
/// ends once it began.
#[test]
fn closing_the_window_waits_only_for_a_swap_that_began() {
    let fixture = Fixture::new();
    let list = fixture.offer("0.2.0", &script("new"));
    let parts = fixture.parts(&list, fixture.door());
    let mut worker = Worker::new(parts, Box::new(|_| {}), mpsc::channel().0);

    // Before the swap the close only cancels: the replacement's thread may still run.
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let stopped = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stopped);
    let thread = thread::spawn(move || {
        let _ = stop_rx.recv_timeout(Duration::from_millis(300));
        flag.store(true, Ordering::SeqCst);
    });
    worker.own.replacing = Some(Replacement {
        thread,
        swap: SwapGate::default(),
    });
    worker.finish_replacement();
    assert!(
        !stopped.load(Ordering::SeqCst),
        "a close waited for work before the swap"
    );
    let _ = stop_tx.send(());
    wait_until("the cancelled replacement's thread ended", || {
        stopped.load(Ordering::SeqCst)
    });

    // Once the swap began, the close waits for its end.
    let swap = SwapGate::default();
    let cancel = Cancel::default();
    let (begun_tx, begun_rx) = mpsc::channel::<()>();
    let (let_go_tx, let_go_rx) = mpsc::channel::<()>();
    let ended = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&ended);
    let gate = swap.clone();
    let thread = thread::spawn(move || {
        let held = gate.begin(&cancel).expect("the swap begins");
        let _ = begun_tx.send(());
        let _ = let_go_rx.recv();
        drop(held);
        flag.store(true, Ordering::SeqCst);
    });
    begun_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the swap began");
    let releaser = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        let _ = let_go_tx.send(());
    });
    worker.own.replacing = Some(Replacement { thread, swap });
    worker.finish_replacement();
    assert!(
        ended.load(Ordering::SeqCst),
        "a close returned before the swap ended"
    );
    releaser.join().expect("the releaser");
}

/// A new file that is gone starts nothing and closes nothing. One that goes after the window has
/// closed brings that window back on the Updates page, with the settings open again and Relaunch
/// to try once more.
#[test]
fn a_relaunch_that_starts_nothing_leaves_a_window_that_works() {
    let fixture = Fixture::new();
    let new_bytes = launching_script(&fixture.report);
    let list = fixture.offer("0.2.0", &new_bytes);
    let mut run = start_and_replace(&fixture, &list, |_| {});
    let elsewhere = fixture.root.path().join("elsewhere");
    let failed = |screen: &Screen| {
        notice(screen).is_some_and(|notice| {
            notice.failed && notice.enabled && notice.action == LauncherAction::Relaunch
        })
    };

    move_once_free(&fixture.launcher, &elsewhere);
    run.relaunch_refused();
    run.until("why it did not start", failed);
    move_once_free(&elsewhere, &fixture.launcher);

    run.relaunch();
    let relaunch = run.launcher.close().expect("closed for Relaunch");
    move_once_free(&fixture.launcher, &elsewhere);
    let stayed = relaunch.start().expect_err("there is nothing to start");
    let mut back = fixture.go_on(&list, stayed);
    let shown = back.until("the window again", |screen| {
        screen.check_answered && screen.stage != Stage::Checking
    });
    assert!(failed(&shown), "{:?}", notice(&shown));
    assert_eq!(shown.page, Page::Settings(Section::Updates));
    assert!(
        !matches!(shown.stage, Stage::Blocked(_)),
        "{:?}",
        shown.stage
    );
    assert!(!fixture.report.exists());

    move_once_free(&elsewhere, &fixture.launcher);
    back.relaunch();
    let relaunch = back.launcher.close().expect("closed for Relaunch");
    relaunch.start().expect("the new file starts");
    wait_until("the new program started", || fixture.report.exists());
}

/// A new file whose bytes changed after the window closed keeps Relaunch: the window comes back
/// with why, each press looks at the file anew, and once the update's bytes are back it starts.
#[test]
fn a_relaunch_whose_file_changed_keeps_relaunch_and_asks_again() {
    let fixture = Fixture::new();
    let new_bytes = launching_script(&fixture.report);
    let list = fixture.offer("0.2.0", &new_bytes);
    let mut run = start_and_replace(&fixture, &list, |_| {});
    run.relaunch();
    let relaunch = run.launcher.close().expect("closed for Relaunch");

    let mut changed = new_bytes.clone();
    changed[0] ^= 0x01;
    write_launcher(&fixture.launcher, &changed);
    let stayed = relaunch
        .start()
        .expect_err("the changed file isn't started");
    let mut back = fixture.go_on(&list, stayed);
    let shown = back.until("the window again", |screen| {
        screen.check_answered && screen.stage != Stage::Checking
    });
    let failed = notice(&shown).expect("the notice");
    assert!(failed.failed, "{failed:?}");
    assert!(failed.enabled, "{failed:?}");
    assert_eq!(failed.action, LauncherAction::Relaunch);
    assert!(failed.line.is_some(), "{failed:?}");
    assert!(!fixture.report.exists());

    // A press while the wrong bytes lie there asks anew and starts nothing.
    back.relaunch_refused();
    assert!(!fixture.report.exists());

    // With the update's bytes back, the next press starts it.
    write_launcher(&fixture.launcher, &new_bytes);
    back.relaunch();
    let relaunch = back.launcher.close().expect("closed for Relaunch");
    relaunch.start().expect("the new file starts");
    wait_until("the new program started", || fixture.report.exists());
}

/// Searches from a folder only once a file `go` lies in it, as a drive that has to wake up first.
fn patient_search(folder: &Path, cancel: &find::Cancel) -> Result<find::FolderAnswer, find::Stop> {
    let end = Instant::now() + WAIT;
    while !folder.join("go").exists() && Instant::now() < end {
        thread::sleep(Duration::from_millis(20));
    }
    find::exe_from_folder(folder, cancel)
}

/// Until the search from a typed path has answered, the settings file keeps the paths of before:
/// Relaunch waits for it, however long it takes, and the new version starts with what was typed.
#[test]
fn relaunch_waits_for_the_search_from_a_typed_path_and_keeps_it() {
    let fixture = Fixture::new();
    let new_bytes = script("new");
    let list = fixture.offer("0.2.0", &new_bytes);
    let mut run = start_and_replace(&fixture, &list, |parts| {
        parts.exe_from_folder = patient_search;
    });
    let typed = fixture.root.path().join("another game");
    fs::create_dir_all(&typed).expect("make the other game folder");
    fs::write(typed.join(find::CONFIG_FILE), b"<config/>").expect("write its config");

    run.handle(Event::Typed(Which::Folder, typed.clone()));
    run.relaunch_refused();
    run.until("Relaunch waits", is_dimmed);
    // Longer than a closed window waits for a search.
    drop(run.during(Duration::from_millis(1200)));
    assert_eq!(fixture.saved_game(), Some(resolve(&fixture.game)));

    fs::write(typed.join("go"), b"").expect("let the search go on");
    run.until("the search is over", |screen| {
        is_lit(screen) && !matches!(screen.folder, Slot::Searching { .. })
    });
    run.relaunch();
    assert!(run.launcher.close().is_some());
    assert_eq!(fixture.saved_game(), Some(resolve(&typed)));
}

/// A setting whose save failed is only in this window: Relaunch says so and stays, and closes once
/// it could be saved.
#[test]
fn relaunch_keeps_the_window_while_a_change_cannot_be_saved() {
    let fixture = Fixture::new();
    let new_bytes = script("new");
    let list = fixture.offer("0.2.0", &new_bytes);
    let mut run = start_and_replace(&fixture, &list, |_| {});
    let blocker = fixture.folders.config.join("settings.json.tmp");
    fs::create_dir_all(blocker.join("in the way")).expect("take the temporary name of a save");
    run.handle(Event::StartMaximized(true));
    run.relaunch_refused();
    run.until("why Relaunch stays", |screen| {
        notice(screen).is_some_and(|notice| notice.failed && notice.enabled)
    });
    assert!(!fixture.settings().start_maximized);

    fs::remove_dir_all(&blocker).expect("give the name back");
    run.relaunch();
    assert!(run.launcher.close().is_some());
    assert!(fixture.settings().start_maximized);
}

/// What the person asked for and a closed window would lose the outcome of, such as the switch to
/// saves of a build's own, whose setting is saved only once its answer is in.
#[test]
fn relaunch_waits_for_work_whose_outcome_a_closed_window_loses() {
    let fixture = Fixture::new();
    let list = fixture.offer("0.2.0", b"new");
    let parts = fixture.parts(&list, fixture.door());
    let mut worker = Worker::new(parts, Box::new(|_| {}), mpsc::channel().0);
    assert_eq!(worker.relaunch_waits(), None);
    worker.saves.writing = true;
    assert_eq!(worker.relaunch_waits(), Some(RelaunchWait::Finishing));
    worker.saves.writing = false;
    worker.exporting = Some(1);
    assert_eq!(worker.relaunch_waits(), Some(RelaunchWait::Finishing));
    worker.exporting = None;
    worker.importing = Some(1);
    assert_eq!(worker.relaunch_waits(), Some(RelaunchWait::Finishing));
    worker.importing = None;
    worker.steam.working = true;
    assert_eq!(worker.relaunch_waits(), Some(RelaunchWait::Finishing));
}

/// A game started outside keeps the window from closing even for a click that comes before the
/// window has noticed the game. Relaunch is dimmed then with a line saying what it waits for, and
/// lights up by itself once the game ends.
#[test]
fn relaunch_waits_while_an_outside_game_runs_and_lights_up_when_it_ends() {
    let fixture = Fixture::new();
    let new_bytes = script("new");
    let list = fixture.offer("0.2.0", &new_bytes);
    let mut run = start_and_replace(&fixture, &list, |_| {});

    // A game started outside holds the data folder's lock.
    fs::create_dir_all(&fixture.folders.data).expect("make the data folder");
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(fixture.folders.data.join("game.lock"))
        .expect("open the game's lock");
    lock.lock().expect("hold the game's lock");
    run.relaunch_refused();
    run.until("Relaunch waits", is_dimmed);

    // The game ends: the button lights up by itself.
    drop(lock);
    run.until("Relaunch lights up", is_lit);
    run.relaunch();
    assert!(run.launcher.close().is_some());
}

/// Gets a game ready until a file `go` lies in the data folder.
#[cfg(target_os = "linux")]
fn blocked_prepare(
    data: &DataFolder,
    _files: &Files,
    _host: &SetupHost,
    cancel: &Cancel,
    _progress: &mut dyn FnMut(crate::engine::setup::Event),
) -> Result<Ready, SetupError> {
    let _written = fs::write(data.path().join("preparing"), b"");
    let go = data.path().join("go");
    while !go.exists() && !cancel.is_cancelled() {
        thread::sleep(Duration::from_millis(20));
    }
    Err(SetupError::Cancelled)
}

/// While Play gets the game ready, Relaunch waits with its line and lights up when the job ends.
#[cfg(target_os = "linux")]
#[test]
fn relaunch_waits_while_the_game_gets_ready_and_lights_up_when_it_ends() {
    let fixture = Fixture::new();
    let new_bytes = script("new");
    let list = fixture.offer("0.2.0", &new_bytes);
    let mut run = start_and_replace(&fixture, &list, |parts| {
        parts.prepare = blocked_prepare;
    });

    run.handle(Event::Play);
    run.until("Relaunch waits for the game", |screen| {
        is_dimmed(screen) && matches!(screen.stage, Stage::Getting(_))
    });
    wait_until("the game's preparation began", || {
        fixture.folders.data.join("preparing").exists()
    });
    fs::write(fixture.folders.data.join("go"), b"").expect("let the preparation end");
    run.until("Relaunch lights up", is_lit);
}

/// A stand-in host whose first connection waits until the download is cancelled, then serves
/// `bytes` on the next one.
struct SlowOnce {
    door: SocketAddr,
    /// The first connection is there. A cancel before it would leave the hold to the next one.
    is_held: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl SlowOnce {
    fn new(bytes: Vec<u8>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind the stand-in host");
        listener
            .set_nonblocking(true)
            .expect("a non-blocking listener");
        let door = listener.local_addr().expect("its address");
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let is_held = Arc::new(AtomicBool::new(false));
        let holds = Arc::clone(&is_held);
        let thread = thread::Builder::new()
            .name("slow host".to_owned())
            .spawn(move || {
                let mut served = 0_u8;
                while !stopped.load(Ordering::SeqCst) && served < 2 {
                    let Ok((mut stream, _)) = listener.accept() else {
                        thread::sleep(Duration::from_millis(5));
                        continue;
                    };
                    holds.store(true, Ordering::SeqCst);
                    let _blocking = stream.set_nonblocking(false);
                    let _timeout = stream.set_read_timeout(Some(Duration::from_millis(50)));
                    let mut buffer = [0_u8; 1024];
                    let mut request = Vec::new();
                    loop {
                        match stream.read(&mut buffer) {
                            Ok(0) => break,
                            Ok(read) => {
                                request.extend_from_slice(&buffer[..read]);
                                if request.windows(4).any(|window| window == b"\r\n\r\n") {
                                    break;
                                }
                            }
                            Err(error)
                                if matches!(
                                    error.kind(),
                                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                                ) => {}
                            Err(_) => break,
                        }
                    }
                    if served == 0 {
                        // Hold the answer until the client gives up, then take the next try.
                        loop {
                            if stopped.load(Ordering::SeqCst) {
                                return;
                            }
                            match stream.read(&mut buffer) {
                                Ok(0) => break,
                                Ok(_) => {}
                                Err(error)
                                    if matches!(
                                        error.kind(),
                                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                                    ) => {}
                                Err(_) => break,
                            }
                        }
                        served = 1;
                    } else {
                        let head = format!(
                            "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
                            bytes.len()
                        );
                        let _head = stream.write_all(head.as_bytes());
                        let _bytes = stream.write_all(&bytes);
                        let _flushed = stream.flush();
                        break;
                    }
                }
            })
            .expect("start the slow host");
        Self {
            door,
            is_held,
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for SlowOnce {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            drop(thread.join());
        }
    }
}

/// A close while the replacement writes stops it before the swap: the old launcher stays whole at
/// its path and the run's files are cleaned away. The file is 64 MB so that the close mostly lands
/// while the write is still under way; one launcher lies whole at the path either way.
#[test]
fn closing_the_window_while_the_replacement_writes_leaves_a_whole_launcher() {
    let fixture = Fixture::new();
    let mut new_bytes = script("new");
    new_bytes.resize(64 << 20, b'\n');
    let old_bytes = fs::read(&fixture.launcher).expect("the old launcher");
    let list = fixture.offer("0.2.0", &new_bytes);
    let running = Running::at(&fixture.launcher).expect("the running file");
    let mut run = fixture.start(&list, Some(running), |_| {});
    run.until("the offer", |screen| {
        notice(screen).and_then(offered).is_some()
    });
    run.get();
    wait_until("the new file beside the old one", || {
        fixture.temp_path().exists()
    });
    assert!(run.launcher.close().is_none(), "closed without Relaunch");
    wait_until("the stopped replacement let go", || {
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(fixture.lock_path())
            .is_ok_and(|file| file.try_lock().is_ok())
    });
    let bytes = fs::read(&fixture.launcher).expect("a launcher at the path");
    // On a fast disk the swap can come before the close: the new launcher is whole then, and the
    // old one waits beside it for the first start. Never print these 64 MB.
    if bytes == new_bytes {
        assert!(fixture.record_path().exists(), "nothing names the backup");
        assert!(
            fs::read(fixture.backup_path()).expect("the backup") == old_bytes,
            "the backup is not the old launcher"
        );
        return;
    }
    assert!(
        bytes == old_bytes,
        "neither launcher lies whole at the path"
    );
    // A scanner on Windows can hold the new file for longer than the replacement waits: its record
    // stays then, and the next start removes both.
    if cfg!(windows) && fixture.temp_path().exists() {
        assert!(fixture.record_path().exists(), "nothing names the leftover");
        let running = Running::at(&fixture.launcher).expect("the running file");
        let _next = fixture.start(&list, Some(running), |_| {});
        wait_until("the next start removed the leftover", || {
            !fixture.temp_path().exists() && !fixture.record_path().exists()
        });
    }
    assert!(!fixture.record_path().exists());
    assert_eq!(fixture.names(), vec![app_name().to_owned()]);
}

/// A close while a download is under way cancels it and does not wait for the server.
#[test]
fn closing_the_window_during_a_download_ends_at_once() {
    let fixture = Fixture::new();
    let new_bytes = script("new");
    let slow = SlowOnce::new(new_bytes.clone());
    let name = server_name("0.2.0");
    let list = offer_list(11, "0.2.0", "It flies.", &name, &new_bytes).to_string();
    let running = Running::at(&fixture.launcher).expect("the running file");
    let mut run = fixture.start_with_door(&list, Some(running), slow.door, |_| {});
    run.until("the offer", |screen| {
        notice(screen).is_some_and(|notice| gets(notice, &new_bytes))
    });
    run.get();
    run.until("the download", |screen| {
        notice(screen).is_some_and(|notice| notice.action == LauncherAction::Cancel)
    });
    wait_until("the download reached the host", || {
        slow.is_held.load(Ordering::SeqCst)
    });
    let start = Instant::now();
    assert!(run.launcher.close().is_none(), "closed without Relaunch");
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "the close waited for the slowed server: {:?}",
        start.elapsed()
    );
    wait_until("the cancelled replacement let go", || {
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(fixture.lock_path())
            .is_ok_and(|file| file.try_lock().is_ok())
    });
    assert_eq!(
        fs::read(&fixture.launcher).expect("the old launcher"),
        script("old")
    );
    assert!(!fixture.record_path().exists());
    assert_eq!(fixture.names(), vec![app_name().to_owned()]);
}

/// Cancel, a changed offer, a second launcher and a folder without write permission each
/// leave the old program running with their own sentence, no error for a cancel, and the button
/// works again where trying again helps.
#[test]
fn each_failure_leaves_the_old_launcher_and_its_own_sentence() {
    let new_bytes = script("new");
    let mut lines = Vec::new();

    // Cancel: the download stalls, CANCEL stops it, nothing is shown as an error and the offer
    // stands again; a second click downloads and replaces.
    {
        let fixture = Fixture::new();
        let old = fs::read(&fixture.launcher).expect("the old launcher");
        let slow = SlowOnce::new(new_bytes.clone());
        let name = server_name("0.2.0");
        let list = offer_list(11, "0.2.0", "It flies.", &name, &new_bytes).to_string();
        let running = Running::at(&fixture.launcher).expect("the running file");
        let mut run = fixture.start_with_door(&list, Some(running), slow.door, |_| {});
        run.until("the offer", |screen| {
            notice(screen).is_some_and(|notice| gets(notice, &new_bytes))
        });
        run.get();
        run.until("the download", |screen| {
            notice(screen).is_some_and(|notice| notice.action == LauncherAction::Cancel)
        });
        wait_until("the download reached the host", || {
            slow.is_held.load(Ordering::SeqCst)
        });
        run.handle(Event::CancelLauncher);
        let cancelled = run.until("the cancelled offer", |screen| {
            notice(screen).is_some_and(|notice| gets(notice, &new_bytes))
        });
        let cancelled_notice = notice(&cancelled).expect("the notice");
        assert!(
            !cancelled_notice.failed,
            "a cancelled download shows no error"
        );
        assert!(cancelled_notice.line.is_none());
        assert_eq!(fs::read(&fixture.launcher).expect("the old launcher"), old);
        assert!(!fixture.record_path().exists());
        assert_eq!(fixture.names(), vec![app_name().to_owned()]);
        // The button works again: the next try downloads from the stand-in and replaces.
        run.get();
        let done = run.until("the replacement", |screen| {
            notice(screen).is_some_and(|notice| notice.action == LauncherAction::Relaunch)
        });
        assert!(notice(&done).is_some());
        assert_eq!(
            fs::read(&fixture.launcher).expect("the new launcher"),
            new_bytes
        );
    }

    // A changed offer: another launcher took a newer list, and this one already knows it when the
    // click on the old offer's button comes in. The click names the old offer, so nothing is
    // downloaded, the new offer is shown with a line that it changed, and its button works.
    {
        let fixture = Fixture::new();
        let old = fs::read(&fixture.launcher).expect("the old launcher");
        let first = script("first");
        let second = script("second");
        let first_name = server_name("0.2.0");
        let second_name = server_name("0.3.0");
        fixture.host.put(&first_name, &first);
        fixture.host.put(&second_name, &second);
        let list1 = offer_list(11, "0.2.0", "It flies.", &first_name, &first).to_string();
        let list2 = offer_list(12, "0.3.0", "It soars.", &second_name, &second).to_string();
        let running = Running::at(&fixture.launcher).expect("the running file");
        let mut run = fixture.start(&list1, Some(running), |_| {});
        run.until("the offer", |screen| {
            notice(screen).is_some_and(|notice| gets(notice, &first))
        });
        // Another window takes the newer list.
        let mut lists = Lists::open_from(&fixture.folders.config, &fixture.key.public, &list1)
            .expect("the list");
        let signature = fixture.key.sign(list2.as_bytes());
        lists
            .accept(list2.as_bytes(), &signature)
            .expect("the newer list is taken");
        run.launcher.came_to_front();
        run.until("the newer offer", |screen| {
            notice(screen).is_some_and(|notice| gets(notice, &second) && !notice.failed)
        });
        run.handle(click_on("0.2.0", &first));
        let changed = run.until("the changed offer", |screen| {
            notice(screen).is_some_and(|notice| {
                notice.failed && gets(notice, &second) && notice.version.as_deref() == Some("0.3.0")
            })
        });
        let line = failed_line(&changed);
        assert_eq!(
            fixture.host.paths(),
            Vec::<String>::new(),
            "nothing was downloaded"
        );
        assert_eq!(fs::read(&fixture.launcher).expect("the old launcher"), old);
        assert!(!fixture.record_path().exists());
        lines.push(line);
        // The new offer's button works.
        run.get();
        let done = run.until("the replacement", |screen| {
            notice(screen).is_some_and(|notice| notice.action == LauncherAction::Relaunch)
        });
        assert_eq!(
            notice(&done).expect("the notice").version.as_deref(),
            Some("0.3.0")
        );
        assert_eq!(
            fs::read(&fixture.launcher).expect("the new launcher"),
            second
        );
    }

    // A second launcher holds the update lock: the click says so, the button comes back, and once
    // the lock is let go the same click replaces.
    {
        let fixture = Fixture::new();
        let old = fs::read(&fixture.launcher).expect("the old launcher");
        let list = fixture.offer("0.2.0", &new_bytes);
        let running = Running::at(&fixture.launcher).expect("the running file");
        let mut run = fixture.start(&list, Some(running), |_| {});
        run.until("the offer", |screen| {
            notice(screen).is_some_and(|notice| gets(notice, &new_bytes))
        });
        let lock_file = fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(fixture.lock_path())
            .expect("open the update lock");
        lock_file.lock().expect("hold the update lock");
        run.get();
        let refused = run.until("the second launcher", |screen| {
            notice(screen).is_some_and(|notice| notice.failed)
        });
        assert!(notice(&refused).is_some_and(|notice| gets(notice, &new_bytes)));
        assert_eq!(
            fixture.host.paths(),
            Vec::<String>::new(),
            "nothing was downloaded"
        );
        assert_eq!(fs::read(&fixture.launcher).expect("the old launcher"), old);
        lines.push(failed_line(&refused));
        drop(lock_file);
        run.get();
        let done = run.until("the replacement", |screen| {
            notice(screen).is_some_and(|notice| notice.action == LauncherAction::Relaunch)
        });
        assert!(notice(&done).is_some());
        assert_eq!(
            fs::read(&fixture.launcher).expect("the new launcher"),
            new_bytes
        );
    }

    // A folder without write permission: said as its own failure, and after the permission comes
    // back the button replaces.
    #[cfg(unix)]
    {
        let fixture = Fixture::new();
        let old = fs::read(&fixture.launcher).expect("the old launcher");
        let list = fixture.offer("0.2.0", &new_bytes);
        let running = Running::at(&fixture.launcher).expect("the running file");
        let mut run = fixture.start(&list, Some(running), |_| {});
        run.until("the offer", |screen| {
            notice(screen).is_some_and(|notice| gets(notice, &new_bytes))
        });
        fs::set_permissions(&fixture.app, fs::Permissions::from_mode(0o555))
            .expect("close the launcher folder to writes");
        run.get();
        let refused = run.until("the read-only folder", |screen| {
            notice(screen).is_some_and(|notice| notice.failed)
        });
        assert!(notice(&refused).is_some_and(|notice| gets(notice, &new_bytes)));
        assert_eq!(
            fixture.host.paths(),
            Vec::<String>::new(),
            "nothing was downloaded"
        );
        assert_eq!(fs::read(&fixture.launcher).expect("the old launcher"), old);
        lines.push(failed_line(&refused));
        fs::set_permissions(&fixture.app, fs::Permissions::from_mode(0o755))
            .expect("let the launcher folder be written again");
        run.get();
        let done = run.until("the replacement", |screen| {
            notice(screen).is_some_and(|notice| notice.action == LauncherAction::Relaunch)
        });
        assert!(notice(&done).is_some());
        assert_eq!(
            fs::read(&fixture.launcher).expect("the new launcher"),
            new_bytes
        );
    }

    // Each failure had its own sentence.
    let mut unique = lines.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), lines.len(), "{lines:?}");
    assert!(lines.iter().all(|line| !line.is_empty()));
}

/// A package install shows the version and its news, no button, and a line naming the
/// package manager or "your package manager".
#[test]
fn a_package_install_names_its_manager_with_no_button() {
    let fixture = Fixture::new();
    let new_bytes = script("new");
    let name = server_name("0.2.0");
    fixture.host.put(&name, &new_bytes);
    let list = offer_list(11, "0.2.0", "It flies.", &name, &new_bytes).to_string();

    // A file in a package's place: a system path on Unix, a "Program Files" folder on Windows.
    #[cfg(unix)]
    let package_path = PathBuf::from("/usr/bin/env");
    #[cfg(windows)]
    let package_path = {
        let folder = fixture.app.join("Program Files");
        fs::create_dir_all(&folder).expect("make the package folder");
        let path = folder.join("sixstar.exe");
        write_launcher(&path, &script("old"));
        path
    };
    let running = Running::at(&package_path).expect("the package's file");
    let expected = match running.installation() {
        Installation::Package { manager, .. } => manager.map(|manager| manager.name().to_owned()),
        other => panic!("not a package install: {other:?}"),
    };
    let mut run = fixture.start(&list, Some(running), |_| {});
    let shown = run.until("the package notice", |screen| {
        notice(screen).is_some_and(|notice| notice.action == LauncherAction::None)
            && screen.check_answered
    });
    let package_notice = notice(&shown).expect("the notice").clone();
    assert_eq!(package_notice.version.as_deref(), Some("0.2.0"));
    assert_eq!(package_notice.news, "It flies.");
    assert!(!package_notice.failed);
    assert!(package_notice.enabled);
    let line = package_notice
        .line
        .expect("a line names the package manager");
    match expected {
        Some(manager) => assert!(line.contains(&manager), "{manager}: {line}"),
        None => assert!(line.contains("your package manager"), "{line}"),
    }
    // There is no button: asking to download does nothing.
    run.handle(click_on("0.2.0", &new_bytes));
    assert!(run.during(Duration::from_millis(300)).iter().all(|screen| {
        notice(screen).is_some_and(|notice| notice.action == LauncherAction::None && !notice.failed)
    }));
    assert_eq!(fixture.host.paths(), Vec::<String>::new());
    assert!(!fixture.record_path().exists());
}

/// A development build shows no notice, neither on the Updates page nor beside Play.
#[test]
fn a_development_build_is_offered_nothing() {
    let fixture = Fixture::new();
    let new_bytes = script("new");
    let target = fixture.root.path().join("target");
    let debug = target.join("debug");
    fs::create_dir_all(&debug).expect("make the build folder");
    fs::write(
        target.join("CACHEDIR.TAG"),
        b"Signature: 8a477f597d28d172789f06886806bc55",
    )
    .expect("mark the cargo folder");
    let binary = debug.join("sixstar");
    write_launcher(&binary, &script("old"));
    let list = fixture.offer("0.2.0", &new_bytes);
    let running = Running::at(&binary).expect("the development build");
    assert!(matches!(
        running.installation(),
        Installation::Development { .. }
    ));
    let mut run = fixture.start(&list, Some(running), |_| {});
    let shown = run.until("the checked screen", |screen| {
        screen.check_answered && screen.stage == Stage::Ready
    });
    assert!(notice(&shown).is_none(), "{:?}", notice(&shown));
    assert!(!matches!(shown.stage, Stage::Advised(_)));
    run.handle(click_on("0.2.0", &new_bytes));
    assert!(
        run.during(Duration::from_millis(300))
            .iter()
            .all(|screen| notice(screen).is_none())
    );
    assert!(!fixture.record_path().exists());
}

/// An unclear installation keeps today's download into the download folder.
#[test]
fn an_unclear_installation_keeps_todays_download_copy() {
    let fixture = Fixture::new();
    let new_bytes = script("new");
    // A second hard link makes the running file unclear.
    let linked = fixture.app.join("linked");
    fs::hard_link(&fixture.launcher, &linked).expect("a second hard link");
    let name = server_name("0.2.0");
    let mut list = offer_list(11, "0.2.0", "It flies.", &name, &new_bytes);
    // An address nothing answers at, as the copy into the download folder uses today's fetch.
    list["launcher"]["files"][0]["file"]["addresses"] =
        json!([format!("https://127.0.0.1/{name}")]);
    let list = list.to_string();
    let running = Running::at(&fixture.launcher).expect("the running file");
    assert!(matches!(
        running.installation(),
        Installation::Unclear { .. }
    ));
    let mut run = fixture.start(&list, Some(running), |_| {});
    let offer = run.until("the offer", |screen| {
        notice(screen).is_some_and(|notice| gets(notice, &new_bytes))
    });
    assert!(notice(&offer).is_some_and(|notice| notice.line.is_none()));
    run.get();
    // Today's copy starts its download with CANCEL, then says why it failed; no replacement runs.
    let downloading = run.until("the download", |screen| {
        notice(screen).is_some_and(|notice| notice.action == LauncherAction::Cancel)
    });
    assert!(notice(&downloading).is_some_and(|notice| notice.line.is_some()));
    let failed = run.until("the failed download", |screen| {
        notice(screen).is_some_and(|notice| notice.failed)
    });
    assert!(notice(&failed).is_some_and(|notice| gets(notice, &new_bytes)));
    assert_eq!(
        fs::read(&fixture.launcher).expect("the old launcher"),
        script("old")
    );
    assert!(!fixture.record_path().exists());
    assert!(!fixture.backup_path().exists());
}

/// The backup stays through a window closed without Relaunch, a window closed during the
/// opening and a window that never shows its first screen; it goes with the first usable state.
#[test]
fn a_backup_stays_until_the_first_screen_after_the_check() {
    let fixture = Fixture::new();
    let new_bytes = script("new");
    let _old_bytes = replaced(&fixture, &new_bytes);
    assert_eq!(
        fs::read(&fixture.launcher).expect("the new launcher"),
        new_bytes
    );
    assert!(fixture.backup_path().exists());
    assert!(fixture.record_path().exists());

    let list = fixture.offer("0.2.0", &new_bytes);

    // A window that closes before its first usable state retires nothing: here during the opening
    // (no page_shown ever reaches the worker).
    let running = Running::at(&fixture.launcher).expect("the running file");
    let mut closed_early = fixture.start(&list, Some(running), |_| {});
    closed_early.until("the window checked", |screen| {
        screen.check_answered && screen.stage != Stage::Checking
    });
    drop(closed_early);
    assert!(fixture.backup_path().exists());
    assert!(fixture.record_path().exists());

    // A window that never shows its first screen retires nothing either.
    let running = Running::at(&fixture.launcher).expect("the running file");
    let mut silent = fixture.start(&list, Some(running), |_| {});
    let checked = silent.until("the window checked", |screen| {
        screen.check_answered && screen.stage != Stage::Checking
    });
    assert!(checked.check_answered);
    drop(silent.during(Duration::from_millis(300)));
    assert!(fixture.backup_path().exists());
    assert!(fixture.record_path().exists());
    drop(silent);

    // The first usable state retires the backup and the record, once.
    let running = Running::at(&fixture.launcher).expect("the running file");
    let mut usable = fixture.start(&list, Some(running), |_| {});
    usable.until("the window checked", |screen| {
        screen.check_answered && screen.stage != Stage::Checking
    });
    assert!(
        fixture.backup_path().exists(),
        "the check alone retires nothing"
    );
    usable.launcher.page_shown();
    usable.launcher.page_shown();
    wait_until("the backup retired", || {
        !fixture.backup_path().exists() && !fixture.record_path().exists()
    });
    assert_eq!(
        fs::read(&fixture.launcher).expect("the new launcher"),
        new_bytes
    );
    assert_eq!(fixture.names(), vec![app_name().to_owned()]);
}

/// The window start cleans what a stopped replacement left before it offers anything, and what it
/// cannot clean goes into the log, never on the screen.
#[test]
fn the_window_start_cleans_a_stopped_update_before_offering() {
    // A replacement stopped before its swap: old bytes at the path, the new bytes under the
    // temporary name and the backup beside it.
    let fixture = Fixture::new();
    let new_bytes = script("new");
    let old_bytes = replaced(&fixture, &new_bytes);
    fs::write(&fixture.launcher, &old_bytes).expect("put the old bytes back at the path");
    fs::write(fixture.temp_path(), &new_bytes).expect("leave the temporary file");
    assert!(fixture.backup_path().exists());
    let list = fixture.offer("0.2.0", &new_bytes);
    let running = Running::at(&fixture.launcher).expect("the running file");
    let mut run = fixture.start(&list, Some(running), |_| {});
    // The offer is only made once the start finished cleaning.
    let shown = run.until("the offer", |screen| {
        notice(screen).is_some_and(|notice| gets(notice, &new_bytes))
    });
    assert!(notice(&shown).is_some());
    assert!(!fixture.temp_path().exists());
    assert!(!fixture.backup_path().exists());
    assert!(!fixture.record_path().exists());
    assert_eq!(
        fs::read(&fixture.launcher).expect("the old launcher"),
        old_bytes
    );
    drop(run);
}

#[cfg(unix)]
#[test]
fn what_the_window_start_cannot_clean_goes_to_the_log_not_the_screen() {
    let fixture = Fixture::new();
    let new_bytes = script("new");
    replaced(&fixture, &new_bytes);
    // A link at the recorded path is not a plain file: the cleanup leaves it and says so.
    let kept = fixture.app.join("kept");
    fs::write(&kept, &new_bytes).expect("write the new bytes elsewhere");
    fs::remove_file(&fixture.launcher).expect("remove the new file from the path");
    std::os::unix::fs::symlink(&kept, &fixture.launcher).expect("a link at the recorded path");
    let list = fixture.offer("0.2.0", &new_bytes);
    let running = Running::at(&fixture.launcher).expect("the running file");
    let mut run = fixture.start(&list, Some(running), |_| {});
    wait_until("the cleanup error was logged", || {
        fixture
            .logs
            .lock()
            .expect("the log")
            .iter()
            .any(|line| line.starts_with("the self-update start:"))
    });
    let shown = run.until("the screen after the start", |screen| {
        screen.check_answered && notice(screen).is_some()
    });
    let screen_text = format!("{shown:?}");
    assert!(
        !screen_text.contains("not one this launcher left"),
        "{screen_text}"
    );
    assert!(!matches!(shown.stage, Stage::Blocked(_)));
    assert!(notice(&shown).is_some_and(|notice| !notice.failed && notice.line.is_none()));
    assert!(fixture.backup_path().exists(), "the backup stays untouched");
    assert!(
        fixture.record_path().exists(),
        "the record stays for the next try"
    );
}

/// What the first usable state cannot do goes into the log, once, and not on the screen.
#[test]
fn the_first_usable_states_error_goes_to_the_log_once() {
    let fixture = Fixture::new();
    let new_bytes = script("new");
    replaced(&fixture, &new_bytes);
    // A record this launcher cannot read makes the first usable state fail.
    fs::write(fixture.record_path(), b"not a record").expect("corrupt the record");
    let list = fixture.offer("0.2.0", &new_bytes);
    let running = Running::at(&fixture.launcher).expect("the running file");
    let mut run = fixture.start(&list, Some(running), |_| {});
    let shown = run.until("the window checked", |screen| {
        screen.check_answered && screen.stage != Stage::Checking
    });
    run.launcher.page_shown();
    run.launcher.page_shown();
    wait_until("the error was logged", || {
        fixture
            .logs
            .lock()
            .expect("the log")
            .iter()
            .filter(|line| line.starts_with("the first usable state:"))
            .count()
            == 1
    });
    thread::sleep(Duration::from_millis(200));
    assert_eq!(
        fixture
            .logs
            .lock()
            .expect("the log")
            .iter()
            .filter(|line| line.starts_with("the first usable state:"))
            .count(),
        1,
        "first_usable_state is called once"
    );
    assert!(fixture.backup_path().exists());
    let text = format!("{shown:?}");
    assert!(!text.contains("cannot be read"), "{text}");
    assert!(notice(&shown).is_none_or(|notice| !notice.failed));
}

#[cfg(target_os = "linux")]
#[test]
fn a_full_disk_leaves_the_old_launcher_and_shows_its_sentence() {
    let new_bytes = padded_script("new", 3 << 20);
    let name = server_name("0.2.0");
    let host = Host::new();
    host.put(&name, &new_bytes);
    let key = Key::new();
    let list = offer_list(11, "0.2.0", "It flies.", &name, &new_bytes).to_string();
    let root = tempfile::tempdir().expect("a test folder");
    let run_root = root.path().join("run");
    let feed = root.path().join("feed");
    for folder in ["app", "config", "data", "game"] {
        fs::create_dir_all(run_root.join(folder)).expect("make the child's folders");
    }
    fs::create_dir_all(&feed).expect("make the feed folder");
    fs::write(feed.join("list.json"), &list).expect("write the list");
    fs::write(feed.join("key.pub"), &key.public).expect("write the key");
    let door: SocketAddr = host
        .address()
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .parse()
        .expect("the host's door");
    let mount = format!(
        "mount -t tmpfs -o size={SMALL_DISK} sixstar-test \"${{{ROOT_ENV}}}/app\" && exec \"$0\" \"$@\""
    );
    let mut command = std::process::Command::new("unshare");
    command
        .args(["--user", "--map-root-user", "--mount", "sh", "-c", &mount])
        .arg(std::env::current_exe().expect("the test program"))
        .args([
            "ui::launcher::self_update_tests::fills_the_window_on_a_small_disk",
            "--exact",
            "--ignored",
            "--nocapture",
        ])
        .env(ROOT_ENV, &run_root)
        .env(FEED_ENV, &feed)
        .env(DOOR_ENV, door.to_string());
    let output = command.output().expect("start the child");
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(target_os = "linux")]
const SMALL_DISK: u64 = 2 << 20;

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

#[cfg(target_os = "linux")]
#[test]
#[ignore = "started on a small disk by the test above"]
fn fills_the_window_on_a_small_disk() {
    let root = PathBuf::from(std::env::var(ROOT_ENV).expect("the test's root"));
    let feed = PathBuf::from(std::env::var(FEED_ENV).expect("the test's feed"));
    let door: SocketAddr = std::env::var(DOOR_ENV)
        .expect("the host's door")
        .parse()
        .expect("a socket address");
    let folders = Folders {
        config: root.join("config"),
        data: root.join("data"),
    };
    let game = root.join("game");
    fs::write(game.join("game.exe"), b"MZ").expect("write the game's exe");
    fs::write(game.join(find::CONFIG_FILE), b"<config/>").expect("write the game's config");
    let app = root.join("app");
    let launcher = app.join(app_name());
    write_launcher(&launcher, &script("old"));
    let list = fs::read_to_string(feed.join("list.json")).expect("read the list");
    let key = fs::read_to_string(feed.join("key.pub")).expect("read the key");
    let mut settings = Settings::default();
    settings.game_folder = Some(game.clone());
    settings.game_exe = Some(game.join("game.exe"));
    settings.daily_update_check = false;
    settings.save(&folders.config).expect("save the settings");
    let lists = Lists::open_from(&folders.config, &key, &list).expect("the list");
    let (told, events) = mpsc::channel();
    let updates = Arc::new(
        Updates::start_through_door(
            lists,
            &folders.config,
            None,
            false,
            Vec::new(),
            door,
            move |event| drop(told.send(event)),
        )
        .expect("the update thread"),
    );
    let log = Arc::new(Mutex::new(Vec::new()));
    let parts = parts_at(
        &root,
        folders.clone(),
        Arc::clone(&updates),
        Some(events),
        log,
    );
    let running = Some(Running::at(&launcher).expect("the running file"));
    let mut run = Run::of(|show| Launcher::start_with_running(parts, running, None, show));
    let gets_big = |screen: &Screen| {
        let offer = notice(screen).and_then(offered);
        offer.is_some_and(|offer| offer.size == 3 << 20)
    };
    run.until("the offer", gets_big);
    run.get();
    let refused = run.until("the full disk sentence", |screen| {
        notice(screen).is_some_and(|notice| notice.failed)
    });
    assert!(notice(&refused).is_some_and(|notice| notice.line.is_some()));
    assert!(gets_big(&refused), "the button comes back to try again");
    assert_eq!(
        fs::read(&launcher).expect("the old launcher"),
        script("old")
    );
    let mut names: Vec<String> = fs::read_dir(&app)
        .expect("the launcher folder")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    assert_eq!(names, vec![app_name().to_owned()]);
    assert!(!folders.config.join("self-update.json").exists());
}

/// A window that cannot open its settings offers no replacement and says what Play says there;
/// once the other window is gone and this one comes to the front, the offer, its button and the
/// sentence beside Play are back together.
#[test]
fn a_window_that_cannot_open_its_settings_offers_no_replacement() {
    let fixture = Fixture::new();
    let new_bytes = script("new");
    let list = fixture.offer("0.2.0", &new_bytes);
    let other = State::open(fixture.folders.clone()).expect("the other window");
    let running = Running::at(&fixture.launcher).expect("the running file");
    let mut run = fixture.start(&list, Some(running), |_| {});
    let blocked = "Another SixStar window is already open.";
    let refused = run.until("the refused notice", |screen| {
        screen.check_answered
            && screen.stage == Stage::Blocked(blocked.to_owned())
            && notice(screen).is_some()
    });
    let refused_notice = notice(&refused).expect("the notice");
    assert_eq!(refused_notice.version.as_deref(), Some("0.2.0"));
    assert_eq!(refused_notice.line.as_deref(), Some(blocked));
    assert!(!refused_notice.failed);
    assert!(refused_notice.enabled);
    assert_eq!(refused_notice.action, LauncherAction::None);
    // A click while the settings are held offers nothing and downloads nothing.
    run.handle(click_on("0.2.0", &new_bytes));
    assert!(run.during(Duration::from_millis(300)).iter().all(|screen| {
        notice(screen).is_some_and(|notice| notice.action == LauncherAction::None)
    }));
    assert_eq!(fixture.host.paths(), Vec::<String>::new());
    assert!(!fixture.record_path().exists());

    // The other window is gone: coming to the front opens the settings, and the notice and Play
    // change together.
    drop(other);
    run.launcher.came_to_front();
    let shown = run.until("the offer again", |screen| {
        notice(screen).is_some_and(|notice| gets(notice, &new_bytes))
    });
    let offer = notice(&shown).expect("the offer").clone();
    assert_eq!(offer.version.as_deref(), Some("0.2.0"));
    assert!(!offer.failed);
    assert!(offer.line.is_none());
    assert!(
        !matches!(shown.stage, Stage::Blocked(_)),
        "{:?}",
        shown.stage
    );
}

/// A window refused because another launcher holds its settings or its data folder asks again by
/// the worker's clock, without any focus change, and Play, the notice and a locked page come alive
/// together once the folders are free; a path typed meanwhile stays.
#[test]
fn a_window_refused_by_another_launcher_opens_when_the_folders_are_free() {
    // Holding the settings folder makes the start wait the config claim's closing grace (two
    // seconds) before it is refused; the clock the window asks again by is the test's own, never
    // waited for.
    let _clock = CLOCK_TEST.lock().expect("the clock test");
    for held_elsewhere in ["the settings", "the data folder"] {
        CLOCK_LATER.store(0, Ordering::SeqCst);
        let fixture = Fixture::new();
        let new_bytes = script("new");
        let list = fixture.offer("0.2.0", &new_bytes);
        let running = Running::at(&fixture.launcher).expect("the running file");
        let other = if held_elsewhere == "the settings" {
            State::open(fixture.folders.clone()).expect("the other window")
        } else {
            let folders = Folders {
                config: fixture.root.path().join("config2"),
                data: fixture.folders.data.clone(),
            };
            fixture
                .settings()
                .save(&folders.config)
                .expect("save the other settings");
            let mut other = State::open(folders).expect("the other window");
            other.judge().expect("the other window's data folder");
            other
        };
        let mut run = fixture.start(&list, Some(running), |parts| parts.clock = later_clock);
        let blocked = "Another SixStar window is already open.";
        let refused = run.until("the refused window", |screen| {
            screen.check_answered
                && screen.stage == Stage::Blocked(blocked.to_owned())
                && notice(screen).is_some()
        });
        let refused_notice = notice(&refused).expect("the notice");
        assert_eq!(refused_notice.line.as_deref(), Some(blocked));
        assert_eq!(refused_notice.action, LauncherAction::None);

        // A path typed while another window holds the folders is found and waits in this window.
        let typed = fixture.root.path().join("typed game");
        fs::create_dir_all(&typed).expect("make the typed game folder");
        fs::write(typed.join(find::CONFIG_FILE), b"<config/>").expect("write its config");
        fs::write(typed.join("game.exe"), b"MZ").expect("write its exe");
        run.handle(Event::Typed(Which::Folder, typed.clone()));
        run.until("the typed folder found", |screen| {
            screen
                .folder
                .path()
                .is_some_and(|path| resolve(path) == resolve(&typed))
        });

        // A page that needs the settings is locked too.
        run.handle(Event::ShowSection(Section::Sources));
        let locked = run.until("the locked Sources page", |screen| {
            screen.page == Page::Settings(Section::Sources)
                && screen.more.sources.locked.as_deref() == Some(blocked)
        });
        assert_eq!(
            notice(&locked).expect("the notice").action,
            LauncherAction::None
        );

        // The other window is gone; a message before the clock moves opens nothing.
        drop(other);
        run.handle(Event::OpenBuilds);
        let still = run.until("still refused before the clock", |screen| {
            screen.page == Page::Builds
        });
        assert_eq!(still.stage, Stage::Blocked(blocked.to_owned()));
        assert_eq!(
            notice(&still).expect("the notice").action,
            LauncherAction::None
        );

        // A second later the worker asks again by its clock, and Play, the notice and the locked
        // page come alive together; the typed path stays.
        CLOCK_LATER.store(1, Ordering::SeqCst);
        run.launcher.page_shown();
        let shown = run.until("the offer again", |screen| {
            notice(screen).is_some_and(|notice| gets(notice, &new_bytes))
        });
        let offer = notice(&shown).expect("the offer").clone();
        assert!(!offer.failed);
        assert!(offer.line.is_none());
        assert!(
            !matches!(shown.stage, Stage::Blocked(_)),
            "{:?}",
            shown.stage
        );
        assert_eq!(shown.more.sources.locked, None);
        assert_eq!(
            shown.folder.path().map(resolve),
            Some(resolve(&typed)),
            "the path typed meanwhile was typed over"
        );
        assert_eq!(fixture.saved_game(), Some(resolve(&typed)));
    }
}

/// A clear deletes what is left of downloads, so the replacement's download and a clear never run
/// side by side: each waits for the other and says so.
#[test]
fn the_replacements_download_and_a_clear_wait_for_each_other() {
    /// Every screen asks the clock, so holding this holds the launcher before its next event.
    static HOLD: Mutex<()> = Mutex::new(());
    fn held_day() -> SystemTime {
        let _until_let_go = HOLD.lock();
        test_day()
    }

    let fixture = Fixture::new();
    let new_bytes = script("new");
    let slow = SlowOnce::new(new_bytes.clone());
    let name = server_name("0.2.0");
    let list = offer_list(11, "0.2.0", "It flies.", &name, &new_bytes).to_string();
    let log = fixture.folders.data.join("logs/sixstar-run-000001.log");
    let write_log = || {
        fs::create_dir_all(log.parent().expect("a folder")).expect("make the logs folder");
        fs::write(&log, b"a run").expect("write a log");
    };
    write_log();
    let running = Running::at(&fixture.launcher).expect("the running file");
    let mut run = fixture.start_with_door(&list, Some(running), slow.door, |parts| {
        parts.clock = held_day;
    });
    run.handle(Event::ShowSection(Section::Storage));
    let is_free = |screen: &Screen| {
        screen.page == Page::Settings(Section::Storage)
            && !screen.storage.counting
            && screen.storage.clearing.is_none()
            && screen.storage.blocked.is_none()
    };
    let shown = |screen: &Screen| {
        notice(screen).map(|notice| (notice.line.clone(), notice.failed, notice.action.clone()))
    };
    let free = run.until("the offer is free", |screen| {
        is_free(screen) && matches!(shown(screen), Some((None, false, LauncherAction::Get(_))))
    });
    let Some((_, _, LauncherAction::Get(offer))) = shown(&free) else {
        unreachable!("waited for it");
    };

    // Both clicks wait in line before the clear begins, so its end comes after the second.
    let held = HOLD.lock();
    run.handle(Event::StartMaximized(true));
    run.handle(Event::ClearStorage(StorageClear::Logs));
    run.handle(Event::GetLauncher(offer.clone()));
    drop(held);
    let clearing = run.until("the clear", |screen| screen.storage.clearing.is_some());
    assert_eq!(
        shown(&clearing),
        Some((
            Some(words::LAUNCHER_WAITS.to_owned()),
            false,
            LauncherAction::None
        ))
    );
    let cleared = run.until("the end of the clear", |screen| {
        screen.storage.clearing.is_none()
    });
    assert_eq!(
        shown(&cleared),
        Some((None, false, LauncherAction::Get(offer.clone()))),
        "a download began beside the clear"
    );
    assert!(!log.exists());

    run.until("CLEAR is free again", is_free);
    write_log();
    run.handle(Event::GetLauncher(offer));
    let busy = run.until("the download", |screen| {
        shown(screen).is_some_and(|(_, _, action)| action == LauncherAction::Cancel)
    });
    assert_eq!(busy.storage.blocked.as_deref(), Some(words::STORAGE_BUSY));
    run.handle(Event::ClearStorage(StorageClear::Logs));
    run.handle(Event::CancelLauncher);
    run.until("the end of the download", |screen| {
        matches!(shown(screen), Some((_, false, LauncherAction::Get(_)))) && is_free(screen)
    });
    assert!(log.exists(), "a clear began beside the download");
}

/// A stand-in host that takes the first request and answers with `bytes` only once `go` is set,
/// so the test can act as the other window while this one's download waits.
struct ServeOnGo {
    door: SocketAddr,
    asked: Arc<AtomicBool>,
    go: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl ServeOnGo {
    fn new(bytes: Vec<u8>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind the stand-in host");
        listener
            .set_nonblocking(true)
            .expect("a non-blocking listener");
        let door = listener.local_addr().expect("its address");
        let asked = Arc::new(AtomicBool::new(false));
        let go = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let (asked_in, go_in, stop_in) = (Arc::clone(&asked), Arc::clone(&go), Arc::clone(&stop));
        let thread = thread::Builder::new()
            .name("serving host".to_owned())
            .spawn(move || {
                while !stop_in.load(Ordering::SeqCst) {
                    let Ok((mut stream, _)) = listener.accept() else {
                        thread::sleep(Duration::from_millis(5));
                        continue;
                    };
                    let _blocking = stream.set_nonblocking(false);
                    let _timeout = stream.set_read_timeout(Some(Duration::from_millis(50)));
                    let mut buffer = [0_u8; 1024];
                    let mut request = Vec::new();
                    loop {
                        match stream.read(&mut buffer) {
                            Ok(0) => break,
                            Ok(read) => {
                                request.extend_from_slice(&buffer[..read]);
                                if request.windows(4).any(|window| window == b"\r\n\r\n") {
                                    break;
                                }
                            }
                            Err(error)
                                if matches!(
                                    error.kind(),
                                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                                ) => {}
                            Err(_) => break,
                        }
                    }
                    asked_in.store(true, Ordering::SeqCst);
                    while !go_in.load(Ordering::SeqCst) && !stop_in.load(Ordering::SeqCst) {
                        thread::sleep(Duration::from_millis(5));
                    }
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
                        bytes.len()
                    );
                    let _head = stream.write_all(head.as_bytes());
                    let _bytes = stream.write_all(&bytes);
                    let _flushed = stream.flush();
                    break;
                }
            })
            .expect("start the serving host");
        Self {
            door,
            asked,
            go,
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for ServeOnGo {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            drop(thread.join());
        }
    }
}

/// The loser of two windows updating one file says the new version already lies at the path and
/// starts it through Relaunch, when the engine can tell the file as the listed one.
#[test]
fn the_loser_of_two_updates_is_told_the_new_version_is_here_and_relaunches_it() {
    let fixture = Fixture::new();
    let new_bytes = launching_script(&fixture.report);
    let name = server_name("0.2.0");
    let list = offer_list(11, "0.2.0", "It flies.", &name, &new_bytes).to_string();
    let server = ServeOnGo::new(new_bytes.clone());
    let running = Running::at(&fixture.launcher).expect("the running file");
    let mut run = fixture.start_with_door(&list, Some(running), server.door, |_| {});
    run.until("the offer", |screen| {
        notice(screen).is_some_and(|notice| gets(notice, &new_bytes))
    });
    run.get();
    wait_until("the download reached the host", || {
        server.asked.load(Ordering::SeqCst)
    });
    // The other window's update finished first and put the listed file at the path.
    fs::remove_file(&fixture.launcher).expect("take the old launcher away");
    write_launcher(&fixture.launcher, &new_bytes);
    server.go.store(true, Ordering::SeqCst);

    let listed = run.until("the update already at the path", |screen| {
        notice(screen).is_some_and(|notice| notice.action == LauncherAction::Relaunch)
    });
    let updated = notice(&listed).expect("the notice");
    assert_eq!(updated.version.as_deref(), Some("0.2.0"));
    assert!(!updated.failed);
    assert!(updated.line.is_none());
    assert!(updated.enabled);
    assert!(
        fixture.record_path().exists(),
        "the record Relaunch starts the listed file by"
    );
    assert_eq!(
        fs::read(&fixture.launcher).expect("the listed file"),
        new_bytes
    );

    run.relaunch();
    let relaunch = run.launcher.close().expect("closed for Relaunch");
    relaunch.start().expect("the new file starts");
    wait_until("the new program started", || fixture.report.exists());

    // A file that is not the listed update leaves the window told to close it and start SixStar
    // again, with no button and no record.
    let fixture = Fixture::new();
    let new_bytes = script("new");
    let foreign = script("foreign");
    let name = server_name("0.2.0");
    let list = offer_list(11, "0.2.0", "It flies.", &name, &new_bytes).to_string();
    let server = ServeOnGo::new(new_bytes.clone());
    let running = Running::at(&fixture.launcher).expect("the running file");
    let mut run = fixture.start_with_door(&list, Some(running), server.door, |_| {});
    run.until("the offer", |screen| {
        notice(screen).is_some_and(|notice| gets(notice, &new_bytes))
    });
    run.get();
    wait_until("the download reached the host", || {
        server.asked.load(Ordering::SeqCst)
    });
    fs::remove_file(&fixture.launcher).expect("take the old launcher away");
    write_launcher(&fixture.launcher, &foreign);
    server.go.store(true, Ordering::SeqCst);
    let refused = run.until("the foreign file", |screen| {
        notice(screen).is_some_and(|notice| notice.failed)
    });
    let notice = notice(&refused).expect("the notice");
    assert_eq!(
        notice.line.as_deref(),
        Some("The SixStar file was moved or replaced. Close this window and start SixStar again.")
    );
    assert_eq!(notice.news, words::NOT_REPLACED);
    assert_eq!(notice.action, LauncherAction::None);
    assert!(!fixture.record_path().exists());
    assert_eq!(
        fs::read(&fixture.launcher).expect("the foreign file"),
        foreign
    );
}

/// A relaunch sets the closing flag as soon as the launcher decides on it: from then on a second
/// start is told `no`.
#[test]
fn a_relaunch_sets_the_closing_flag() {
    let fixture = Fixture::new();
    let new_bytes = launching_script(&fixture.report);
    let list = fixture.offer("0.2.0", &new_bytes);
    let running = Some(Running::at(&fixture.launcher).expect("the running file"));
    let closing = Arc::new(AtomicBool::new(false));
    let answering = Answering {
        closing: Arc::clone(&closing),
        front: Arc::new(|_| Some(true)),
    };
    let parts = fixture.parts(&list, fixture.door());
    let mut run =
        Run::of(|show| Launcher::start_with_running(parts, running, Some(answering), show));
    run.until("the offer", |screen| {
        notice(screen).and_then(offered).is_some()
    });
    run.get();
    run.until("the updated notice", |screen| {
        notice(screen).is_some_and(|notice| notice.action == LauncherAction::Relaunch)
    });
    assert!(
        !closing.load(Ordering::SeqCst),
        "the window answered before Relaunch"
    );
    run.relaunch();
    assert!(
        closing.load(Ordering::SeqCst),
        "a relaunch left the closing flag clear"
    );
}
