//! Runs the launcher on a test's own folders, system check and desktop portal, and hands over the
//! screens it shows.

#![allow(
    dead_code,
    clippy::allow_attributes,
    reason = "each test file uses its own share"
)]

use std::fs;
use std::path::{Path, PathBuf};
#[cfg(any(target_os = "linux", windows))]
use std::sync::Condvar;
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime};

use sixstar::engine::builds::{InstallError, LookupError, Release};
use sixstar::engine::fetch::{self, Package, Progress};
use sixstar::engine::find;
#[cfg(windows)]
use sixstar::engine::hardware::HeapError;
#[cfg(target_os = "linux")]
use sixstar::engine::hardware::Sandbox;
#[cfg(any(target_os = "linux", windows))]
use sixstar::engine::hardware::{
    Card, Driver, DriverId, Kind, Maker, Needs, Problem, Report, SystemFacts,
};
#[cfg(any(target_os = "linux", windows))]
use sixstar::engine::launch;
#[cfg(any(target_os = "linux", windows))]
use sixstar::engine::list::Size;
use sixstar::engine::list::{Build, Lists};
#[cfg(any(target_os = "linux", windows))]
use sixstar::engine::setup::SetupError;
use sixstar::engine::state::{DataFolder, FolderError, Folders, Settings};
use sixstar::engine::update::{self, Updates};
use sixstar::engine::watch::Person;
#[cfg(not(any(target_os = "linux", windows)))]
use sixstar::ui::PortalError;
#[cfg(windows)]
use sixstar::ui::RaiseShaderHeap;
use sixstar::ui::{
    AskSite, Event, InstallBuild, Launcher, LookUp, OpenBrowser, Parts, Portal, Screen,
};
#[cfg(any(target_os = "linux", windows))]
use sixstar::ui::{Check, Page, Prepare, Stage, StartGame};
#[cfg(target_os = "linux")]
use sixstar::ui::{ResetWindowsFolder, Winecfg};

/// Long enough for a search over a few test folders under any load.
const WAIT: Duration = Duration::from_secs(20);

pub(crate) const CONFIG: &[u8] =
    b"<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<Game configVersion=\"1\">\n  \
<ExecutableList>\n    <Executable Name=\"game.exe\" Id=\"Game\" IsDevOnly=\"false\" />\n  \
</ExecutableList>\n</Game>\n";
pub(crate) const EXE: &[u8] = b"MZ this is no real program";

/// A folder of the test's own under the build's folder for tests, with the launcher's two folders
/// and a place for game folders.
pub(crate) struct Home {
    pub(crate) root: PathBuf,
    /// Two levels down and beside a file, as the search's own tests lay theirs out.
    pub(crate) games: PathBuf,
}

/// Tells apart two homes of one name that tests of one process make at the same time.
static HOMES: AtomicUsize = AtomicUsize::new(0);

/// The Linux task number of the calling thread, from `/proc/thread-self`.
#[cfg(target_os = "linux")]
pub(crate) fn current_tid() -> i32 {
    let path = fs::read_link("/proc/thread-self").expect("read this thread's task folder");
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.parse().ok())
        .expect("a task number")
}

impl Home {
    pub(crate) fn new(name: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "launcher-{name}-{}-{}",
            std::process::id(),
            HOMES.fetch_add(1, Ordering::Relaxed)
        ));
        if root.exists() {
            fs::remove_dir_all(&root).expect("clear the old test folder");
        }
        let games = root.join("around/games");
        fs::create_dir_all(&games).expect("create the games folder");
        fs::write(games.join("readme.txt"), b"text").expect("write the games folder's file");
        let root = fs::canonicalize(root).expect("resolve the test folder");
        let games = root.join("around/games");
        Self { root, games }
    }

    pub(crate) fn folders(&self) -> Folders {
        Folders {
            config: self.root.join("config"),
            data: self.root.join("data"),
        }
    }

    pub(crate) fn settings(&self) -> Settings {
        let loaded = Settings::load(&self.folders().config);
        assert!(loaded.unreadable.is_none(), "{:?}", loaded.unreadable);
        loaded.settings
    }

    /// A game folder whose config names `game.exe`.
    pub(crate) fn game_folder(&self, name: &str) -> PathBuf {
        let folder = self.games.join(name);
        fs::create_dir_all(&folder).expect("create a game folder");
        fs::write(folder.join("MicrosoftGame.Config"), CONFIG).expect("write a game config");
        folder
    }

    pub(crate) fn exe(&self, path: &str) -> PathBuf {
        self.file(path, EXE)
    }

    pub(crate) fn file(&self, path: &str, contents: &[u8]) -> PathBuf {
        let path = self.games.join(path);
        fs::create_dir_all(path.parent().expect("a file's folder")).expect("create its folder");
        fs::write(&path, contents).expect("write a file");
        path
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        drop(fs::remove_dir_all(&self.root));
    }
}

