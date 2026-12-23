//! The window half of self-updating SixStar: SW-1 to SW-6, driven through the launcher's worker on
//! a stand-in program in a folder of the test's own. Nothing here replaces or starts the test
//! program itself, and no path outside the test's folders is written.

use std::fs;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

use aws_lc_rs::digest;
use serde_json::{Value, json};

use super::{Launcher, Parts, test_day, test_person};
use crate::engine::builds::{InstallError, LookupError};
#[cfg(target_os = "linux")]
use crate::engine::fetch::Cancel;
use crate::engine::find;
#[cfg(target_os = "linux")]
use crate::engine::hardware::Sandbox;
use crate::engine::hardware::{Card, Driver, DriverId, Kind as CardKind, Maker, Needs, Report};
use crate::engine::launch;
use crate::engine::list::Lists;
use crate::engine::setup::SetupError;
#[cfg(target_os = "linux")]
use crate::engine::setup::{Files, Host as SetupHost, Ready};
use crate::engine::state::{DataFolder, Folders, Settings};
use crate::engine::update::tests::{Host, Key};
use crate::engine::update::{Event as UpdateEvent, Installation, Running, Updates};
use crate::ui::Portal;
#[cfg(target_os = "linux")]
use crate::ui::screen::Page;
#[cfg(target_os = "linux")]
use crate::ui::screen::Section;
use crate::ui::screen::{Event, LauncherAction, NewLauncher, Screen, Stage};

const BUILT_IN: &str = include_str!("../../../src/engine/list/built-in.json");
const WAIT: Duration = Duration::from_secs(30);
const SYSTEM_NAME: &str = if cfg!(target_os = "linux") {
    "linux"
} else {
    "windows"
};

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
        check: Arc::new(|_: &Needs| Report {
            cards: Vec::new(),
            card: Some(card()),
            wayland: None,
            memory: None,
            threads: Some(16),
            display: None,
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
        let updates = Arc::new(updates);
        let mut parts = parts_at(
            self.root.path(),
            self.folders.clone(),
            Arc::clone(&updates),
            Some(events),
            Arc::clone(&self.logs),
        );
        change(&mut parts);
        let (sender, screens) = mpsc::channel();
        let launcher = match running {
            Some(running) => Launcher::start_with_running(parts, running, move |screen| {
                drop(sender.send(screen));
            }),
            None => Launcher::start(parts, move |screen| {
                drop(sender.send(screen));
            }),
        }
        .expect("start the launcher");
        Run {
            launcher,
            screens,
            last: None,
        }
    }
}

struct Run {
    launcher: Launcher,
    screens: mpsc::Receiver<Screen>,
    last: Option<Screen>,
}