/// Leaves `bytes` of `package`'s download in the data folder, as a running fetch does: the file
/// and the source it came from.
pub(crate) fn leave_download(data: &DataFolder, package: &Package, bytes: u64) {
    let work = data
        .path()
        .join("tools")
        .join(&package.name)
        .join(format!(".{}.work", package.version));
    fs::create_dir_all(&work).expect("make the work folder");
    fs::write(
        work.join("download"),
        vec![0_u8; usize::try_from(bytes).expect("a small file")],
    )
    .expect("write the kept bytes");
    let source = serde_json::json!({
        "sha256": package.sha256,
        "size": package.size,
        "address": package.addresses[0],
        "version": serde_json::Value::Null,
    });
    fs::write(
        work.join("source.json"),
        serde_json::to_vec(&source).expect("the source"),
    )
    .expect("write the source");
}

/// macOS has no system check yet: the launcher there asks none.
#[cfg(not(any(target_os = "linux", windows)))]
#[derive(Clone, Default)]
pub(crate) struct FakeCheck(());

/// The system check a test hands in: it answers with the problems the test set, and keeps what it
/// was asked.
#[cfg(any(target_os = "linux", windows))]
#[derive(Clone)]
pub(crate) struct FakeCheck {
    pub(crate) problems: Arc<Mutex<Vec<Problem>>>,
    pub(crate) asked: Arc<Mutex<Vec<Needs>>>,
    pub(crate) trials: Arc<AtomicUsize>,
    /// Told after each ask, so a test can wait for it without a sleep.
    pub(crate) told: Arc<Condvar>,
    /// The socket of the Wayland session it reports.
    pub(crate) wayland: Option<PathBuf>,
    /// The card the game runs on, which it reports.
    pub(crate) card: Arc<Mutex<Option<Card>>>,
    /// The display the check reports.
    pub(crate) display: Option<Size>,
    /// The processors' threads the check reports.
    pub(crate) threads: Option<u32>,
}

#[cfg(any(target_os = "linux", windows))]
impl Default for FakeCheck {
    fn default() -> Self {
        Self {
            problems: Arc::default(),
            asked: Arc::default(),
            trials: Arc::default(),
            told: Arc::new(Condvar::new()),
            wayland: None,
            card: Arc::default(),
            display: None,
            threads: None,
        }
    }
}

/// A card of `maker` that the driver calls `name`, with everything the game asks for.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn card_named(maker: Maker, name: &str) -> Card {
    Card {
        name: name.to_owned(),
        maker,
        kind: Kind::Own,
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

/// A card of `maker` that has everything the game asks for.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn card(maker: Maker) -> Card {
    card_named(maker, "A graphics card")
}

#[cfg(any(target_os = "linux", windows))]
impl FakeCheck {
    pub(crate) fn finding(problems: Vec<Problem>) -> Self {
        let check = Self::default();
        *check.problems.lock().expect("the problems") = problems;
        check
    }

    pub(crate) fn four_k(maker: Maker, mib: u64) -> Self {
        let mut card = card(maker);
        card.video_memory = mib << 20;
        Self {
            card: Arc::new(Mutex::new(Some(card))),
            display: Some(Size {
                width: 3840,
                height: 2160,
            }),
            threads: Some(24),
            ..Self::default()
        }
    }

    pub(crate) fn asked(&self) -> Vec<Needs> {
        self.asked.lock().expect("what the check was asked").clone()
    }

    pub(crate) fn trials(&self) -> usize {
        self.trials.load(Ordering::SeqCst)
    }