impl Run {
    fn handle(&mut self, event: Event) {
        self.launcher.handle(event);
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

fn wait_until(what: &str, done: impl Fn() -> bool) {
    let end = Instant::now() + WAIT;
    while !done() {
        assert!(Instant::now() < end, "{what}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn failed_line(screen: &Screen) -> String {
    let notice = notice(screen).expect("a notice");
    assert!(notice.failed, "the line stands as a failure");
    notice.line.clone().expect("a failed line")
}

/// Starts the window on the offer, waits for the system check's answer, clicks through the
/// replacement and gives the run with the updated notice shown.
fn start_and_replace(
    fixture: &Fixture,
    list: &str,
    change: impl FnOnce(&mut Parts),
) -> (Run, String) {
    let running = Running::at(&fixture.launcher).expect("the running file");
    let mut run = fixture.start(list, Some(running), change);
    let shown = run.until("the offer", |screen| {
        notice(screen).is_some_and(|notice| matches!(notice.action, LauncherAction::Get(_)))
    });
    let sentence = notice(&shown).expect("the offer").sentence.clone();
    run.until("the offer beside Play", |screen| {
        screen.stage == Stage::Advised(sentence.clone())
    });
    run.handle(Event::GetLauncher);
    run.until("the updated notice", |screen| {
        notice(screen)
            .is_some_and(|notice| notice.action == LauncherAction::Relaunch && notice.enabled)
    });
    (run, sentence)
}

/// Drives the window's click through a replacement and closes the window without Relaunch.
fn replaced(fixture: &Fixture, new_bytes: &[u8]) -> Vec<u8> {
    let old = fs::read(&fixture.launcher).expect("the old launcher");
    let list = fixture.offer("0.2.0", new_bytes);
    let running = Running::at(&fixture.launcher).expect("the running file");
    let mut run = fixture.start(&list, Some(running), |_| {});
    run.until("the offer", |screen| {
        matches!(
            notice(screen).map(|notice| notice.action),
            Some(LauncherAction::Get(_))
        )
    });
    run.handle(Event::GetLauncher);
    run.until("the replacement", |screen| {
        matches!(
            notice(screen).map(|notice| notice.action),
            Some(LauncherAction::Relaunch)
        )
    });
    drop(run);
    old
}

/// SW-1, SW-2 (replaceable row) and SW-6: one click replaces the unit, her sentence follows with
/// Relaunch; the claim on the data folder is already given back when the new version opens, which
/// finds the same folders and settings; the backup goes with the first usable state.
#[test]
fn a_click_replaces_the_running_file_and_relaunch_opens_the_new_one() {
    let fixture = Fixture::new();
    let new_bytes = launching_script(&fixture.report);
    let old_bytes = fs::read(&fixture.launcher).expect("the old launcher");
    let size = len_u64(&new_bytes);
    let list = fixture.offer("0.2.0", &new_bytes);
    let running = Running::at(&fixture.launcher).expect("the running file");
    let mut run = fixture.start(&list, Some(running), |_| {});

    let shown = run.until("the offer", |screen| {
        notice(screen).is_some_and(|notice| notice.action == LauncherAction::Get(size))
    });
    let offer = notice(&shown).expect("the offer").clone();
    assert!(!offer.failed);
    assert!(offer.line.is_none());
    assert!(offer.enabled);
    assert!(offer.sentence.contains("0.2.0"));
    assert_eq!(shown.more.updates.launcher, env!("CARGO_PKG_VERSION"));
    let sentence = offer.sentence;
    let advised = run.until("the offer beside Play", |screen| {
        screen.stage == Stage::Advised(sentence.clone())
    });
    assert_eq!(
        notice(&advised).map(|notice| notice.sentence.as_str()),
        Some(sentence.as_str())
    );

    // Click: the percent line and CANCEL stand while it downloads.
    run.handle(Event::GetLauncher);
    let downloading = run.until("the download", |screen| {
        notice(screen).is_some_and(|notice| notice.action == LauncherAction::Cancel)
    });
    let percent = notice(&downloading).expect("the download");
    assert!(percent.line.is_some());
    assert!(!percent.failed);

    // After it: cloudy's words and Relaunch; the file is the signed bytes and the old is kept.
    let done = run.until("the updated notice", |screen| {
        notice(screen).is_some_and(|notice| notice.action == LauncherAction::Relaunch)
    });
    let updated = notice(&done).expect("the updated notice").clone();
    assert_eq!(
        updated.sentence,
        "SixStar updated to 0.2.0 successfully! Relaunch to use the new version."
    );
    assert!(!updated.failed);
    assert!(updated.line.is_none());
    assert!(updated.enabled);
    assert_eq!(done.more.updates.launcher, env!("CARGO_PKG_VERSION"));
    assert_eq!(done.stage, Stage::Advised(updated.sentence));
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

    // Relaunch starts the new program and closes the window.
    run.handle(Event::Relaunch);
    let closed = run.until("the window closed", |screen| screen.close);
    assert!(closed.close);
    wait_until("the new program started", || fixture.report.exists());
    assert_eq!(
        fs::read_to_string(&fixture.report)
            .expect("the marker")
            .trim(),
        "started"
    );

    // The claim is given back before the new version asks for it: while this window still lives,
    // the new version's window opens the same folders and settings, with no "in use" sentence.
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
    let saved = fixture.settings();
    assert!(
        saved.game_folder.as_deref().is_some_and(|game| {
            crate::engine::state::resolve(game) == crate::engine::state::resolve(&fixture.game)
        }),
        "{:?}",
        saved.game_folder
    );
    let data_folder = crate::engine::state::resolve(&fixture.folders.data);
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
    drop(second);
    drop(run);
}

/// SW-4: a game started outside dims Relaunch with a line saying what it waits for, and it lights
/// up by itself once the game ends; Relaunch then works.
#[test]
fn relaunch_waits_while_an_outside_game_runs_and_lights_up_when_it_ends() {
    let fixture = Fixture::new();
    let new_bytes = launching_script(&fixture.report);
    let list = fixture.offer("0.2.0", &new_bytes);
    let (mut run, _) = start_and_replace(&fixture, &list, |_| {});
    let ready = run.until("the updated notice", |screen| {
        notice(screen)
            .is_some_and(|notice| notice.action == LauncherAction::Relaunch && notice.enabled)
    });
    assert!(notice(&ready).is_some_and(|notice| notice.line.is_none()));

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
    let waited = run.until("Relaunch waits", |screen| {
        notice(screen).is_some_and(|notice| !notice.enabled && !notice.failed)
    });
    let waiting = notice(&waited).expect("the notice");
    assert_eq!(waiting.action, LauncherAction::Relaunch);
    assert!(waiting.line.is_some(), "a line says what it waits for");
    assert_eq!(
        waiting.sentence,
        "SixStar updated to 0.2.0 successfully! Relaunch to use the new version."
    );
    // A click while it waits does nothing: the window stays open.
    run.handle(Event::Relaunch);
    assert!(
        !run.during(Duration::from_millis(400))
            .iter()
            .any(|screen| screen.close)
    );

    // The game ends: the button lights up by itself.
    drop(lock);
    let lit = run.until("Relaunch lights up", |screen| {
        notice(screen).is_some_and(|notice| notice.enabled && notice.line.is_none())
    });
    assert_eq!(
        notice(&lit).map(|notice| notice.action),
        Some(LauncherAction::Relaunch)
    );

    run.handle(Event::Relaunch);
    run.until("the window closed", |screen| screen.close);
    wait_until("the new program started", || fixture.report.exists());
}

/// SW-4: while Play gets the game ready, Relaunch waits with its line and lights up when the job
/// ends.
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

#[cfg(target_os = "linux")]
#[test]
fn relaunch_waits_while_the_game_gets_ready_and_lights_up_when_it_ends() {
    let fixture = Fixture::new();
    let new_bytes = launching_script(&fixture.report);
    let list = fixture.offer("0.2.0", &new_bytes);
    let (mut run, _) = start_and_replace(&fixture, &list, |parts| {
        parts.prepare = blocked_prepare;
    });
    run.handle(Event::ShowSection(Section::Updates));
    run.until("the Updates page", |screen| {
        screen.page == Page::Settings(Section::Updates)
    });

    run.handle(Event::Play);
    let waited = run.until("Relaunch waits for the game", |screen| {
        notice(screen).is_some_and(|notice| !notice.enabled && !notice.failed)
            && matches!(screen.stage, Stage::Getting(_))
    });
    let waiting = notice(&waited).expect("the notice");
    assert_eq!(waiting.action, LauncherAction::Relaunch);
    assert!(waiting.line.is_some(), "a line says what it waits for");
    wait_until("the game's preparation began", || {
        fixture.folders.data.join("preparing").exists()
    });
    fs::write(fixture.folders.data.join("go"), b"").expect("let the preparation end");

    let lit = run.until("Relaunch lights up", |screen| {
        notice(screen).is_some_and(|notice| notice.enabled && notice.line.is_none())
    });
    assert_eq!(
        notice(&lit).map(|notice| notice.action),
        Some(LauncherAction::Relaunch)
    );
}

/// A stand-in host whose first connection waits until the download is cancelled, then serves
/// `bytes` on the next one.
struct SlowOnce {
    door: SocketAddr,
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
        let thread = thread::Builder::new()
            .name("slow host".to_owned())
            .spawn(move || {
                let mut served = 0_u8;
                while !stopped.load(Ordering::SeqCst) && served < 2 {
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

/// SW-3: cancel, a changed offer, a second launcher and a folder without write permission each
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
            notice(screen)
                .is_some_and(|notice| notice.action == LauncherAction::Get(len_u64(&new_bytes)))
        });
        run.handle(Event::GetLauncher);
        run.until("the download", |screen| {
            notice(screen).is_some_and(|notice| notice.action == LauncherAction::Cancel)
        });
        run.handle(Event::CancelLauncher);
        let cancelled = run.until("the cancelled offer", |screen| {
            notice(screen)
                .is_some_and(|notice| notice.action == LauncherAction::Get(len_u64(&new_bytes)))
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
        run.handle(Event::GetLauncher);
        let done = run.until("the replacement", |screen| {
            notice(screen).is_some_and(|notice| notice.action == LauncherAction::Relaunch)
        });
        assert!(notice(&done).is_some());
        assert_eq!(
            fs::read(&fixture.launcher).expect("the new launcher"),
            new_bytes
        );
    }

    // A changed offer: another launcher took a newer list; the click names the old offer, nothing
    // is downloaded, the new offer is shown with a line that it changed, and its button works.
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
            notice(screen)
                .is_some_and(|notice| notice.action == LauncherAction::Get(len_u64(&first)))
        });
        // Another window takes the newer list before this click arrives.
        let mut lists = Lists::open_from(&fixture.folders.config, &fixture.key.public, &list1)
            .expect("the list");
        let signature = fixture.key.sign(list2.as_bytes());
        lists
            .accept(list2.as_bytes(), &signature)
            .expect("the newer list is taken");
        run.handle(Event::GetLauncher);
        let changed = run.until("the changed offer", |screen| {
            notice(screen).is_some_and(|notice| {
                notice.failed
                    && notice.action == LauncherAction::Get(len_u64(&second))
                    && notice.sentence.contains("0.3.0")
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
        run.handle(Event::GetLauncher);
        let done = run.until("the replacement", |screen| {
            notice(screen).is_some_and(|notice| notice.action == LauncherAction::Relaunch)
        });
        assert!(
            notice(&done)
                .expect("the notice")
                .sentence
                .contains("0.3.0")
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
            notice(screen)
                .is_some_and(|notice| notice.action == LauncherAction::Get(len_u64(&new_bytes)))
        });
        let lock_file = fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(fixture.lock_path())
            .expect("open the update lock");
        lock_file.lock().expect("hold the update lock");
        run.handle(Event::GetLauncher);
        let refused = run.until("the second launcher", |screen| {
            notice(screen).is_some_and(|notice| notice.failed)
        });
        assert_eq!(
            notice(&refused).map(|notice| notice.action),
            Some(LauncherAction::Get(len_u64(&new_bytes)))
        );
        assert_eq!(
            fixture.host.paths(),
            Vec::<String>::new(),
            "nothing was downloaded"
        );
        assert_eq!(fs::read(&fixture.launcher).expect("the old launcher"), old);
        lines.push(failed_line(&refused));
        drop(lock_file);
        run.handle(Event::GetLauncher);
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
            notice(screen)
                .is_some_and(|notice| notice.action == LauncherAction::Get(len_u64(&new_bytes)))
        });
        fs::set_permissions(&fixture.app, fs::Permissions::from_mode(0o555))
            .expect("close the launcher folder to writes");
        run.handle(Event::GetLauncher);
        let refused = run.until("the read-only folder", |screen| {
            notice(screen).is_some_and(|notice| notice.failed)
        });
        assert_eq!(
            notice(&refused).map(|notice| notice.action),
            Some(LauncherAction::Get(len_u64(&new_bytes)))
        );
        assert_eq!(
            fixture.host.paths(),
            Vec::<String>::new(),
            "nothing was downloaded"
        );
        assert_eq!(fs::read(&fixture.launcher).expect("the old launcher"), old);
        lines.push(failed_line(&refused));
        fs::set_permissions(&fixture.app, fs::Permissions::from_mode(0o755))
            .expect("let the launcher folder be written again");
        run.handle(Event::GetLauncher);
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

/// SW-2: a package install shows the version and its news, no button, and a line naming the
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
    assert!(package_notice.sentence.contains("0.2.0"));
    assert!(package_notice.sentence.contains("It flies."));
    assert!(!package_notice.failed);
    assert!(package_notice.enabled);
    let line = package_notice
        .line
        .expect("a line names the package manager");
    match expected {
        Some(manager) => assert!(line.contains(&manager), "{manager}: {line}"),
        None => assert!(line.contains("your package manager"), "{line}"),
    }
    assert_eq!(shown.stage, Stage::Advised(package_notice.sentence));
    // There is no button: asking to download does nothing.
    run.handle(Event::GetLauncher);
    assert!(run.during(Duration::from_millis(300)).iter().all(|screen| {
        notice(screen).is_some_and(|notice| notice.action == LauncherAction::None && !notice.failed)
    }));
    assert_eq!(fixture.host.paths(), Vec::<String>::new());
    assert!(!fixture.record_path().exists());
}

/// SW-2: a development build shows no notice, neither on the Updates page nor beside Play.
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
    run.handle(Event::GetLauncher);
    assert!(
        run.during(Duration::from_millis(300))
            .iter()
            .all(|screen| notice(screen).is_none())
    );
    assert!(!fixture.record_path().exists());
}

/// SW-2: an unclear installation keeps today's download into the download folder.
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
        notice(screen)
            .is_some_and(|notice| notice.action == LauncherAction::Get(len_u64(&new_bytes)))
    });
    assert!(notice(&offer).is_some_and(|notice| notice.line.is_none()));
    run.handle(Event::GetLauncher);
    // Today's copy starts its download with CANCEL, then says why it failed; no replacement runs.
    let downloading = run.until("the download", |screen| {
        notice(screen).is_some_and(|notice| notice.action == LauncherAction::Cancel)
    });
    assert!(notice(&downloading).is_some_and(|notice| notice.line.is_some()));
    let failed = run.until("the failed download", |screen| {
        notice(screen).is_some_and(|notice| notice.failed)
    });
    assert_eq!(
        notice(&failed).map(|notice| notice.action),
        Some(LauncherAction::Get(len_u64(&new_bytes)))
    );
    assert_eq!(
        fs::read(&fixture.launcher).expect("the old launcher"),
        script("old")
    );
    assert!(!fixture.record_path().exists());
    assert!(!fixture.backup_path().exists());
}

/// SW-5: the backup stays through a window closed without Relaunch, a window closed during the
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
        notice(screen)
            .is_some_and(|notice| notice.action == LauncherAction::Get(len_u64(&new_bytes)))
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
    let (sender, screens) = mpsc::channel();
    let handle = Launcher::start_with_running(
        parts,
        Running::at(&launcher).expect("the running file"),
        move |screen| drop(sender.send(screen)),
    )
    .expect("start the launcher");
    let mut run = Run {
        launcher: handle,
        screens,
        last: None,
    };
    let big = 3 << 20;
    run.until("the offer", |screen| {
        notice(screen)
            .is_some_and(|notice| matches!(notice.action, LauncherAction::Get(size) if size == big))
    });
    run.handle(Event::GetLauncher);
    let refused = run.until("the full disk sentence", |screen| {
        notice(screen).is_some_and(|notice| notice.failed)
    });
    let refused_notice = notice(&refused).expect("the notice");
    assert!(refused_notice.line.is_some());
    assert_eq!(
        refused_notice.action,
        LauncherAction::Get(big),
        "the button comes back to try again"
    );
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