    /// Waits until the check was asked at least `count` times, and returns every ask.
    pub(crate) fn wait_asked(&self, count: usize) -> Vec<Needs> {
        let end = Instant::now() + WAIT;
        let mut asked = self.asked.lock().expect("the asked list");
        while asked.len() < count {
            let left = end.saturating_duration_since(Instant::now());
            assert!(
                !left.is_zero(),
                "the check was asked {} times, not {count}",
                asked.len()
            );
            let (guard, _timeout) = self.told.wait_timeout(asked, left).expect("the asked list");
            asked = guard;
        }
        asked.clone()
    }
}

#[cfg(any(target_os = "linux", windows))]
pub(crate) fn assert_memory_warning(screen: &Screen, expected: Option<[&str; 2]>) {
    assert_eq!(
        screen.stage,
        Stage::Ready,
        "no sentence about the preset's memory stands beside Play"
    );
    match (screen.picture.short.as_deref(), expected) {
        (None, None) => {}
        (Some(line), Some(amounts)) => {
            let shown: Vec<_> = line
                .split_whitespace()
                .filter(|word| word.starts_with(|c: char| c.is_ascii_digit()))
                .collect();
            assert_eq!(shown, amounts);
        }
        (warning, expected) => {
            panic!("expected memory warning {expected:?}, got {warning:?}")
        }
    }
}

/// A launcher on a test's folders, and the screens it showed.
pub(crate) struct Run {
    pub(crate) launcher: Launcher,
    screens: mpsc::Receiver<Screen>,
    /// The last screen shown; none before the first.
    last: Option<Screen>,
    pub(crate) log: Arc<Mutex<Vec<String>>>,
    /// The Linux task number of the thread that showed the last screen: the launcher's own.
    shown_on: Arc<AtomicI32>,
}

pub(crate) struct Setup {
    pub(crate) portal: Portal,
    pub(crate) exe_from_folder: fn(&Path, &find::Cancel) -> Result<find::FolderAnswer, find::Stop>,
    pub(crate) folder_from_exe: fn(&Path, &find::Cancel) -> Result<find::ExeAnswer, find::Stop>,
    /// A check of the test's own in the place of the [`FakeCheck`].
    #[cfg(any(target_os = "linux", windows))]
    pub(crate) check: Option<Arc<Check>>,
    #[cfg(any(target_os = "linux", windows))]
    pub(crate) prepare: Prepare,
    #[cfg(target_os = "linux")]
    pub(crate) reset: ResetWindowsFolder,
    #[cfg(target_os = "linux")]
    pub(crate) winecfg: Winecfg,
    #[cfg(any(target_os = "linux", windows))]
    pub(crate) start: StartGame,
    #[cfg(windows)]
    pub(crate) raise_shader_heap: RaiseShaderHeap,
    /// The test's own, to watch what the launcher tells it; else one whose only host is this
    /// computer, which answers nothing.
    pub(crate) updates: Option<Arc<Updates>>,
    /// What the update thread tells the launcher in the place of the thread's own events.
    pub(crate) update_events: Option<mpsc::Receiver<update::Event>>,
    pub(crate) clock: fn() -> SystemTime,
    pub(crate) look_up: Arc<LookUp>,
    pub(crate) install_build: Arc<InstallBuild>,
    /// Asks whether GitHub still has SixStar's repository; a test's own, else one that says yes.
    pub(crate) ask_site: Option<Arc<AskSite>>,
    /// Opens an address in the browser; a test's own, else one that opens it.
    pub(crate) open_browser: Option<Arc<OpenBrowser>>,
    /// The launcher's folders, or why it has none; the test's home otherwise.
    pub(crate) folders: Option<Result<Folders, FolderError>>,
    /// The launcher's own look at the game's folder and exe, or a test's.
    pub(crate) look: Arc<find::Look>,
}

impl Default for Setup {
    #[cfg_attr(
        windows,
        expect(
            clippy::result_large_err,
            reason = "the stand-in for Windows' setup has the setup's own type"
        )
    )]
    fn default() -> Self {
        Self {
            // No bus answers there: the window offers to type the path.
            #[cfg(target_os = "linux")]
            portal: Portal::at("unix:path=/nonexistent/sixstar-test-bus".to_owned()),
            // A window of the system's own would wait for a person; the stand-in answers as that
            // system's chooser does when its window cannot open: a cancel on Windows, an error on
            // macOS.
            #[cfg(windows)]
            portal: Portal::with(|_, _| Ok(None)),
            #[cfg(not(any(target_os = "linux", windows)))]
            portal: Portal::with(|_, _| Err(PortalError::Unopened("a test's".to_owned()))),
            exe_from_folder: find::exe_from_folder,
            folder_from_exe: find::folder_from_exe,
            #[cfg(any(target_os = "linux", windows))]
            check: None,
            // A test that plays hands in its own: these reach no host and start nothing.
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
            // Never Windows' prompt in a test.
            #[cfg(windows)]
            raise_shader_heap: |_, mebibytes| Err(HeapError::Size { mebibytes }),
            updates: None,
            update_events: None,
            clock: test_day,
            look_up: Arc::new(
                |_: &Build, _: &fetch::Cancel| -> Result<Release, LookupError> {
                    Err(LookupError::Cancelled)
                },
            ),
            install_build: Arc::new(
                |_: &DataFolder,
                 _: &Build,
                 _: &Release,
                 _: &fetch::Cancel,
                 _: &mut dyn FnMut(Progress)| Err(InstallError::Cancelled),
            ),
            ask_site: None,
            open_browser: None,
            folders: None,
            look: Arc::new(find::Gone::look),
        }
    }
}

/// 2026-12-22, a day on which the built-in list is not stale.
pub(crate) fn test_day() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_hours(499_416)
}

/// The built-in list with one host, at which nobody answers: a test that turns the daily check on
/// reaches no server.
pub(crate) fn lists_of_nobody(config: &Path) -> Lists {
    let mut list: serde_json::Value =
        serde_json::from_str(include_str!("../../src/engine/list/built-in.json"))
            .expect("the built-in list");
    list["hosts"] = serde_json::json!(["https://127.0.0.1/"]);
    let key = Lists::open(config).trusted_key().to_owned();
    Lists::open_from(config, &key, &list.to_string()).expect("the list with its own host")
}

impl Run {
    pub(crate) fn start(home: &Home, check: &FakeCheck) -> Self {
        Self::start_with(home, check, Setup::default())
    }

    pub(crate) fn start_with(home: &Home, check: &FakeCheck, setup: Setup) -> Self {
        Self::start_with_answering(home, check, setup, None)
    }

    /// Like [`Run::start_with`], with a window's answering end that a second start reaches.
    #[cfg_attr(
        not(any(target_os = "linux", windows)),
        expect(unused_variables, reason = "macOS has no system check to hand in")
    )]
    pub(crate) fn start_with_answering(
        home: &Home,
        check: &FakeCheck,
        setup: Setup,
        answering: Option<sixstar::engine::state::Answering>,
    ) -> Self {
        let (sender, screens) = mpsc::channel();
        let log = Arc::new(Mutex::new(Vec::new()));
        let config = home.folders().config;
        // The daily check is off until a test turns it on.
        let (told, events) = mpsc::channel();
        let own = setup.updates.is_none().then_some(events);
        let updates = setup.updates.unwrap_or_else(|| {
            let told = move |event| drop(told.send(event));
            Arc::new(
                Updates::start(lists_of_nobody(&config), &config, None, false, told)
                    .expect("the update thread"),
            )
        });
        let parts = Parts {
            folders: setup.folders.unwrap_or_else(|| Ok(home.folders())),
            home: Some(home.root.clone()),
            portal: setup.portal,
            exe_from_folder: setup.exe_from_folder,
            folder_from_exe: setup.folder_from_exe,
            look: setup.look,
            #[cfg(any(target_os = "linux", windows))]
            check: if let Some(own) = setup.check {
                own
            } else {
                let check = check.clone();
                Arc::new(move |needs: &Needs| {
                    check
                        .asked
                        .lock()
                        .expect("the asked list")
                        .push(needs.clone());
                    check.told.notify_all();
                    Report {
                        cards: Vec::new(),
                        card: check.card.lock().expect("the card").clone(),
                        wayland: check.wayland.clone(),
                        memory: None,
                        threads: check.threads,
                        display: check.display,
                        system: SystemFacts::default(),
                        problems: check.problems.lock().expect("the problems").clone(),
                    }
                })
            },
            #[cfg(target_os = "linux")]
            trial: {
                let trials = Arc::clone(&check.trials);
                Arc::new(move || {
                    trials.fetch_add(1, Ordering::SeqCst);
                    Sandbox::Works
                })
            },
            log: {
                let log = Arc::clone(&log);
                Arc::new(move |line: &str| log.lock().expect("the log").push(line.to_owned()))
            },
            #[cfg(any(target_os = "linux", windows))]
            prepare: setup.prepare,
            #[cfg(target_os = "linux")]
            reset: setup.reset,
            #[cfg(target_os = "linux")]
            winecfg: setup.winecfg,
            #[cfg(any(target_os = "linux", windows))]
            start: setup.start,
            #[cfg(windows)]
            raise_shader_heap: setup.raise_shader_heap,
            updates: Some(updates),
            update_events: setup.update_events.or(own),
            clock: setup.clock,
            download_folder: Some(home.root.join("downloads")),
            person: Person {
                user: "zebra".to_owned(),
                host: "stripes".to_owned(),
                home: home.root.clone(),
                folders: Vec::new(),
            },
            look_up: setup.look_up,
            install_build: setup.install_build,
            ask_site: setup.ask_site.unwrap_or_else(|| Arc::new(|| Some(200))),
            open_browser: setup.open_browser.unwrap_or_else(|| Arc::new(|_| Ok(()))),
        };
        let shown_on = Arc::new(AtomicI32::new(0));
        let shown = Arc::clone(&shown_on);
        let launcher = Launcher::start_with_running(parts, None, answering, move |screen| {
            #[cfg(target_os = "linux")]
            shown.store(current_tid(), Ordering::Release);
            #[cfg(not(target_os = "linux"))]
            let _ = &shown;
            drop(sender.send(screen));
        })
        .expect("start the launcher");
        Self {
            launcher,
            screens,
            last: None,
            log,
            shown_on,
        }
    }

    /// The Linux task number of the thread that showed the last screen.
    #[cfg(target_os = "linux")]
    pub(crate) fn worker_tid(&self) -> i32 {
        self.shown_on.load(Ordering::Acquire)
    }

    pub(crate) fn handle(&self, event: Event) {
        self.launcher.handle(event);
    }

    /// The screen shown now, when `wanted` accepts it, or the first one after it that it accepts.
    pub(crate) fn until(&mut self, what: &str, wanted: impl Fn(&Screen) -> bool) -> Screen {
        let end = Instant::now() + WAIT;
        loop {
            if let Some(last) = self.last.as_ref().filter(|last| wanted(last)) {
                return last.clone();
            }
            let left = end.saturating_duration_since(Instant::now());
            match self.screens.recv_timeout(left) {
                Ok(screen) => self.last = Some(screen),
                Err(error) => {
                    let log = self.log.lock().expect("the log").join("\n");
                    panic!(
                        "{what}: no such screen ({error}); the last was {:?}; the log:\n{log}",
                        self.last
                    )
                }
            }
        }
    }

    #[cfg(any(target_os = "linux", windows))]
    pub(crate) fn play_on_small_display(&mut self) -> Screen {
        self.launcher.shown_on(1920, 1080);
        // A ready screen can already be queued before the worker knows the window's display.
        self.handle(Event::OpenSettings);
        self.until("settings", |screen| {
            matches!(screen.page, Page::Settings(_))
        });
        self.handle(Event::Back);
        let screen = self.until("Play after the check", |screen| {
            screen.page == Page::Main && matches!(screen.stage, Stage::Ready | Stage::Advised(_))
        });
        self.handle(Event::Play);
        screen
    }

    /// Waits until the saves are read. The window greys Play out until then, and a press sent
    /// without it is refused.
    pub(crate) fn saves_read(&mut self) {
        self.until("the saves read", |screen| !screen.saves.reading);
    }

    /// The next screen shown.
    pub(crate) fn next(&mut self) -> Screen {
        let screen = self.screens.recv_timeout(WAIT).expect("a screen");
        self.last = Some(screen.clone());
        screen
    }

    /// The screens shown within `time`.
    pub(crate) fn during(&mut self, time: Duration) -> Vec<Screen> {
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
