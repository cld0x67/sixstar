//! Connects the window to the engine: the two searches, the settings with the folders and Protons
//! of Settings, the place in front, the system check with what the stars count, and Play with what
//! it gets ready, starts and stops. All of it runs beside the window, so a drive that sleeps or a
//! driver that hangs never freezes it.
//!
//! Linux has all of it. Windows has neither the sandbox nor Proton: larp itself is the runtime
//! there. macOS has no system check and no start yet: Play says so, and the rest works as on the
//! others.

#![cfg_attr(
    not(any(target_os = "linux", windows)),
    allow(
        dead_code,
        clippy::allow_attributes,
        reason = "macOS has no system check and no start yet, which read the rest of the state"
    )
)]

#[cfg(any(target_os = "linux", windows))]
mod builds;
#[cfg(any(target_os = "linux", windows))]
mod changes;
#[cfg(any(target_os = "linux", windows))]
mod crash;
mod history;
pub(super) mod lists;
#[cfg(any(target_os = "linux", windows))]
mod mods;
#[cfg(any(target_os = "linux", windows))]
mod move_in;
#[cfg(any(target_os = "linux", windows))]
mod picture;
mod place;
#[cfg(any(target_os = "linux", windows))]
mod play;
mod presets;
mod request;
#[cfg(any(target_os = "linux", windows))]
mod saves;
mod selfupdate;
mod sources;
#[cfg(any(target_os = "linux", windows))]
mod steam;
#[cfg(any(target_os = "linux", windows))]
mod storage;
mod undo;
mod updates;
mod window;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Display;
#[cfg(target_os = "linux")]
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Instant;
use std::time::{Duration, SystemTime};

#[cfg(target_os = "linux")]
use crate::engine::audio::{Reach, Way};
use crate::engine::builds as engine_builds;
use crate::engine::fetch;
use crate::engine::find::{
    self, Cancel, ExeAnswer, ExePlace, FolderAnswer, FolderOutcome, FolderPlace, GameFolderHow,
    Gone, Look, ProblemKind, Stop,
};
#[cfg(any(target_os = "linux", windows))]
use crate::engine::hardware::{self, Card, Computer, Needs, Problem, Report, Sandbox};
#[cfg(windows)]
use crate::engine::hardware::{HeapError, Raised};
#[cfg(target_os = "linux")]
use crate::engine::launch::Desktop;
#[cfg(any(target_os = "linux", windows))]
use crate::engine::launch::{self, Game, Holder, Start};
#[cfg(any(target_os = "linux", windows))]
use crate::engine::list::Setting;
use crate::engine::list::{ALLOWED, Build as ListBuild, Larp, Lists, Overrides, System};
#[cfg(any(target_os = "linux", windows))]
use crate::engine::list::{CardMaker, Recompile, Size};
use crate::engine::preset;
use crate::engine::request::Site;
#[cfg(target_os = "linux")]
use crate::engine::sandbox;
#[cfg(any(target_os = "linux", windows))]
use crate::engine::saves::Saves;
#[cfg(target_os = "linux")]
use crate::engine::setup::Host;
#[cfg(any(target_os = "linux", windows))]
use crate::engine::setup::{self, Files, Ready, SetupError};
#[cfg(target_os = "linux")]
use crate::engine::state::Proton;
use crate::engine::state::{
    self, Answering, DataFolder, DataFolderError, ExtraFolder, FolderError, Folders, Loaded,
    Profile, Section as Part, Settings, StartError, State,
};
use crate::engine::update::{self, Updates};
use crate::engine::watch::Person;
#[cfg(any(target_os = "linux", windows))]
use crate::engine::watch::{Status, Verdict};
#[cfg(target_os = "linux")]
use crate::ui::portal::Window;
#[cfg(windows)]
use crate::ui::screen::Elevate;
use crate::ui::screen::{
    self as shown, Access, Choice, Event, FolderBox, LastGame, LogLines, LogText, Match, More,
    Origin, Page, Platform, ProtonSwitch, Readiness, Screen, Section, Slot, Spot, Stage, Variable,
    Which,
};
#[cfg(any(target_os = "linux", windows))]
use crate::ui::screen::{Getting, Phase, Progress, Running, Step};
#[cfg(target_os = "linux")]
use crate::ui::screen::{ProtonBuild, UntestedCard};
use crate::ui::{Portal, PortalError, words};
#[cfg(any(target_os = "linux", windows))]
use builds::{Seen, Shelf, Worked};
#[cfg(any(target_os = "linux", windows))]
use crash::Crashed;
#[cfg(any(target_os = "linux", windows))]
use play::{Calls, Job, Kind, Refusal, Started, Told};
pub(super) use selfupdate::Relaunch;
use selfupdate::Stayed;
use updates::{LauncherTold, News};
use window::Half;

/// The system this program runs on, as the signed list names it.
const SYSTEM: System = match Platform::THIS {
    Platform::Linux => System::Linux,
    Platform::Windows => System::Windows,
    Platform::MacOs => System::MacOs,
};
/// The graphics card the tested list names on Linux, without its driver tag.
#[cfg(target_os = "linux")]
const TESTED_CARD: &str = "AMD Radeon RX 7900 XTX";
/// The Wayland driver options the Proton section switches, by the variable each sets to 1.
const RAW_INPUT: &str = "WAYLANDDRV_RAWINPUT";
const NO_FRAME: &str = "PROTON_NO_WM_DECORATION";
/// The most of a log the window holds: the end of a longer one.
const LOG_SHOWN: u64 = 64 << 20;

/// A search that has not answered by then says so in its slot.
const PATIENCE: Duration = Duration::from_secs(1);

/// How often the launcher looks whether a game started outside the window still runs.
#[cfg(any(target_os = "linux", windows))]
const EXTERNAL_POLL: Duration = Duration::from_millis(200);
/// How long the folders are looked at again after a game outside the window ended while its start
/// still held them, as it does until it has said how the game ended: a launcher that holds them
/// longer is another window.
#[cfg(any(target_os = "linux", windows))]
const LETTING_GO: Duration = Duration::from_secs(5);
/// How often a window refused because another launcher holds the settings or the data folder asks
/// again, until they open.
#[cfg(any(target_os = "linux", windows))]
const REFUSED_POLL: Duration = Duration::from_secs(1);
/// How often the window looks whether the game's folder and exe are still there.
#[cfg(any(target_os = "linux", windows))]
const LOOK_EVERY: Duration = Duration::from_secs(2);

/// Asks the system check; blocks for as long as the drivers take.
#[cfg(any(target_os = "linux", windows))]
pub type Check = dyn Fn(&Needs) -> Report + Send + Sync;
/// Tries the sandbox, for the check.
#[cfg(target_os = "linux")]
pub type Trial = dyn Fn() -> Sandbox + Send + Sync;
/// Takes one line of engine text for the terminal.
pub type Log = dyn Fn(&str) + Send + Sync;
/// Brings what the start needs on Windows into the judged data folder: [`setup::prepare`].
#[cfg(windows)]
pub type Prepare = fn(
    &DataFolder,
    &Files,
    &fetch::Cancel,
    &mut dyn FnMut(setup::Event),
) -> Result<Ready, SetupError>;
/// Starts the game on Windows as planned: [`launch::start`].
#[cfg(windows)]
pub type StartGame = fn(&Start) -> Result<Game, launch::StartError>;
/// Raises NVIDIA's shader heap for a `larp.exe` to so many MiB with administrator rights, and reads
/// it again: [`hardware::raise_shader_heap`].
#[cfg(windows)]
pub type RaiseShaderHeap = fn(&Path, u32) -> Result<Raised, HeapError>;
/// Brings what the start needs into the judged data folder: [`setup::prepare`].
#[cfg(target_os = "linux")]
pub type Prepare = fn(
    &DataFolder,
    &Files,
    &Host,
    &fetch::Cancel,
    &mut dyn FnMut(setup::Event),
) -> Result<Ready, SetupError>;
/// Makes the game's Windows folder anew: [`setup::reset_windows_folder`].
#[cfg(target_os = "linux")]
pub type ResetWindowsFolder = fn(
    &DataFolder,
    &Files,
    &Host,
    &fetch::Cancel,
    &mut dyn FnMut(setup::Event),
) -> Result<setup::Reset, SetupError>;
/// Opens Wine's settings window on the game's Windows folder: [`setup::winecfg`].
#[cfg(target_os = "linux")]
pub type Winecfg = fn(
    &DataFolder,
    &Files,
    &Host,
    Option<&Path>,
    &fetch::Cancel,
    &mut dyn FnMut(setup::Event),
) -> Result<(), SetupError>;
/// Starts the game as planned: [`launch::start`].
#[cfg(target_os = "linux")]
pub type StartGame =
    fn(&Start, &Desktop, Box<dyn FnMut(Reach) + Send>) -> Result<Game, launch::StartError>;
/// Asks a build's repository for its newest release, as [`engine_builds::Newest::look_up`] does;
/// blocks until the repository answered.
pub type LookUp = dyn Fn(&ListBuild, &fetch::Cancel) -> Result<engine_builds::Release, engine_builds::LookupError>
    + Send
    + Sync;
/// Installs a build's release beside larp and the other builds: [`engine_builds::install`].
pub type InstallBuild = dyn Fn(
        &DataFolder,
        &ListBuild,
        &engine_builds::Release,
        &fetch::Cancel,
        &mut dyn FnMut(fetch::Progress),
    ) -> Result<engine_builds::Installed, engine_builds::InstallError>
    + Send
    + Sync;
/// Asks whether GitHub still has SixStar's repository: its page's status, or `None` when no
/// answer came within [`crate::engine::request::PATIENCE`].
pub type AskSite = dyn Fn() -> Option<u16> + Send + Sync;
/// Opens an address in the person's browser; the text says why when none opened.
pub type OpenBrowser = dyn Fn(&str) -> Result<(), String> + Send + Sync;

/// What the launcher works with, so that a test can hand in its own.
pub struct Parts {
    pub folders: Result<Folders, FolderError>,
    /// The person's home: shown as `~` in the window's sentences, kept from the game by the
    /// sandbox, and where Steam keeps the Protons they installed.
    pub home: Option<PathBuf>,
    pub portal: Portal,
    pub exe_from_folder: fn(&Path, &Cancel) -> Result<FolderAnswer, Stop>,
    pub folder_from_exe: fn(&Path, &Cancel) -> Result<ExeAnswer, Stop>,
    #[cfg(any(target_os = "linux", windows))]
    pub check: Arc<Check>,
    pub look: Arc<Look>,
    #[cfg(target_os = "linux")]
    pub trial: Arc<Trial>,
    pub log: Arc<Log>,
    #[cfg(any(target_os = "linux", windows))]
    pub prepare: Prepare,
    #[cfg(target_os = "linux")]
    pub reset: ResetWindowsFolder,
    #[cfg(target_os = "linux")]
    pub winecfg: Winecfg,
    #[cfg(any(target_os = "linux", windows))]
    pub start: StartGame,
    #[cfg(windows)]
    pub raise_shader_heap: RaiseShaderHeap,
    /// The signed list and the versions the person kept; `None` without a config folder.
    pub updates: Option<Arc<Updates>>,
    /// What the thread of `updates` tells, from its start on.
    pub update_events: Option<mpsc::Receiver<update::Event>>,
    /// Tells the time, which says how old the list and the last check are.
    pub clock: fn() -> SystemTime,
    /// Where a newer launcher goes; `None` where the system names no such folder.
    pub download_folder: Option<PathBuf>,
    /// Whose names a copied report leaves out.
    pub person: Person,
    pub look_up: Arc<LookUp>,
    pub install_build: Arc<InstallBuild>,
    pub ask_site: Arc<AskSite>,
    pub open_browser: Arc<OpenBrowser>,
}

impl std::fmt::Debug for Parts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Parts")
            .field("folders", &self.folders)
            .field("home", &self.home)
            .field("portal", &self.portal)
            .finish_non_exhaustive()
    }
}

impl Parts {
    /// This computer, its session and its user's folders; engine text goes to `log`.
    #[must_use]
    pub fn this_computer(log: Arc<Log>) -> Self {
        #[cfg(any(target_os = "linux", windows))]
        let computer = Computer::this();
        let folders = Folders::from_environment();
        // The daily check follows the setting the window opens with and is held from the start
        // while a game of the chosen data folder runs.
        let (told, update_events) = mpsc::channel();
        let updates = folders.as_ref().ok().and_then(|folders| {
            let loaded = Settings::load(&folders.config);
            // A window that closed hears no more of them.
            let told = move |event| drop(told.send(event));
            open_updates(folders, &loaded.settings, told)
                .inspect_err(|error| log(&format!("the update thread: {error}")))
                .ok()
        });
        let portal = Portal::session();
        Self {
            folders,
            home: std::env::home_dir(),
            portal: portal.clone(),
            exe_from_folder: find::exe_from_folder,
            folder_from_exe: find::folder_from_exe,
            #[cfg(any(target_os = "linux", windows))]
            check: Arc::new(move |needs: &Needs| hardware::check(&computer, needs)),
            #[cfg(target_os = "linux")]
            trial: Arc::new(|| match sandbox::check() {
                Ok(()) => Sandbox::Works,
                Err(sandbox::Error::BubblewrapMissing) => Sandbox::BubblewrapMissing,
                Err(sandbox::Error::NamespacesForbidden { message }) => {
                    Sandbox::NamespacesForbidden { message }
                }
                // The start names what fails; the check cannot say more than that nobody tried.
                Err(_) => Sandbox::Untried,
            }),
            look: Arc::new(Gone::look),
            log,
            #[cfg(any(target_os = "linux", windows))]
            prepare: setup::prepare,
            #[cfg(target_os = "linux")]
            reset: setup::reset_windows_folder,
            #[cfg(target_os = "linux")]
            winecfg: setup::winecfg,
            #[cfg(target_os = "linux")]
            start: |start, desktop, told| launch::start(start, desktop, told),
            #[cfg(windows)]
            start: launch::start,
            #[cfg(windows)]
            raise_shader_heap: |larp, mebibytes| {
                hardware::raise_shader_heap(larp, mebibytes, hardware::elevate)
            },
            updates,
            update_events: Some(update_events),
            clock: SystemTime::now,
            download_folder: update::download_folder(),
            person: Person::this(),
            look_up: Arc::new(|build: &ListBuild, cancel: &fetch::Cancel| {
                engine_builds::Newest::default()
                    .look_up(build, cancel)
                    .cloned()
            }),
            install_build: Arc::new(engine_builds::install),
            ask_site: Arc::new(crate::engine::request::github_answers),
            open_browser: Arc::new(move |address: &str| {
                portal
                    .open_address(address)
                    .map_err(|error| error.to_string())
            }),
        }
    }
}

/// Starts the update check for `settings`, held from the start while a game of the chosen data
/// folder runs.
fn open_updates(
    folders: &Folders,
    settings: &Settings,
    told: impl FnMut(crate::engine::update::Event) + Send + 'static,
) -> io::Result<Arc<Updates>> {
    let daily = settings.daily_update_check;
    let chosen = settings
        .data_folder
        .clone()
        .unwrap_or_else(|| folders.data.clone());
    // Nobody can say that no game runs where the lock cannot be read.
    let held = game_runs(&chosen).unwrap_or(true);
    let lists = Lists::open(&folders.config);
    let personal_hosts: Vec<String> = settings.sources.valid_hosts().map(str::to_owned).collect();
    let started = if held {
        Updates::start_held_with_hosts(lists, &folders.config, None, daily, personal_hosts, told)
    } else {
        Updates::start_with_hosts(lists, &folders.config, None, daily, personal_hosts, told)
    };
    started.map(Arc::new)
}

/// Whether a game of the data folder `chosen` runs, from this window or from outside it.
#[cfg(any(target_os = "linux", windows))]
fn game_runs(chosen: &Path) -> io::Result<bool> {
    Ok(held_by(chosen)? == Some(Holder::Game))
}

/// Who holds the data folder `chosen`, this window or another start.
#[cfg(any(target_os = "linux", windows))]
fn held_by(chosen: &Path) -> io::Result<Option<Holder>> {
    if !chosen.is_absolute() || !chosen.is_dir() {
        return Ok(None);
    }
    launch::holder(chosen)
}

/// macOS starts no game yet.
#[cfg(not(any(target_os = "linux", windows)))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "the other systems read their game's lock"
)]
fn game_runs(_chosen: &Path) -> io::Result<bool> {
    Ok(false)
}

/// The running connection. Dropping it ends its thread once the work under way is done.
#[derive(Debug)]
pub struct Launcher {
    sender: mpsc::Sender<Message>,
    worker: Option<thread::JoinHandle<Option<Relaunch>>>,
}

impl Launcher {
    /// Opens the settings, starts the system check and shows the first screen through `show`,
    /// which gets every screen after it too. `show` is called on the launcher's own thread.
    ///
    /// # Errors
    ///
    /// The system refused a thread.
    pub fn start(parts: Parts, show: impl Fn(Screen) + Send + 'static) -> io::Result<Self> {
        Self::start_parts(parts, selfupdate::Work::default(), show)
    }

    /// Starts like [`Launcher::start`], with the window's answering end, and with the running file
    /// the window was started as, where one could be told: the window cleans what a stopped
    /// replacement left and offers to replace it.
    pub fn start_with_running(
        parts: Parts,
        running: Option<update::Running>,
        answering: Option<Answering>,
        show: impl Fn(Screen) + Send + 'static,
    ) -> io::Result<Self> {
        let mut own = running.map_or_else(selfupdate::Work::default, selfupdate::Work::of);
        own.answering = answering;
        Self::start_parts(parts, own, show)
    }

    /// Starts like [`Launcher::start`], in the window whose Relaunch did not start the new file:
    /// the Updates page is in front and says why.
    pub(super) fn start_after(
        parts: Parts,
        stayed: Stayed,
        answering: Option<Answering>,
        show: impl Fn(Screen) + Send + 'static,
    ) -> io::Result<Self> {
        let mut own = selfupdate::Work::after(stayed);
        own.answering = answering;
        Self::start_parts(parts, own, show)
    }

    fn start_parts(
        mut parts: Parts,
        own: selfupdate::Work,
        show: impl Fn(Screen) + Send + 'static,
    ) -> io::Result<Self> {
        let (sender, receiver) = mpsc::channel();
        // Ends with the update thread, whose side of the channel goes with it.
        if let Some(events) = parts.update_events.take() {
            let sender = sender.clone();
            thread::Builder::new()
                .name("update news".into())
                .spawn(move || {
                    for event in events {
                        deliver(&sender, Message::Update(event));
                    }
                })?;
        }
        let worker = Worker::with_own(parts, own, Box::new(show), sender.clone());
        let worker = thread::Builder::new()
            .name("launcher".into())
            .spawn(move || worker.run(&receiver))?;
        Ok(Self {
            sender,
            worker: Some(worker),
        })
    }

    /// Hands over what the person did; returns at once.
    pub fn handle(&self, event: Event) {
        self.send(Message::Event(event));
    }

    /// The window painted the page once the opening was over and the system check had answered.
    pub fn page_shown(&self) {
        self.send(Message::PageShown);
    }

    /// The window came back to the front: whatever the person fixed meanwhile is looked at again.
    pub fn came_to_front(&self) {
        self.send(Message::Front);
    }

    /// A question opened over the page, or the person closes the window: a click on Play kept for
    /// later is no longer theirs.
    pub fn question_opened(&self) {
        self.send(Message::QuestionOpened);
    }

    /// The window is shown on a display of this size in pixels: the preset's fallback where the
    /// check reports no display.
    #[cfg(any(target_os = "linux", windows))]
    pub fn shown_on(&self, width: u32, height: u32) {
        self.send(Message::Display(Size { width, height }));
    }

    /// The window is shown on a display of this size in pixels. Nothing picks a preset on macOS
    /// yet, which it would be picked for.
    #[cfg(not(any(target_os = "linux", windows)))]
    pub fn shown_on(&self, _width: u32, _height: u32) {}

    /// Ends as dropping it does, and gives back what starts the new file when the window closed for
    /// Relaunch.
    pub(super) fn close(mut self) -> Option<Relaunch> {
        self.end()
    }

    /// The window closed at the size the person gave it; `None` when they did not resize it.
    pub(super) fn window_closed(&self, size: Option<[u16; 2]>) {
        if let Some(size) = size {
            self.send(Message::WindowClosed(size));
        }
    }

    fn end(&mut self) -> Option<Relaunch> {
        self.send(Message::Quit);
        self.worker.take()?.join().ok().flatten()
    }

    fn send(&self, message: Message) {
        deliver(&self.sender, message);
    }
}

impl Drop for Launcher {
    /// Ends the thread and waits for it, so the folders it claims are let go before this returns.
    fn drop(&mut self) {
        drop(self.end());
    }
}

/// Hands a message to the launcher's thread. One that has ended takes no more work.
fn deliver(sender: &mpsc::Sender<Message>, message: Message) {
    if let Err(mpsc::SendError(unwanted)) = sender.send(message) {
        drop(unwanted);
    }
}

enum Message {
    Quit,
    WindowClosed([u16; 2]),
    Event(Event),
    Front,
    /// A question opened over the page, or the window is about to go.
    QuestionOpened,
    /// The browser was asked to open a build-request form: the site the form was on, and whether
    /// a browser opened.
    RequestOpened(Site, bool),
    /// The browser was asked to open the Save Garage page, and whether a browser opened.
    #[cfg(any(target_os = "linux", windows))]
    SaveGarageOpened(bool),
    /// What the desktop's window to choose in answered, by its number.
    Chosen(u64, Result<Option<PathBuf>, PortalError>),
    Found(u64, Found),
    Slow(u64),
    /// The system check's answer, and the parts of the first Play where the signed list names
    /// them.
    #[cfg(any(target_os = "linux", windows))]
    Checked(Report, Option<Vec<Download>>),
    /// What the update thread tells.
    Update(update::Event),
    /// What the download of a newer launcher of this number tells.
    NewLauncher(u64, LauncherTold),
    /// What the window learned of its own running file at the start.
    SelfUpdate(Box<selfupdate::Started>),
    /// The page was painted after the opening and the system check had answered.
    PageShown,
    /// The text of a log, by the number of the read; `None` where it could not be read.
    LogRead(u64, Option<LogLines>),
    /// The report of the opened session, by the number of the open: its text, its ZIP and whether
    /// its own log is still kept; `None` where it could not be made.
    ReportOpened(u64, Option<(String, Vec<u8>, bool)>),
    /// Where SAVE put the report, by the number of the save.
    ReportSaved(u64, Result<PathBuf, io::Error>),
    /// Another file lies where a save was to go: the person is asked first.
    Replace(Box<place::Replacing>),
    /// The installed Protons the picker lists after the tested one.
    #[cfg(target_os = "linux")]
    Protons(Vec<Build>),
    /// By the number of the judgement, a sentence for each extra folder the sandbox would refuse.
    #[cfg(target_os = "linux")]
    FoldersJudged(u64, Vec<Option<String>>),
    /// What the job of this number tells.
    #[cfg(any(target_os = "linux", windows))]
    Job(u64, Told),
    /// Whether the files this fix of the shader heap runs are those of the packages it names.
    #[cfg(windows)]
    HeapProved(Box<HeapFix>, bool),
    /// How this fix of the shader heap with administrator rights ended.
    #[cfg(windows)]
    Raised(Box<HeapFix>, Result<Raised, HeapError>),
    #[cfg(any(target_os = "linux", windows))]
    Display(Size),
    /// What the data folder holds of the builds, by the number of the look.
    #[cfg(any(target_os = "linux", windows))]
    BuildsSeen(u64, Seen),
    /// By the number of the check, what a build's repository answered: the build's id, the
    /// repository asked, and its newest release or why there is none.
    #[cfg(any(target_os = "linux", windows))]
    LookedUp(
        u64,
        String,
        String,
        Result<engine_builds::Release, engine_builds::LookupError>,
    ),
    /// The check of this number has asked every repository.
    #[cfg(any(target_os = "linux", windows))]
    BuildsChecked(u64),
    /// What the install or removal of this number tells.
    #[cfg(any(target_os = "linux", windows))]
    BuildWorked(u64, Worked),
    /// What a look at an own build's repository of this number told, for the check.
    #[cfg(any(target_os = "linux", windows))]
    LookedUpOwn(
        u64,
        String,
        String,
        Option<CardMaker>,
        Box<Result<engine_builds::OwnLookup, engine_builds::LookupError>>,
    ),
    /// What a one-off look at the own build `id`'s repository told.
    #[cfg(any(target_os = "linux", windows))]
    OwnLooked(
        String,
        String,
        engine_builds::Source,
        Option<CardMaker>,
        u64,
        Box<Result<engine_builds::OwnLookup, engine_builds::LookupError>>,
    ),
    #[cfg(any(target_os = "linux", windows))]
    Saves(u64, Box<saves::Answer>),
    #[cfg(any(target_os = "linux", windows))]
    Looked(Looked),
    #[cfg(any(target_os = "linux", windows))]
    StorageProgress(u64, crate::engine::storage::Progress),
    #[cfg(any(target_os = "linux", windows))]
    StorageMeasured(
        u64,
        Result<crate::engine::storage::Measured, crate::engine::storage::Error>,
    ),
    #[cfg(any(target_os = "linux", windows))]
    StorageCleared(
        u64,
        Result<crate::engine::storage::Cleared, crate::engine::storage::Error>,
    ),
    #[cfg(any(target_os = "linux", windows))]
    StorageOpened(u64, bool),
    #[cfg(any(target_os = "linux", windows))]
    SteamAdded(u64, Box<crate::engine::steam::Report>),
    #[cfg(any(target_os = "linux", windows))]
    Mod(mods::Reply),
    /// What the move-in look of this number found.
    #[cfg(any(target_os = "linux", windows))]
    MoveInLooked(u64, Box<crate::engine::move_in::List>),
    /// What the move-in copy of this number tells.
    #[cfg(any(target_os = "linux", windows))]
    MoveInProgress(u64, fetch::Progress),
    /// What the move-in copy of this number ended with, and the settings it wrote.
    #[cfg(any(target_os = "linux", windows))]
    MoveInDone(u64, Box<(crate::engine::move_in::Outcome, Settings)>),
    #[cfg(any(target_os = "linux", windows))]
    ChangesChecked(u64, changes::Key, Option<Vec<launch::graphics::Change>>),
    #[cfg(any(target_os = "linux", windows))]
    ChangesAnswered(u64, changes::Answered),
    Exported(u64, Result<PathBuf, io::Error>),
    Imported(
        u64,
        Result<crate::engine::list::export::Import, words::ImportProblem>,
    ),
}

/// A part the first Play downloads: its size in bytes, and the bytes of it on the disk.
#[cfg(any(target_os = "linux", windows))]
#[derive(Clone, Copy)]
struct Download {
    part: setup::Part,
    size: u64,
    have: u64,
}

/// The part a setup tells of and the bytes of it that are here, more than it has once all are.
#[cfg(any(target_os = "linux", windows))]
fn bytes_here(event: &setup::Event) -> Option<(setup::Part, u64)> {
    match event {
        setup::Event::Fetching { part, progress } => match progress.step {
            fetch::Step::Downloading | fetch::Step::Waiting => Some((*part, progress.done)),
            // Every byte is in: only the check and the unpacking are left.
            fetch::Step::Checking | fetch::Step::Unpacking => Some((*part, u64::MAX)),
        },
        setup::Event::Done { part } => Some((*part, u64::MAX)),
        setup::Event::Plan(_) | setup::Event::Fetched { .. } | setup::Event::Preparing { .. } => {
            None
        }
    }
}

/// A download's progress as a step of the window shows it.
#[cfg(any(target_os = "linux", windows))]
fn progress_shown(progress: fetch::Progress) -> Progress {
    match progress.step {
        fetch::Step::Downloading => Progress::Active {
            done: progress.done,
            total: progress.total,
        },
        fetch::Step::Waiting => Progress::Reconnecting {
            done: progress.done,
        },
        fetch::Step::Checking => Progress::Checking,
        fetch::Step::Unpacking => Progress::Unpacking,
    }
}

#[cfg(all(test, target_os = "linux"))]
mod probe {
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, PoisonError};

    use crate::engine::setup::Files;

    /// The files the window's disk-space and download checks were given.
    pub(super) struct Checked {
        pub(super) space: Option<Files>,
        pub(super) downloads: Option<Files>,
    }

    static CHECKS: Mutex<Vec<(PathBuf, Checked)>> = Mutex::new(Vec::new());

    pub(super) fn record(data_folder: &Path, space: Option<&Files>, downloads: Option<&Files>) {
        let checked = Checked {
            space: space.cloned(),
            downloads: downloads.cloned(),
        };
        CHECKS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((data_folder.to_owned(), checked));
    }

    pub(super) fn take(data_folder: &Path) -> Vec<Checked> {
        let mut checks = CHECKS.lock().unwrap_or_else(PoisonError::into_inner);
        let all = std::mem::take(&mut *checks);
        let mut mine = Vec::new();
        let mut rest = Vec::new();
        for (folder, checked) in all {
            if folder == data_folder {
                mine.push(checked);
            } else {
                rest.push((folder, checked));
            }
        }
        *checks = rest;
        mine
    }
}

/// An installed Proton the picker lists.
#[cfg(target_os = "linux")]
#[derive(Clone)]
struct Build {
    path: PathBuf,
    /// Why it cannot be picked.
    refused: Option<String>,
    /// The Proton list refuses it because it asks for a runtime SixStar does not bring, which the
    /// lists switch waives: it is then tried as it is and marked untested.
    other_runtime: bool,
}

/// What the extra folders are judged on: what the sandbox would be given at the next start.
#[cfg(target_os = "linux")]
#[derive(Clone, PartialEq, Eq)]
struct FolderInputs {
    home: PathBuf,
    config: PathBuf,
    data_folder: PathBuf,
    other_data_folders: Vec<PathBuf>,
    installed_proton: Option<PathBuf>,
    /// The game folder and the exe that are played.
    game: Vec<PathBuf>,
    /// Each extra folder and whether it is writable.
    extra: Vec<(PathBuf, bool)>,
    wayland: Option<PathBuf>,
    /// With the sandbox off, only the colon rule still applies to the extra folders: Proton's
    /// container takes its folders as one list split at `:` either way.
    sandbox_off: bool,
}

#[cfg(target_os = "linux")]
impl FolderInputs {
    /// The sandbox of the next start, as far as its folders go. Its extra folders are the person's,
    /// then the folder of the logs.
    fn sandbox(&self) -> sandbox::Sandbox {
        let shown = setup::shown_folders(&self.data_folder, self.installed_proton.as_deref());
        // The start adds the run log, which the game may write, before it is made: a writable
        // folder that holds it overlaps it as it overlaps its folder, and its folder, which the
        // game only reads here, keeps nothing in it from being written.
        let logs = sandbox::ExtraFolder {
            path: shown.logs,
            writable: false,
        };
        sandbox::Sandbox {
            person_home: self.home.clone(),
            config: self.config.clone(),
            game: shown.game,
            saves: sandbox::SaveMounts {
                private: None,
                other_data_folders: self.other_data_folders.clone(),
            },
            read_only: shown
                .read_only
                .into_iter()
                .chain(self.game.clone())
                .collect(),
            extra: self
                .extra
                .iter()
                .map(|(path, writable)| sandbox::ExtraFolder {
                    path: path.clone(),
                    writable: *writable,
                })
                .chain([logs])
                .collect(),
            controllers: Vec::new(),
            wayland: self.wayland.clone(),
            // The folders are judged alone: nothing runs.
            environment: Vec::new(),
            overrides: crate::engine::list::Overrides::strict(),
            program: PathBuf::new(),
            arguments: Vec::new(),
        }
    }
}

/// What a search answered, with the path it started from.
enum Found {
    Folder {
        picked: PathBuf,
        /// The person picked the game folder from a list of those below their pick.
        from_list: bool,
        answer: Result<FolderAnswer, Stop>,
    },
    Exe {
        picked: PathBuf,
        answer: Result<ExeAnswer, Stop>,
    },
}

/// Why the settings could not be opened, in the sentence beside Play.
enum Unopened {
    /// The data folder was refused, so nobody holds the settings.
    DataFolder(String),
    Other(String),
}

/// The desktop's window to choose in that was asked for last. The desktop can leave one unanswered
/// for good, so nothing waits for it, and an answer counts only under its number.
struct Choosing {
    number: u64,
    choice: Choice,
    /// When it was asked for: it can have asked the person about no file that came later.
    opened: SystemTime,
    #[cfg(target_os = "linux")]
    window: Arc<Window>,
}

#[cfg_attr(
    any(target_os = "linux", windows),
    expect(
        clippy::struct_excessive_bools,
        reason = "each is a fact of its own that the worker keeps"
    )
)]
struct Worker {
    parts: Parts,
    show: Box<dyn Fn(Screen) + Send>,
    sender: mpsc::Sender<Message>,
    state: Option<State>,
    /// Why the settings could not be opened: blocks Play.
    state_problem: Option<Unopened>,
    /// What the log last said of that.
    refusal_logged: String,
    /// This window has found the settings file readable, or missing, once.
    was_read: bool,
    /// Why the data folder the start found, or the one the person chose last, cannot be used.
    data_folder_problem: Option<String>,
    /// The box of the Folders page to type a path in that is open, and why it is there.
    typing_folder: Option<(FolderBox, String)>,
    /// The box whose folder a "Back to recommended" of Folders dropped: the folder typed into it
    /// before the box hands it over does not come back.
    folders_reset: Option<FolderBox>,
    /// The settings file could not be read: said until the first saved change.
    recovered: Option<String>,
    /// The last change could not be saved.
    unsaved: bool,
    /// The control of Settings that last change was made with.
    unsaved_spot: Option<Spot>,
    /// The person changed something since the start.
    touched: bool,
    screen: Screen,
    shown: Option<Screen>,
    /// The Builds page's "Request a build" row: asking GitHub which site to open, and where the
    /// last press failed to open a browser.
    request: shown::Request,
    /// The game the settings get, the folder's half and then the exe's, whatever the slots show
    /// until a pick is found good.
    halves: [Half; 2],
    search: u64,
    cancel: Option<Cancel>,
    choosing: Option<Choosing>,
    /// The windows given up that the system still shows.
    #[cfg(not(target_os = "linux"))]
    still_open: Vec<Choosing>,
    /// Counts the desktop's windows to choose in that were asked for.
    choices: u64,
    #[cfg(any(target_os = "linux", windows))]
    check: CheckRun,
    #[cfg(any(target_os = "linux", windows))]
    report: Option<Report>,
    /// What Settings changes, as the person has it. The settings file gets it at each save.
    more: Settings,
    /// The settings file as this window last read or wrote it: what differs from it on the screen
    /// is what the person changed here since.
    on_file: Settings,
    /// The part Settings opens on: the one it showed last, a section or Logs.
    settings_part: Page,
    /// The parts of the first Play as the last check counted them; `None` while the signed list
    /// names none.
    #[cfg(any(target_os = "linux", windows))]
    downloads: Option<Vec<Download>>,
    /// The list in use where no update thread could start, which else holds it.
    lists: Option<Lists>,
    /// What the Graphics page's own settings ask it to bring into view.
    lists_window: lists::Window,
    /// The Logs page's rows, in its order, with where each one's log and record lie.
    rows: Vec<crate::ui::history::Row>,
    /// Counts the reads of a log; only the last one's text is shown.
    log_read: u64,
    /// The data folder's run record, as last read for Play's strip and the Logs page.
    history: Option<state::history::Record>,
    /// The opened session's report ZIP, as made beside the window.
    report_zip: Option<Vec<u8>>,
    /// Counts the opens of a session's report; only the last answer is taken.
    report_open: u64,
    /// The report the open save dialog is for, as a ZIP under the number it was opened with.
    report_to_save: Option<(u64, Vec<u8>)>,
    /// The saves that wait for an answer about the file that lies at their place, and how many were
    /// asked about so far.
    replacing: VecDeque<place::Replacing>,
    replace_asks: i32,
    /// Counts the copies of an opened report put on the clipboard.
    report_copies: i32,
    /// The sandbox switch the last check that started was asked with.
    #[cfg(target_os = "linux")]
    checked_sandbox_off: Option<bool>,
    /// The Proton build the last check that started was asked with.
    #[cfg(target_os = "linux")]
    checked_proton: Option<Proton>,
    /// The card maker the last check that started was asked with.
    #[cfg(any(target_os = "linux", windows))]
    checked_maker: Option<CardMaker>,
    /// The card the system check last named: a later check that names none keeps it.
    #[cfg(any(target_os = "linux", windows))]
    known_card: Option<Card>,
    /// The installed Proton builds the person chose since the start, kept to choose again.
    #[cfg(target_os = "linux")]
    installed_protons: Vec<PathBuf>,
    /// The installed GE-Protons found, newest first, then those chosen since the start.
    #[cfg(target_os = "linux")]
    protons: Vec<Build>,
    /// A build the picker shows that cannot be picked, while the person looks at it.
    #[cfg(target_os = "linux")]
    viewed_proton: Option<PathBuf>,
    /// Counts the judgements of the extra folders; only the last one's answer is taken.
    #[cfg(target_os = "linux")]
    folders_judged: u64,
    /// What the extra folders were last judged on, and the answer once it came.
    #[cfg(target_os = "linux")]
    extra_judged: Option<(FolderInputs, Option<Vec<Option<String>>>)>,
    updates: Option<Arc<Updates>>,
    news: News,
    /// This program's own file, and the newer one that replaced it.
    own: selfupdate::Work,
    /// Counts the crash reports copied.
    #[cfg(any(target_os = "linux", windows))]
    copies: i32,
    /// The data folder whose game started outside the window, while the updates are held for it
    /// or the start of that game still holds the folders.
    #[cfg(any(target_os = "linux", windows))]
    external_game: Option<PathBuf>,
    /// When a game outside the window was first seen ended while its start still held the folders.
    #[cfg(any(target_os = "linux", windows))]
    letting_go: Option<Instant>,
    /// When a window refused because another launcher holds the settings or the data folder, or
    /// another program the settings file, last asked again, by [`Parts::clock`]: `None` while no
    /// such refusal stands.
    #[cfg(any(target_os = "linux", windows))]
    refused_at: Option<SystemTime>,
    /// When the data folder was last looked at for a game from outside the window.
    #[cfg(any(target_os = "linux", windows))]
    looked_outside: Instant,
    /// The last answer of a look at the game's folder and exe.
    #[cfg(any(target_os = "linux", windows))]
    looked: Option<Looked>,
    /// Whether a look at them still waits for its answer.
    #[cfg(any(target_os = "linux", windows))]
    looking: bool,
    /// When the window last got a screen, whose "2 minutes ago" is counted from then.
    #[cfg(any(target_os = "linux", windows))]
    shown_at: Instant,
    /// The job under way: the game from Play to its end, a reset of the Windows folder or winecfg.
    #[cfg(any(target_os = "linux", windows))]
    job: Option<Underway>,
    /// Counts the jobs; only the one under way is listened to.
    #[cfg(any(target_os = "linux", windows))]
    jobs: u64,
    /// How the last game ended or why the last Play failed, said until the next Play, until another
    /// title or data folder is in use or, for a failure, until it no longer holds.
    #[cfg(any(target_os = "linux", windows))]
    after: Option<After>,
    /// The display the window is shown on.
    #[cfg(any(target_os = "linux", windows))]
    display: Option<Size>,
    /// What the last reset of the Windows folder kept.
    #[cfg(target_os = "linux")]
    reset_done: Option<String>,
    /// Which of the two failed last, the reset or winecfg, and why.
    #[cfg(target_os = "linux")]
    tool_failure: Option<(Kind, String)>,
    /// Where the fix of NVIDIA's shader heap stands.
    #[cfg(windows)]
    heap: Heap,
    /// The data folder's last judgement against the two game paths, with what it was judged on.
    judged: Option<(Judgement, Result<(), String>)>,
    /// Another launcher holds the data folder while no game is judged here: the sentence Play and
    /// the notice say, and the window asks again by its clock.
    #[cfg(any(target_os = "linux", windows))]
    data_held: Option<String>,
    /// The builds beside larp's official release: what is installed, found and under way.
    #[cfg(any(target_os = "linux", windows))]
    shelf: Shelf,
    /// The test build's stand-in for an own build's repository server.
    #[cfg(test)]
    source_door: Option<sources::SourceDoor>,
    #[cfg(any(target_os = "linux", windows))]
    saves: saves::Work,
    #[cfg(any(target_os = "linux", windows))]
    steam: steam::Work,
    #[cfg(any(target_os = "linux", windows))]
    storage: storage::Work,
    #[cfg(any(target_os = "linux", windows))]
    library: mods::Library,
    /// The form that stands in the preset card's place.
    graphics_form: Option<shown::GraphicsForm>,
    /// The sentence under the preset card after an export or import.
    graphics_notice: Option<shown::GraphicsNotice>,
    /// Counts the exports and imports; only the latest answer is taken.
    export_seq: u64,
    import_seq: u64,
    exporting: Option<u64>,
    importing: Option<u64>,
    /// The changed-in-game question and its files.
    #[cfg(any(target_os = "linux", windows))]
    changes: changes::Work,
    /// A click on Play that waits, whatever it waits for, and what it was for: it starts once
    /// nothing is left to wait for, unless the person did something that would stop that start.
    #[cfg(any(target_os = "linux", windows))]
    play_kept: Option<PlayChoice>,
    /// The look, the list and the copy of the move-in.
    #[cfg(any(target_os = "linux", windows))]
    move_in: move_in::Work,
}

/// What a look at the game's folder and exe found, which counts for these two paths alone.
#[cfg(any(target_os = "linux", windows))]
struct Looked {
    folder: PathBuf,
    exe: PathBuf,
    gone: Option<Gone>,
    /// When to look at them again.
    due: Instant,
}

/// How the last game ended or why the last Play failed, as it stands beside Play.
#[cfg(any(target_os = "linux", windows))]
struct After {
    stage: Stage,
    /// Set for a Play that failed: its sentence leaves before the next Play once it no longer holds.
    failure: Option<Failure>,
    /// Set for a game that crashed.
    crash: Option<Crashed>,
    /// Set for a game that ended: what it ran with, which how it ended goes with.
    played: Option<saves::Played>,
    /// Why the backup after that game failed, until a later one is made.
    no_backup: Option<String>,
}

/// What a sentence about a failed Play is about. It leaves once the person picks something else to
/// play, and once its cause is gone.
#[cfg(any(target_os = "linux", windows))]
struct Failure {
    choice: Option<PlayChoice>,
    cause: Cause,
}

/// What the person picked to play: the build, `None` for larp's official release, and the
/// folders.
#[cfg(any(target_os = "linux", windows))]
#[derive(PartialEq, Eq)]
struct PlayChoice {
    build: Option<String>,
    paths: Judgement,
}

/// What a failed Play broke on. Whatever it is, the window's own finding of the same stands in the
/// sentence's place once it is there, and goes with it.
#[cfg(any(target_os = "linux", windows))]
enum Cause {
    /// The files of the build to start were not there, or the signed list names none for this
    /// computer: gone once they are found.
    Files,
    /// The data folder was refused: gone once it is judged anew, which then says itself what is
    /// wrong.
    DataFolder,
    /// The saves were refused, which the next look at them finds as well.
    Saves,
    /// A game of this data folder runs already: gone with it.
    Running,
    /// Something the sandbox or the sound needs is not on this computer: gone once the system check
    /// finds everything there.
    #[cfg(target_os = "linux")]
    System,
    /// These files or folders are in the way: gone once none of them is there.
    InTheWay(Vec<PathBuf>),
    /// This file or folder is not there: gone once it is.
    Absent(PathBuf),
    /// The mods, the files of one or a clash with the build's own.
    #[cfg(any(target_os = "linux", windows))]
    Mods(Box<crate::engine::mods::Error>),
    /// A mod that is on has a path at the game longer than Windows opens.
    #[cfg(windows)]
    TooLong(crate::engine::setup::TooLong),
    /// The Proton that was picked: gone once another one is.
    #[cfg(target_os = "linux")]
    Proton(Proton),
    /// The setup or the start itself, which only another try can tell anew.
    Start,
}

#[cfg(any(target_os = "linux", windows))]
impl Cause {
    /// Whether what refused the start is still there, as far as a look can tell.
    fn holds(&self, data_folder: &Path) -> bool {
        let is_there = |path: &PathBuf| path.symlink_metadata().is_ok();
        match self {
            Self::Running => launch::is_running(data_folder).unwrap_or(true),
            Self::InTheWay(paths) => paths.iter().any(is_there),
            Self::Absent(path) => !is_there(path),
            #[cfg(any(target_os = "linux", windows))]
            Self::Mods(error) => error.still_holds(data_folder),
            #[cfg(windows)]
            Self::TooLong(error) => error.still_holds(data_folder),
            // What the window looks at anyway tells the others, or only another try does.
            _ => true,
        }
    }
}

/// The fix of a small NVIDIA shader heap: larp's own `nv-profile`, run with administrator rights
/// from the official larp folder of exactly these packages, for this card.
#[cfg(windows)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct HeapFix {
    data_folder: PathBuf,
    files: Files,
    card: Card,
    /// The `larp.exe` the system check named.
    larp_exe: PathBuf,
    /// The heap to raise it to, in MiB.
    wanted: u32,
}

/// Where the fix of the shader heap stands, and for which one.
#[cfg(windows)]
enum Heap {
    Untouched,
    /// The person asked for it. `requested` once Windows was asked for the administrator rights,
    /// which is asked once and only after the files were proved.
    Raising {
        fix: HeapFix,
        requested: bool,
    },
    /// It did not run or did not hold: the sentence with the command that does it by hand stands in
    /// place of the advice.
    ByHand {
        fix: HeapFix,
        sentence: String,
    },
}

/// What stands beside Play: the sentence and the button under it come from this one value.
struct Beside {
    stage: Stage,
    /// The fix that the advice in `stage` offers, which the Elevate button runs.
    #[cfg(windows)]
    fix: Option<HeapFix>,
}

impl From<Stage> for Beside {
    /// A stage without a fix.
    fn from(stage: Stage) -> Self {
        Self {
            stage,
            #[cfg(windows)]
            fix: None,
        }
    }
}

/// What the data folder was judged on: the paths as they were at that moment.
#[derive(Clone, PartialEq, Eq)]
struct Judgement {
    data_folder: PathBuf,
    game_folder: PathBuf,
    game_exe: PathBuf,
    /// The game's title id, when its folder names one.
    title: Option<u32>,
}

/// A job under way, as far as the window shows it.
#[cfg(any(target_os = "linux", windows))]
struct Underway {
    number: u64,
    kind: Kind,
    /// The data folder the job was judged on and uses: the launcher's own claim while it runs.
    data: DataFolder,
    /// The Proton the job began with: it goes on with it, whatever Settings hold since.
    #[cfg(target_os = "linux")]
    proton: Proton,
    cancel: fetch::Cancel,
    getting: Gotten,
    /// The largest share of a batch of shaders shown so far, in thousandths; it stands until the
    /// real share passes it, and a new batch starts anew.
    shaders_furthest: Option<u16>,
    /// The switches the job began with, which a change made since does not reach.
    given: shown::Given,
    /// What a game was started with; `None` for the tools.
    run: Option<crash::Run>,
    /// The game's processes, once they run, and since when.
    started: Option<Started>,
    running_since: Option<SystemTime>,
    stopping: bool,
    status: Status,
    /// The game's sound does not reach the desktop, or the desktop's microphone the game.
    #[cfg(target_os = "linux")]
    lost: BTreeSet<Lost>,
    /// Wine's settings window is open.
    #[cfg(target_os = "linux")]
    open: bool,
    /// The person closed the window while the game ran: it closes once the game has ended.
    close_after: bool,
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Lost {
    Speakers,
    Microphone,
}

/// Which shaders a start compiles, as far as anybody knows before larp says it.
#[cfg(any(target_os = "linux", windows))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Compiles {
    /// Nobody has played here yet: all of them.
    First,
    /// A version starts that has not run here.
    Again(Recompile),
    /// Nothing says more: what larp compiled before still counts, or no game starts.
    #[default]
    Untold,
}

#[cfg(any(target_os = "linux", windows))]
impl Compiles {
    /// The longest a first start takes: whoever played for longer is past it.
    const FIRST_START: u64 = 30 * 60;

    /// What a start of the build `id` at `version` compiles, after what the record says was
    /// played. `taken` is what the signed list says of a version of larp the person just took.
    fn of(
        record: &state::history::Record,
        id: Option<&str>,
        version: &str,
        is_link: bool,
        taken: Option<Recompile>,
    ) -> Self {
        use state::history::Ending;
        let got_through = record.total() > Self::FIRST_START
            || record
                .runs()
                .iter()
                .any(|run| run.has_figures() || run.ending == Ending::ByItself);
        if !got_through {
            return Self::First;
        }
        if let Some(taken) = taken {
            return Self::Again(taken);
        }
        let mut played = record
            .runs()
            .iter()
            .filter(|run| run.build.id.as_deref() == id);
        let is_new = match id {
            // Only a version the person takes changes the official release.
            None => played.next().is_none(),
            Some(_) => played.all(|run| run.build.version != version),
        };
        match (is_new, is_link) {
            (false, _) => Self::Untold,
            (true, false) => Self::Again(Recompile::Full),
            // Nobody says how much a larp from a repository compiles again.
            (true, true) => Self::Again(Recompile::Partial),
        }
    }

    /// Whether every shader compiles, for the time that takes.
    fn all(self) -> bool {
        matches!(self, Self::First | Self::Again(Recompile::Full))
    }

    /// The sentence while larp compiles them.
    fn sentence(self) -> Option<&'static str> {
        match self {
            Self::First => Some(words::FIRST_START),
            Self::Again(shaders) => words::shaders_again(shaders),
            Self::Untold => None,
        }
    }
}

/// What the setup brings, step by step, and how fast it downloads.
#[cfg(any(target_os = "linux", windows))]
#[derive(Default)]
struct Gotten {
    compiles: Compiles,
    /// The name of the build that starts in larp's place, which its step shows.
    build: String,
    steps: Vec<(setup::Part, Step)>,
    /// The bytes the downloads that are not here yet count up to in all: every part's size, the
    /// bytes kept from earlier tries included.
    total: u64,
    /// Every part of the plan and the bytes it downloads when none of it is here yet.
    sizes: Vec<(setup::Part, u64)>,
    /// The parts of the plan that were here before, unpacked.
    here: Vec<setup::Part>,
    /// The bytes of each other part that are here, those of an earlier try included.
    received: Vec<(setup::Part, u64)>,
    /// When the first new byte came in, and the bytes of all parts that were here then.
    since: Option<(Instant, u64)>,
    /// How much of its own work each part has done, in thousandths.
    done: Vec<(setup::Part, u64)>,
    /// The largest share of the whole work shown so far: a download that starts over takes nothing
    /// back.
    furthest: u16,
}

/// Of a part that is downloaded, in thousandths: what the download is worth, and what checking it
/// adds. Unpacking takes the rest.
#[cfg(any(target_os = "linux", windows))]
const DOWNLOADED: u64 = 850;
#[cfg(any(target_os = "linux", windows))]
const CHECKED: u64 = 50;
/// All of a part's work, in the same thousandths.
#[cfg(any(target_os = "linux", windows))]
const PART_DONE: u64 = Getting::ALL_DONE as u64;

/// A rate measured over less than this says nothing about the minutes left.
#[cfg(any(target_os = "linux", windows))]
const RATE_AFTER: Duration = Duration::from_secs(2);

#[cfg(any(target_os = "linux", windows))]
impl Gotten {
    fn take(&mut self, event: setup::Event) {
        use setup::Event;
        match event {
            Event::Plan(plan) => {
                let still_to_come = || plan.iter().filter(|planned| !planned.is_here);
                self.here = plan
                    .iter()
                    .filter(|planned| planned.is_here)
                    .map(|planned| planned.part)
                    .collect();
                self.total = still_to_come().map(|planned| planned.size).sum();
                self.sizes = plan
                    .iter()
                    .map(|planned| (planned.part, planned.size))
                    .collect();
                // The bytes that are here already are the share the bar starts at, and take none of
                // the time left.
                self.received = still_to_come()
                    .map(|planned| {
                        let have = planned.size.saturating_sub(planned.download);
                        (planned.part, have)
                    })
                    .collect();
                self.done = still_to_come()
                    .map(|planned| {
                        let have = fetch::Progress {
                            step: fetch::Step::Downloading,
                            done: planned.size.saturating_sub(planned.download),
                            total: planned.size,
                        };
                        (planned.part, part_done(have))
                    })
                    .collect();
                self.steps = plan
                    .into_iter()
                    .map(|planned| {
                        let progress = if planned.is_here {
                            Progress::Done
                        } else {
                            Progress::Waiting
                        };
                        let name = match planned.part {
                            setup::Part::Build => words::build_step(&self.build, &planned.version),
                            part => words::part_name(part, &planned.version),
                        };
                        let step = Step { name, progress };
                        (planned.part, step)
                    })
                    .collect();
            }
            Event::Fetching { part, progress } => {
                let shown = progress_shown(progress);
                let end = self.end_of(part);
                let received = match progress.step {
                    fetch::Step::Downloading | fetch::Step::Waiting => progress.done,
                    fetch::Step::Checking | fetch::Step::Unpacking => end,
                };
                let before = self.received_in_all();
                put(&mut self.received, part, received.min(end));
                let now = self.received_in_all();
                if now < before {
                    // A download that starts over brings its bytes anew, and the rate with them.
                    self.since = None;
                } else if now > before && self.since.is_none() {
                    self.since = Some((Instant::now(), now));
                }
                put(&mut self.done, part, part_done(progress));
                self.set(part, shown);
            }
            // What is left of it is a moment's work at the end, beside the parts still to come: the
            // window names the part it works on now.
            Event::Fetched { part } => {
                let end = self.end_of(part);
                put(&mut self.received, part, end);
                put(&mut self.done, part, PART_DONE - 1);
                self.set(part, Progress::Done);
            }
            Event::Preparing { part } => self.set(part, Progress::Preparing),
            Event::Done { part } => {
                let end = self.end_of(part);
                put(&mut self.received, part, end);
                put(&mut self.done, part, PART_DONE);
                self.set(part, Progress::Done);
            }
        }
        self.furthest = self.furthest.max(self.share());
    }

    /// How much of the whole work is done, in thousandths and rounded down. A part weighs what it
    /// downloads, and every part a hundredth of all downloads beside that; the Windows folder,
    /// which is made and not downloaded, four of them. A part that was here before counts as done
    /// in the whole; the whole is over only with the word that every part is there.
    fn share(&self) -> u16 {
        let hundredth = u128::from(self.total.max(1));
        let (mut done, mut whole) = (0_u128, 0_u128);
        let mut over = !self.sizes.is_empty();
        for &(part, size) in &self.sizes {
            let from_events = self
                .done
                .iter()
                .find_map(|(other, done)| (*other == part).then_some(*done))
                .unwrap_or(0);
            over &= from_events >= PART_DONE;
            let part_done = if self.here.contains(&part) {
                PART_DONE
            } else {
                from_events
            };
            let beside = if part_is_made(part) { 4 } else { 1 };
            let weight = 100 * u128::from(size) + beside * hundredth;
            whole += weight * u128::from(PART_DONE);
            done += weight * u128::from(part_done.min(PART_DONE));
        }
        if over {
            return Getting::ALL_DONE;
        }
        let share = (done * u128::from(Getting::ALL_DONE))
            .checked_div(whole)
            .unwrap_or(0);
        u16::try_from(share).map_or(Getting::ALL_DONE - 1, |share| {
            share.min(Getting::ALL_DONE - 1)
        })
    }

    /// The bytes that are here of every part still to come.
    fn received_in_all(&self) -> u64 {
        self.received.iter().map(|(_, bytes)| bytes).sum()
    }

    /// The bytes of `part`'s download that its progress counts up to: its size, or nothing for a
    /// part that was here before.
    fn end_of(&self, part: setup::Part) -> u64 {
        if self.here.contains(&part) {
            return 0;
        }
        self.sizes
            .iter()
            .find_map(|(sized, bytes)| (*sized == part).then_some(*bytes))
            .unwrap_or(0)
    }

    fn set(&mut self, part: setup::Part, progress: Progress) {
        if let Some((_, step)) = self.steps.iter_mut().find(|(planned, _)| *planned == part) {
            step.progress = progress;
        }
    }

    /// What the window shows of it: the share of the whole work, and the time until the game shows,
    /// the downloads' own minutes in it once the rate says them.
    fn shown(&self) -> Getting {
        let received = self.received_in_all();
        let left = if self.sizes.is_empty() {
            None
        } else if self.total.saturating_sub(received) == 0 {
            self.compiles.all().then(|| words::SHADERS_TIME.to_owned())
        } else {
            let rate = self.since.and_then(|(since, before)| {
                time_left(
                    self.total.saturating_sub(before),
                    received.saturating_sub(before),
                    since.elapsed(),
                )
            });
            if self.compiles.all() {
                Some(words::time_to_game(rate))
            } else {
                words::time_to_files(rate)
            }
        };
        Getting {
            share: self.furthest,
            left,
            steps: self.steps.iter().map(|(_, step)| step.clone()).collect(),
        }
    }
}

/// Puts `value` beside `part`, in place of what stood there.
#[cfg(any(target_os = "linux", windows))]
fn put(values: &mut Vec<(setup::Part, u64)>, part: setup::Part, value: u64) {
    values.retain(|(other, _)| *other != part);
    values.push((part, value));
}

/// How much of its own work a part has done, in thousandths: its download, its check and its
/// unpacking one after the other. Its last thousandth comes with the word that it is there.
#[cfg(any(target_os = "linux", windows))]
fn part_done(progress: fetch::Progress) -> u64 {
    let of = |worth: u64| {
        let done = u128::from(progress.done.min(progress.total)) * u128::from(worth);
        done.checked_div(progress.total.into())
            .and_then(|done| u64::try_from(done).ok())
            .unwrap_or(0)
    };
    match progress.step {
        fetch::Step::Downloading | fetch::Step::Waiting => of(DOWNLOADED),
        fetch::Step::Checking => DOWNLOADED + of(CHECKED),
        fetch::Step::Unpacking => {
            DOWNLOADED + CHECKED + of(PART_DONE - DOWNLOADED - CHECKED).saturating_sub(1)
        }
    }
}

/// Whether the part is made on this computer instead of downloaded.
#[cfg(target_os = "linux")]
fn part_is_made(part: setup::Part) -> bool {
    part == setup::Part::WindowsFolder
}

/// Whether the part is made on this computer instead of downloaded: Windows needs none.
#[cfg(windows)]
fn part_is_made(_part: setup::Part) -> bool {
    false
}

/// The time left at the rate `received` of `total` bytes took over `elapsed`, once there is
/// enough of both to say.
#[cfg(any(target_os = "linux", windows))]
fn time_left(total: u64, received: u64, elapsed: Duration) -> Option<Duration> {
    if elapsed < RATE_AFTER || received == 0 {
        return None;
    }
    let left = total.saturating_sub(received);
    let seconds = u128::from(left) * elapsed.as_millis() / u128::from(received) / 1000;
    Some(Duration::from_secs(
        u64::try_from(seconds).unwrap_or(u64::MAX),
    ))
}

/// The share of `total` that `done` is, in thousandths and rounded down; 0 of an unknown total.
#[cfg(any(target_os = "linux", windows))]
fn thousandths(done: u64, total: u64) -> u16 {
    let share = (u128::from(done.min(total)) * 1000)
        .checked_div(total.into())
        .unwrap_or(0);
    u16::try_from(share).unwrap_or(Getting::ALL_DONE)
}

/// One check runs at a time; a reason to check again while it runs starts the next one after it.
#[cfg(any(target_os = "linux", windows))]
#[derive(Clone, Copy, PartialEq, Eq)]
enum CheckRun {
    Idle,
    Running,
    RunningThenAgain,
}

impl Worker {
    #[cfg(test)]
    fn new(parts: Parts, show: Box<dyn Fn(Screen) + Send>, sender: mpsc::Sender<Message>) -> Self {
        Self::with_own(parts, selfupdate::Work::default(), show, sender)
    }

    fn with_own(
        parts: Parts,
        own: selfupdate::Work,
        show: Box<dyn Fn(Screen) + Send>,
        sender: mpsc::Sender<Message>,
    ) -> Self {
        // A window that goes on after Relaunch says on the Updates page why.
        let goes_on = own.is_replaced();
        let mut worker = Self {
            updates: parts.updates.clone(),
            news: News::default(),
            own,
            #[cfg(any(target_os = "linux", windows))]
            copies: 0,
            #[cfg(any(target_os = "linux", windows))]
            external_game: None,
            #[cfg(any(target_os = "linux", windows))]
            letting_go: None,
            #[cfg(any(target_os = "linux", windows))]
            refused_at: None,
            #[cfg(any(target_os = "linux", windows))]
            looked_outside: Instant::now(),
            #[cfg(any(target_os = "linux", windows))]
            shown_at: Instant::now(),
            #[cfg(any(target_os = "linux", windows))]
            looked: None,
            #[cfg(any(target_os = "linux", windows))]
            looking: false,
            #[cfg(any(target_os = "linux", windows))]
            job: None,
            #[cfg(any(target_os = "linux", windows))]
            jobs: 0,
            #[cfg(any(target_os = "linux", windows))]
            after: None,
            #[cfg(any(target_os = "linux", windows))]
            display: None,
            #[cfg(target_os = "linux")]
            reset_done: None,
            #[cfg(target_os = "linux")]
            tool_failure: None,
            #[cfg(windows)]
            heap: Heap::Untouched,
            judged: None,
            #[cfg(any(target_os = "linux", windows))]
            data_held: None,
            parts,
            show,
            sender,
            state: None,
            state_problem: None,
            refusal_logged: String::new(),
            was_read: false,
            data_folder_problem: None,
            typing_folder: None,
            folders_reset: None,
            recovered: None,
            unsaved: false,
            unsaved_spot: None,
            touched: false,
            screen: Screen::default(),
            shown: None,
            request: shown::Request::default(),
            halves: <[Half; 2]>::default(),
            search: 0,
            cancel: None,
            choosing: None,
            #[cfg(not(target_os = "linux"))]
            still_open: Vec::new(),
            choices: 0,
            #[cfg(any(target_os = "linux", windows))]
            check: CheckRun::Idle,
            #[cfg(any(target_os = "linux", windows))]
            report: None,
            more: Settings::default(),
            on_file: Settings::default(),
            settings_part: Page::Settings(Section::Graphics),
            #[cfg(any(target_os = "linux", windows))]
            downloads: None,
            lists: None,
            lists_window: lists::Window::default(),
            rows: Vec::new(),
            log_read: 0,
            history: None,
            report_zip: None,
            report_open: 0,
            report_to_save: None,
            replacing: VecDeque::new(),
            replace_asks: 0,
            report_copies: 0,
            #[cfg(target_os = "linux")]
            checked_sandbox_off: None,
            #[cfg(target_os = "linux")]
            checked_proton: None,
            #[cfg(any(target_os = "linux", windows))]
            checked_maker: None,
            #[cfg(any(target_os = "linux", windows))]
            known_card: None,
            #[cfg(target_os = "linux")]
            installed_protons: Vec::new(),
            #[cfg(target_os = "linux")]
            protons: Vec::new(),
            #[cfg(target_os = "linux")]
            viewed_proton: None,
            #[cfg(target_os = "linux")]
            folders_judged: 0,
            #[cfg(target_os = "linux")]
            extra_judged: None,
            #[cfg(any(target_os = "linux", windows))]
            shelf: Shelf::default(),
            #[cfg(test)]
            source_door: None,
            #[cfg(any(target_os = "linux", windows))]
            saves: saves::Work::default(),
            #[cfg(any(target_os = "linux", windows))]
            steam: steam::Work::default(),
            #[cfg(any(target_os = "linux", windows))]
            storage: storage::Work::default(),
            #[cfg(any(target_os = "linux", windows))]
            library: mods::Library::default(),
            graphics_form: None,
            graphics_notice: None,
            export_seq: 0,
            import_seq: 0,
            exporting: None,
            importing: None,
            #[cfg(any(target_os = "linux", windows))]
            changes: changes::Work::default(),
            #[cfg(any(target_os = "linux", windows))]
            play_kept: None,
            #[cfg(any(target_os = "linux", windows))]
            move_in: move_in::Work::default(),
        };
        if goes_on {
            worker.settings_part = Page::Settings(Section::Updates);
            worker.screen.page = worker.settings_part;
        }
        worker
    }

    /// Runs until the window is gone. Gives back what starts the new file when the window closed
    /// for Relaunch.
    fn run(mut self, receiver: &mpsc::Receiver<Message>) -> Option<Relaunch> {
        self.start_self_update();
        if self.updates.is_none()
            && let Ok(folders) = &self.parts.folders
        {
            self.lists = Some(Lists::open(&folders.config));
        }
        self.open_state();
        #[cfg(any(target_os = "linux", windows))]
        self.move_in_start();
        self.look_again();
        self.show();
        loop {
            let message = self.next(receiver)?;
            match message {
                Message::Quit => {
                    self.quit();
                    self.finish_search(receiver);
                    #[cfg(any(target_os = "linux", windows))]
                    self.finish_saves_on_close(receiver);
                    return self.own.leave();
                }
                // This and `QuestionOpened` show nothing new, and a new screen reads the game's folder:
                // on a drive that never answers, that would keep the closing program running.
                Message::WindowClosed(size) => {
                    self.keep_window_size(size);
                    continue;
                }
                Message::Event(event) => {
                    if self.takes(&event) {
                        self.event(event);
                    }
                }
                Message::PageShown => self.page_shown(),
                Message::SelfUpdate(started) => self.self_update_started(*started),
                #[cfg(any(target_os = "linux", windows))]
                Message::Mod(reply) => self.mod_reply(reply),
                #[cfg(any(target_os = "linux", windows))]
                Message::MoveInLooked(number, list) => self.move_in_looked(number, *list),
                #[cfg(any(target_os = "linux", windows))]
                Message::MoveInProgress(number, progress) => {
                    if !self.move_in_progress(number, progress) {
                        continue;
                    }
                }
                #[cfg(any(target_os = "linux", windows))]
                Message::MoveInDone(number, done) => {
                    let (outcome, settings) = *done;
                    self.move_in_done(number, &outcome, &settings);
                }
                // Whatever the person installed, plugged in or fixed meanwhile.
                Message::Front => self.front(),
                Message::QuestionOpened => {
                    self.forget_kept_play();
                    continue;
                }
                Message::RequestOpened(site, opened) => self.request_opened(site, opened),
                #[cfg(any(target_os = "linux", windows))]
                Message::SaveGarageOpened(opened) => self.save_garage_opened(opened),
                #[cfg(any(target_os = "linux", windows))]
                Message::Job(number, told) => self.told(number, told),
                #[cfg(any(target_os = "linux", windows))]
                Message::Saves(number, answer) => self.saves_answered(number, *answer),
                #[cfg(any(target_os = "linux", windows))]
                Message::Looked(looked) => {
                    let changed = self.take_look(looked);
                    self.retry_changed_saves();
                    if !changed {
                        continue;
                    }
                }
                #[cfg(any(target_os = "linux", windows))]
                Message::StorageProgress(number, progress) => {
                    self.storage_progress(number, &progress);
                }
                #[cfg(any(target_os = "linux", windows))]
                Message::StorageMeasured(number, result) => {
                    self.storage_measured(number, result);
                }
                #[cfg(any(target_os = "linux", windows))]
                Message::StorageCleared(number, result) => {
                    self.storage_cleared(number, result);
                }
                #[cfg(any(target_os = "linux", windows))]
                Message::StorageOpened(number, opened) => self.storage_opened(number, opened),
                #[cfg(any(target_os = "linux", windows))]
                Message::SteamAdded(number, report) => self.steam_added(number, &report),
                #[cfg(any(target_os = "linux", windows))]
                Message::BuildsSeen(look, seen) => self.builds_seen(look, seen),
                #[cfg(any(target_os = "linux", windows))]
                Message::LookedUp(check, id, repository, answer) => {
                    self.looked_up(check, id, &repository, answer);
                }
                #[cfg(any(target_os = "linux", windows))]
                Message::BuildsChecked(check) => self.builds_checked(check),
                #[cfg(any(target_os = "linux", windows))]
                Message::BuildWorked(number, worked) => self.build_worked(number, worked),
                #[cfg(any(target_os = "linux", windows))]
                Message::LookedUpOwn(check, id, repository, maker, answer) => {
                    self.own_looked_up(check, &id, &repository, maker, *answer);
                }
                #[cfg(any(target_os = "linux", windows))]
                Message::OwnLooked(id, repository, source, maker, stamp, answer) => {
                    self.own_looked(&id, &repository, &source, maker, stamp, *answer);
                }
                #[cfg(windows)]
                Message::HeapProved(fix, proved) => self.heap_proved(fix, proved),
                #[cfg(windows)]
                Message::Raised(fix, raised) => self.raised(*fix, raised),
                #[cfg(any(target_os = "linux", windows))]
                Message::Display(size) => self.display = Some(size),
                Message::Update(event) => {
                    self.update_told(event);
                }
                Message::NewLauncher(number, told) => self.launcher_told(number, told),
                Message::Chosen(number, answer) => self.chosen(number, answer),
                Message::Found(search, found) => {
                    if search == self.search {
                        self.cancel = None;
                        self.found(found);
                        self.save();
                    }
                }
                Message::Slow(search) => {
                    if search == self.search {
                        for slot in [&mut self.screen.folder, &mut self.screen.exe] {
                            if let Slot::Searching { slow, .. } = slot.beneath_mut() {
                                *slow = true;
                            }
                        }
                    }
                }
                #[cfg(any(target_os = "linux", windows))]
                Message::Checked(report, downloads) => self.checked(report, downloads),
                Message::LogRead(read, lines) => {
                    if read == self.log_read {
                        self.screen.logs.text = lines.map_or(LogText::Unreadable, LogText::Read);
                    }
                }
                Message::ReportOpened(number, built) => self.report_opened(number, built),
                Message::ReportSaved(number, result) => self.report_saved(number, result),
                Message::Replace(replacing) => self.ask_to_replace(*replacing),
                #[cfg(target_os = "linux")]
                Message::Protons(builds) => {
                    self.protons = builds;
                    if let Some(viewed) = &self.viewed_proton
                        && !self.protons.iter().any(|build| build.path == *viewed)
                    {
                        self.viewed_proton = None;
                    }
                }
                #[cfg(target_os = "linux")]
                Message::FoldersJudged(judged, verdicts) => {
                    if judged == self.folders_judged
                        && let Some((_, answer)) = &mut self.extra_judged
                    {
                        *answer = Some(verdicts);
                    }
                }
                #[cfg(any(target_os = "linux", windows))]
                Message::ChangesChecked(number, key, opened) => {
                    self.changes_checked(number, &key, opened);
                }
                #[cfg(any(target_os = "linux", windows))]
                Message::ChangesAnswered(number, answered) => {
                    self.changes_answered(number, answered);
                }
                Message::Exported(number, result) => self.exported(number, result),
                Message::Imported(number, result) => self.imported(number, result),
            }
            self.go_on_with_play();
            self.go_on_with_relaunch();
            self.show();
        }
    }

    /// The next message; `None` once nobody can send one. While a game started outside the window
    /// holds the folders, or Relaunch is on show, who holds the data folder is looked at by the
    /// clock, however many messages come in between; and a window refused because another launcher
    /// holds the settings or the data folder asks again by its clock until they open. The look at
    /// the game's folder and exe has a tick of its own.
    #[cfg(any(target_os = "linux", windows))]
    fn next(&mut self, receiver: &mpsc::Receiver<Message>) -> Option<Message> {
        loop {
            let minute_left = self.minute_left();
            if minute_left.is_some_and(|left| left.is_zero()) {
                self.minute_passed();
                continue;
            }
            let look_left = self.look_left();
            if look_left.is_some_and(|left| left.is_zero()) {
                self.looking = true;
                self.start_look();
                continue;
            }
            let soonest = minute_left.into_iter().chain(look_left).min();
            let watched = self.external_game.is_some() || self.watching_relaunch();
            let watch_left =
                watched.then(|| EXTERNAL_POLL.saturating_sub(self.looked_outside.elapsed()));
            let refused_left = self.refused_left();
            let (left, refused_next) = match (watch_left, refused_left) {
                (Some(watch), Some(refused)) => {
                    if watch < refused {
                        (watch, false)
                    } else {
                        (refused, true)
                    }
                }
                (Some(watch), None) => (watch, false),
                (None, Some(refused)) => (refused, true),
                (None, None) if soonest.is_none() => return receiver.recv().ok(),
                (None, None) => (Duration::MAX, false),
            };
            let wait = soonest.map_or(left, |soonest| soonest.min(left));
            if !wait.is_zero() {
                match receiver.recv_timeout(wait) {
                    Ok(message) => return Some(message),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => return None,
                }
            }
            if wait < left {
                continue;
            }
            if refused_next {
                // The clock says whether the time to ask again has come: a timeout can be a
                // moment early or the clock moved back, and then the wait goes on.
                if self.refused_left().is_some_and(|left| left.is_zero()) {
                    self.ask_again();
                    self.show();
                }
                continue;
            }
            self.watch_external_game();
            self.look_outside();
            self.looked_outside = Instant::now();
            self.show();
        }
    }

    /// The next message; `None` once nobody can send one. macOS starts no game, from outside the
    /// window or in it.
    #[cfg(not(any(target_os = "linux", windows)))]
    fn next(&self, receiver: &mpsc::Receiver<Message>) -> Option<Message> {
        receiver.recv().ok()
    }

    /// Asks again what the person may have installed, plugged in, fixed or changed in another
    /// window: the list and the versions taken, the system check, the builds in the data folder,
    /// the installed Protons, the extra folders and the mods.
    fn look_again(&mut self) {
        self.catch_up();
        #[cfg(any(target_os = "linux", windows))]
        {
            self.start_check();
            self.look_at_builds();
        }
        #[cfg(target_os = "linux")]
        {
            self.find_protons();
            self.extra_judged = None;
        }
        #[cfg(any(target_os = "linux", windows))]
        self.library.reload();
    }

    /// The window is gone while a search runs, as after a path was typed and the window closed:
    /// its answer still counts when it comes before a person would wait for a word, and the path
    /// that was typed stays alone when the search is still running after that wait.
    fn finish_search(&mut self, receiver: &mpsc::Receiver<Message>) {
        let end = Instant::now() + PATIENCE;
        while self.cancel.is_some() {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match receiver.recv_timeout(left) {
                Ok(Message::Found(search, found)) if search == self.search => {
                    self.cancel = None;
                    self.found(found);
                    self.save();
                }
                #[cfg(any(target_os = "linux", windows))]
                Ok(Message::Saves(number, answer)) => self.saves_answered(number, *answer),
                Ok(_) => {}
                Err(_) => break,
            }
        }
        if self.cancel.is_some() {
            self.keep_typed_search();
        }
    }

    fn log(&self, what: &str, error: &dyn Display) {
        (self.parts.log)(&format!("{what}: {error}"));
    }

    /// Logs why the data folder cannot be used now; a game not chosen yet is no error.
    fn log_data_folder(&self, error: &StartError) {
        if !matches!(error, StartError::GameNotChosen) {
            self.log("the data folder", error);
        }
    }

    /// Claims the folders and reads the settings. A start that could not open them still shows
    /// the window, with the reason beside Play.
    fn open_state(&mut self) {
        let folders = match &self.parts.folders {
            Ok(folders) => folders.clone(),
            Err(error) => {
                self.log("the folders", error);
                self.state_problem = Some(Unopened::Other(words::folder_error(error)));
                #[cfg(any(target_os = "linux", windows))]
                {
                    self.refused_at = None;
                }
                return;
            }
        };
        // A start from outside the window holds the folders while its game runs: the window says so
        // instead of that another window is open. Every job of the window takes that lock too, and so
        // does its work on the saves. While another window only gets something ready, the claim
        // below names that window.
        let found = Settings::load(&folders.config);
        self.was_read |= found.unreadable.is_none();
        let chosen = found
            .settings
            .data_folder
            .unwrap_or_else(|| folders.data.clone());
        #[cfg(any(target_os = "linux", windows))]
        let (ended_outside, preparing) = {
            let holder = if self.held_data(&chosen).is_some() {
                Ok(None)
            } else {
                held_by(&chosen)
            };
            let holder = match holder {
                Ok(holder) => holder,
                Err(error) => {
                    self.log("checking the game lock", &error);
                    #[cfg(target_os = "linux")]
                    {
                        let why = words::mod_error(&crate::engine::mods::Error::GameState(error));
                        self.state_problem = Some(Unopened::Other(why));
                        self.refused_at = None;
                        if !self.touched {
                            self.load(&Settings::load(&folders.config).settings);
                        }
                        return;
                    }
                    // The saves refuse that lock there, and Play with them.
                    #[cfg(windows)]
                    None
                }
            };
            if holder == Some(Holder::Game) {
                if let Some(updates) = &self.updates {
                    updates.game_started();
                }
                self.cancel_launcher();
                self.external_game = Some(chosen);
                self.letting_go = None;
                self.refused_at = None;
                self.state_problem = Some(Unopened::Other(words::RUNNING_ELSEWHERE.to_owned()));
                if !self.touched {
                    self.load(&Settings::load(&folders.config).settings);
                }
                return;
            }
            let game_job = self.job.as_ref().is_some_and(|job| job.kind == Kind::Game);
            let released = self.external_game.take().is_some();
            // A game outside the window ended: the one it watched, or the one its update check was
            // held for from the start.
            let held = self.updates.as_deref().is_some_and(Updates::is_held);
            let ended_outside = !game_job && (released || held);
            if ended_outside && let Some(updates) = &self.updates {
                updates.game_ended();
                self.take_waiting_offers();
            }
            if ended_outside {
                self.changes_ended();
            }
            (ended_outside, holder == Some(Holder::Setup))
        };
        // A choice that was not saved stays said until the next one.
        self.data_folder_problem
            .take_if(|why| why != words::DATA_FOLDER_NOT_SAVED);
        let answering = self.own.answering.as_ref();
        match State::open_holding(folders.clone(), self.held_data(&chosen), answering) {
            Ok(state) => {
                #[cfg(any(target_os = "linux", windows))]
                {
                    self.letting_go = None;
                    self.refused_at = None;
                }
                self.state_problem = None;
                let recovered = state
                    .recovered()
                    .map(|recovered| words::recovered(recovered, self.parts.home.as_deref()));
                if self.touched {
                    self.adopt(state);
                } else {
                    self.load(state.settings());
                    self.state = Some(state);
                }
                // After the save in [`Self::adopt`], which is no change of the person's now.
                self.recovered = recovered;
            }
            Err(error) => {
                // A window that finds the claim held asks the holder too: at a `yes` it ends as a
                // second start does, closing itself.
                #[cfg(any(target_os = "linux", windows))]
                if answering.is_some()
                    && matches!(error, StartError::ConfigInUse { .. })
                    && state::ask(&folders.config)
                {
                    (self.parts.log)(words::ALREADY_OPEN);
                    self.refused_at = None;
                    self.screen.close = true;
                    return;
                }
                // A refused window asks again each second: the log gets each refusal once.
                let refusal = error.to_string();
                if self.state_problem.is_none() || self.refusal_logged != refusal {
                    self.log("the settings", &refusal);
                    self.refusal_logged = refusal;
                }
                #[cfg(any(target_os = "linux", windows))]
                let held_elsewhere = matches!(
                    error,
                    StartError::ConfigInUse { .. }
                        | StartError::DataInUse { .. }
                        | StartError::SettingsHeld { .. }
                );
                #[cfg(any(target_os = "linux", windows))]
                if (preparing || ended_outside) && held_elsewhere {
                    // The start of that game lets go of the folders once it has said how it ended,
                    // and one that gets a game ready may play it first.
                    let since = self.letting_go.get_or_insert_with(Instant::now);
                    if preparing {
                        *since = Instant::now();
                    }
                    if since.elapsed() < LETTING_GO {
                        self.external_game = Some(chosen);
                    } else {
                        self.letting_go = None;
                    }
                }
                let sentence = words::start_error(&error, self.parts.home.as_deref());
                self.state_problem = Some(match error {
                    StartError::DataFolder(_) => {
                        self.data_folder_problem = Some(sentence.clone());
                        Unopened::DataFolder(sentence)
                    }
                    StartError::ConfigFolder { .. }
                    | StartError::ConfigInUse { .. }
                    | StartError::DataInUse { .. }
                    | StartError::SettingsHeld { .. }
                    | StartError::GameNotChosen
                    | StartError::Unrecorded(_)
                    | StartError::NotUsed { .. } => Unopened::Other(sentence),
                });
                if !self.touched {
                    self.load(&Settings::load(&folders.config).settings);
                }
                #[cfg(any(target_os = "linux", windows))]
                {
                    // Another launcher holding the settings or the data folder, or another program
                    // the settings file, may let go at any moment: the window asks again by its
                    // clock until they open.
                    self.refused_at = held_elsewhere.then(|| (self.parts.clock)());
                }
            }
        }
    }

    /// The window came to the front, or the settings another launcher held opened at last:
    /// whatever the person fixed or changed meanwhile is looked at again.
    fn front(&mut self) {
        #[cfg(any(target_os = "linux", windows))]
        self.refresh_saves();
        #[cfg(any(target_os = "linux", windows))]
        if let Some(looked) = &mut self.looked {
            looked.due = Instant::now();
        }
        if self.state.is_none() {
            self.open_state();
        }
        #[cfg(any(target_os = "linux", windows))]
        self.recheck_changes();
        self.look_again();
        self.judged = None;
        #[cfg(any(target_os = "linux", windows))]
        if matches!(self.failed_on(), Some(Cause::DataFolder)) {
            self.after = None;
        } else {
            self.look_at_failure();
        }
    }

    /// The game's two paths as the slots hold them.
    #[cfg(any(target_os = "linux", windows))]
    fn game_paths(&self) -> Option<(&Path, &Path)> {
        Some((self.screen.folder.path()?, self.screen.exe.path()?))
    }

    /// The last look's answer, while it is for the paths the slots hold now.
    #[cfg(any(target_os = "linux", windows))]
    fn looked(&self) -> Option<&Looked> {
        let paths = self.game_paths()?;
        self.looked
            .as_ref()
            .filter(|looked| (looked.folder.as_path(), looked.exe.as_path()) == paths)
    }

    /// How long until the next look at the game's folder and exe: none for paths without an answer.
    /// `None` while one waits, a game runs here or outside, or a slot holds no path.
    #[cfg(any(target_os = "linux", windows))]
    fn look_left(&self) -> Option<Duration> {
        let game_runs =
            self.external_game.is_some() || self.job.as_ref().is_some_and(|job| job.kind.is_game());
        if self.looking || game_runs {
            return None;
        }
        self.game_paths()?;
        Some(self.looked().map_or(Duration::ZERO, |looked| {
            looked.due.saturating_duration_since(Instant::now())
        }))
    }

    /// Looks at the game's folder and exe on a thread of its own, which a drive that does not
    /// answer holds up alone.
    #[cfg(any(target_os = "linux", windows))]
    fn start_look(&self) {
        let Some((folder, exe)) = self.game_paths() else {
            return;
        };
        let (folder, exe) = (folder.to_owned(), exe.to_owned());
        let look = Arc::clone(&self.parts.look);
        let sender = self.sender.clone();
        self.spawn("look", move || {
            let gone = look(&folder, &exe);
            let due = Instant::now() + LOOK_EVERY;
            let looked = Looked {
                folder,
                exe,
                gone,
                due,
            };
            deliver(&sender, Message::Looked(looked));
        });
    }

    /// Takes a look's answer, unless other paths were picked meanwhile, and says whether it changed
    /// the line beside Play.
    #[cfg(any(target_os = "linux", windows))]
    fn take_look(&mut self, looked: Looked) -> bool {
        self.looking = false;
        if self.game_paths() != Some((&looked.folder, &looked.exe)) {
            return false;
        }
        let before = self.gone_stage();
        self.looked = Some(looked);
        let now = self.gone_stage();
        let refused = now.is_none()
            && (before.is_some() || self.saves.title.is_none() && !self.saves.reading);
        if refused {
            // The saves were refused while the game was gone.
            self.refresh_saves();
        }
        let failed = self.failed_on().is_some();
        self.look_at_failure();
        before != now || refused || failed != self.failed_on().is_some()
    }

    /// Why Play is off while the game's folder or exe is gone.
    #[cfg(any(target_os = "linux", windows))]
    fn gone_stage(&self) -> Option<Stage> {
        let gone = self.looked()?.gone.as_ref()?;
        let sentence = words::game_gone(gone, self.parts.home.as_deref());
        Some(Stage::Blocked(sentence))
    }

    /// How long until a refused window asks again for the folders another launcher holds; `None`
    /// while no such refusal stands or a game started outside is looked after by its own rule.
    #[cfg(any(target_os = "linux", windows))]
    fn refused_left(&self) -> Option<Duration> {
        if self.external_game.is_some() {
            return None;
        }
        let asked = self.refused_at?;
        // A clock moved back since the last ask counts as the wait being over: asking now takes
        // the new time as the start.
        let waited = (self.parts.clock)()
            .duration_since(asked)
            .unwrap_or(REFUSED_POLL);
        Some(REFUSED_POLL.saturating_sub(waited))
    }

    /// Asks again for the settings and the data folder another launcher held. Once they open,
    /// everything the window shows is looked at as when it comes to the front; until then only
    /// the folders are asked for.
    #[cfg(any(target_os = "linux", windows))]
    fn ask_again(&mut self) {
        if let Some(state) = &self.state {
            // Still held: judging anew would say the same and write it to the log each second.
            if state.data_held_by_another() {
                self.refused_at = Some((self.parts.clock)());
                return;
            }
            // Only the data folder was held: `show` judges it anew.
            self.refused_at = None;
            self.judged = None;
            return;
        }
        self.open_state();
        if self.state.is_some() {
            self.front();
        }
    }

    /// Lets go once the game started outside the window has ended, without waiting for the window
    /// to come back to the front.
    #[cfg(any(target_os = "linux", windows))]
    fn watch_external_game(&mut self) {
        let Some(chosen) = self.external_game.as_ref() else {
            return;
        };
        // What another window got ready may run by now, and the window says so then.
        let says_running = matches!(
            &self.state_problem,
            Some(Unopened::Other(why)) if why == words::RUNNING_ELSEWHERE
        );
        match launch::holder(chosen) {
            Ok(None) => {}
            Ok(Some(Holder::Game)) if !says_running => {}
            Ok(Some(_)) | Err(_) => return,
        }
        self.open_state();
        if self.external_game.is_some() {
            return;
        }
        self.look_again();
        self.judged = None;
    }

    /// Shows what the settings keep.
    fn load(&mut self, settings: &Settings) {
        self.load_paths(settings);
        self.load_rest(settings);
        self.on_file = settings.clone();
    }

    /// Takes the settings just opened, which another window can have changed since this one read
    /// them: only what the person changed here goes on top.
    fn adopt(&mut self, mut state: State) {
        let file = state.settings().clone();
        let mut mine = self.on_file.clone();
        self.keep(&mut mine);
        let mut settings = mine.on_top_of(&self.on_file, file.clone());
        // An own build this window chose may be gone: another window removed it meanwhile.
        if settings.build != file.build
            && settings.build.as_deref().is_some_and(|id| {
                engine_builds::is_own_id(id) && settings.own_builds.find_id(id).is_none()
            })
        {
            settings.build.clone_from(&file.build);
        }
        if !self.keeps_the_game_of(&settings) {
            self.load_paths(&settings);
        }
        self.load_rest(&settings);
        self.on_file = file;
        *state.settings_mut() = settings;
        self.state = Some(state);
        self.save();
    }

    /// Everything of [`Self::load`] but the two paths.
    fn load_rest(&mut self, settings: &Settings) {
        self.screen.allowed = [
            (Access::Sound, settings.sound),
            (Access::Controller, settings.controllers),
            (Access::Network, settings.network),
            (Access::Microphone, settings.microphone),
        ]
        .into_iter()
        .filter_map(|(access, on)| on.then_some(access))
        .collect::<BTreeSet<_>>();
        // The running check follows the switch another window moved.
        if settings.daily_update_check != self.more.daily_update_check
            && let Some(updates) = &self.updates
        {
            updates.set_daily(settings.daily_update_check);
        }
        // And so do the hosts it asks.
        if settings.sources != self.more.sources {
            self.set_hosts(settings);
        }
        self.more = settings.clone();
        // Only the first screen of a start maximizes: the person may make the window smaller after.
        if self.shown.is_none() {
            self.screen.maximize = settings.start_maximized;
        }
        #[cfg(target_os = "linux")]
        if let Proton::Installed { path, .. } = &settings.proton
            && !self.installed_protons.contains(path)
        {
            self.installed_protons.push(path.clone());
        }
    }

    /// Puts the game and the switches on the screen into `settings`.
    fn keep(&self, settings: &mut Settings) {
        self.keep_game(settings);
        let allowed = |access| self.screen.allowed.contains(&access);
        settings.sound = allowed(Access::Sound);
        settings.controllers = allowed(Access::Controller);
        settings.network = allowed(Access::Network);
        settings.microphone = allowed(Access::Microphone);
        settings.take_pages(&self.more);
    }

    /// Saves what [`Self::keep`] takes from the screen, when the settings are open.
    fn save(&mut self) {
        let Some(mut state) = self.state.take() else {
            return;
        };
        self.keep(state.settings_mut());
        // A change of Settings names its control after this.
        self.unsaved_spot = None;
        match state.save() {
            Ok(()) => {
                self.unsaved = false;
                self.recovered = None;
                self.on_file = state.settings().clone();
                self.set_hosts(&self.more);
            }
            Err(error) => {
                self.log("saving the settings", &error);
                self.unsaved = true;
            }
        }
        self.state = Some(state);
        #[cfg(any(target_os = "linux", windows))]
        let game = self.state.as_ref().map(|state| {
            (
                state.settings().game_folder.clone(),
                state.settings().game_exe.clone(),
            )
        });
        #[cfg(any(target_os = "linux", windows))]
        if let Some(game) = game
            && !self.more.move_in_done
            && self
                .move_in
                .looked_game
                .as_ref()
                .is_some_and(|looked| *looked != game)
        {
            self.move_in_look();
        }
    }

    /// Has the update check ask the hosts of these settings from now on.
    fn set_hosts(&self, settings: &Settings) {
        if let Some(updates) = &self.updates {
            let hosts = settings.sources.valid_hosts();
            updates.set_hosts(hosts.map(str::to_owned).collect());
        }
    }

    #[cfg(target_os = "linux")]
    fn sandbox_off(&self) -> bool {
        self.more.sandbox_off
    }

    /// Takes the system check's answer: the report and the downloads of the first Play.
    #[cfg(any(target_os = "linux", windows))]
    fn checked(&mut self, report: Report, downloads: Option<Vec<Download>>) {
        let maker_before = self
            .report
            .as_ref()
            .and_then(|last| last.card.as_ref())
            .and_then(CardMaker::of);
        let current = report.card.as_ref().and_then(CardMaker::of);
        if let Some(card) = report.card.clone() {
            self.known_card = Some(card);
        }
        // A missing card keeps the official package, not the old card's offers.
        let maker = self.known_card.as_ref().and_then(CardMaker::of);
        #[cfg(target_os = "linux")]
        if matches!(self.failed_on(), Some(Cause::System))
            && !report.problems.iter().any(Problem::blocks)
        {
            self.after = None;
        }
        self.report = Some(report);
        if current != maker_before {
            self.look_at_builds();
        }
        if let Some(updates) = &self.updates {
            updates.set_maker(maker);
        }
        self.downloads = downloads;
        self.files_looked_for();
        #[cfg(windows)]
        self.forget_other_heap();
        // A maker other than the one the check began with picks another larp, whose size the check
        // judges the space on.
        let again = self.check == CheckRun::RunningThenAgain || self.checked_maker != maker;
        self.check = CheckRun::Idle;
        if again {
            self.start_check();
        }
    }

    #[cfg(any(target_os = "linux", windows))]
    fn start_check(&mut self) {
        if self.check != CheckRun::Idle {
            self.check = CheckRun::RunningThenAgain;
            return;
        }
        self.check = CheckRun::Running;
        self.checked_maker = self.known_card.as_ref().and_then(CardMaker::of);
        let data_folder = self.data_folder().unwrap_or_else(|| PathBuf::from("/"));
        let ask = Arc::clone(&self.parts.check);
        let sender = self.sender.clone();
        // The card of the last check picks larp's release, whose size the space is judged on.
        let card = self.known_card.clone();
        let card = if self.more.build.is_some() {
            self.current_build_card().cloned()
        } else {
            card
        };
        let updates = self.updates.clone();
        #[cfg(target_os = "linux")]
        let (sandbox_off, trial, hdr) = {
            let sandbox_off = self.sandbox_off();
            self.checked_sandbox_off = Some(sandbox_off);
            self.checked_proton = Some(self.more.proton.clone());
            (sandbox_off, Arc::clone(&self.parts.trial), self.more.hdr)
        };
        let settings = self.more.clone();
        let chosen_build = settings.build.is_some();
        let files_for = move |card: Option<&Card>, data_folder: &Path| {
            let updates = updates.as_ref()?;
            engine_builds::start_files(updates, card, &settings, data_folder).ok()
        };
        self.spawn("check", move || {
            let files = files_for(card.as_ref(), &data_folder);
            let to_download = files
                .as_ref()
                .map_or(0, |files| setup::space_needed(&data_folder, files));
            #[cfg(target_os = "linux")]
            let build = files
                .as_ref()
                .and_then(|files| files.build.as_ref())
                .map(engine_builds::installed_saves_id);
            let needs = Needs {
                #[cfg(target_os = "linux")]
                sandbox: if sandbox_off { Sandbox::Off } else { trial() },
                #[cfg(windows)]
                sandbox: Sandbox::Off,
                // larp's package, the runtime beside it and the shader heap are read once a
                // release is unpacked there and its files are proved to be the release's.
                #[cfg(windows)]
                larp: files
                    .as_ref()
                    .and_then(|files| setup::larp_to_check(&data_folder, files)),
                #[cfg(target_os = "linux")]
                nvidia_shader_cache: setup::nvidia_shader_cache(&data_folder, build.as_deref()),
                data_folder,
                to_download,
                for_shaders: hardware::SHADER_SPACE,
                // The official larp's documents name no processor feature its build needs.
                cpu_features: &[],
                #[cfg(target_os = "linux")]
                hdr,
            };
            let report = ask(&needs);
            // The card this check found picks larp's release, so a larp that differs by card
            // maker is counted from the first answer. Only official files keep the last maker.
            let previous = if chosen_build { None } else { card.as_ref() };
            let card = report.card.as_ref().or(previous);
            let planned = files_for(card, &needs.data_folder);
            let downloads = planned.as_ref().map(|files| {
                setup::downloads(files)
                    .into_iter()
                    .map(|(part, package)| Download {
                        part,
                        size: package.size,
                        have: fetch::have(&needs.data_folder, package),
                    })
                    .collect()
            });
            #[cfg(all(test, target_os = "linux"))]
            probe::record(&needs.data_folder, files.as_ref(), planned.as_ref());
            deliver(&sender, Message::Checked(report, downloads));
        });
    }

    /// A thread that cannot start leaves its work undone, and the terminal says why.
    fn spawn(&self, name: &str, work: impl FnOnce() + Send + 'static) {
        if let Err(error) = thread::Builder::new().name(name.to_owned()).spawn(work) {
            self.log(&format!("the {name} thread"), &error);
        }
    }

    fn event(&mut self, event: Event) {
        // Something else done on Play takes the result of BRING OVER away.
        if !matches!(event, Event::MoveIn(_))
            && matches!(
                event,
                Event::Play
                    | Event::Stop
                    | Event::ChooseFolder
                    | Event::ChooseExe
                    | Event::Typed(..)
                    | Event::StopTyping(_)
                    | Event::PickMatch(..)
                    | Event::Allow(..)
                    | Event::PickProfile(_)
                    | Event::OpenBuildSheet
                    | Event::CloseBuildSheet
            )
        {
            self.screen.move_in.result = None;
        }
        let dropped_folder = self.folders_reset.take();
        if let Event::TypedFolder(folder, _) = &event
            && dropped_folder == Some(*folder)
        {
            // Where the section scrolls, its reset reaches the launcher before the box hands
            // over what was typed: the reset stands and the dropped folder does not come back.
            self.stop_typing_folder(*folder);
            return;
        }
        #[cfg(any(target_os = "linux", windows))]
        if matches!(event, Event::Play | Event::ApplyFix | Event::TryBuild(..)) {
            self.catch_up();
        }
        match event {
            Event::ChooseFolder => self.choose(Choice::Slot(Which::Folder)),
            Event::ChooseExe => self.choose(Choice::Slot(Which::Exe)),
            Event::ChooseDataFolder => self.choose(Choice::DataFolder),
            Event::AddExtraFolder => self.choose(Choice::ExtraFolder),
            Event::TypedFolder(FolderBox::Data, path) => {
                let path = typed_path(self.shown_data_folder().as_deref(), path);
                match self.refuse_missing(&path) {
                    Ok(()) => self.take_folder(FolderBox::Data, path),
                    Err(error) => {
                        self.stop_typing_folder(FolderBox::Data);
                        self.log("the data folder typed", &error);
                        let refused = words::start_error(&error, self.parts.home.as_deref());
                        self.data_folder_problem = Some(refused);
                    }
                }
            }
            Event::TypedFolder(FolderBox::Extra, path) => self.take_folder(FolderBox::Extra, path),
            Event::StopTypingFolder(folder) => self.stop_typing_folder(folder),
            Event::Typed(which, path) => {
                let path = typed_path(self.slot(which).beneath().shown_path(), path);
                self.pick(which, path);
            }
            Event::StopTyping(which) => self.stop_typing(which),
            Event::PickMatch(which, index) => self.pick_match(which, index),
            Event::Allow(access, on) => {
                self.touched = true;
                if on {
                    self.screen.allowed.insert(access);
                } else {
                    self.screen.allowed.remove(&access);
                }
                self.save();
            }
            Event::OpenSettings => self.open(self.settings_part),
            Event::ShowSection(section) => self.open(Page::Settings(section)),
            Event::SetGraphics(name, value) => self.pick_graphics(&name, &value),
            Event::UndoGraphics(name) => self.undo_graphics(&name),
            Event::AddCustomSetting(file, name, value) => {
                self.add_custom_setting(file, &name, &value);
            }
            Event::RemoveCustomSetting(name) => self.remove_custom_setting(&name),
            Event::OpenSavePreset => self.open_save_preset(),
            Event::OpenRenamePreset => self.open_rename_preset(),
            Event::PresetNameEdited => self.preset_name_edited(),
            Event::SubmitPreset(name) => self.submit_preset(&name),
            Event::ClosePresetForm => self.graphics_form = None,
            Event::UpdatePreset => self.update_preset(),
            Event::DeletePreset(name) => self.delete_preset(&name),
            Event::Export => self.ask_export(),
            Event::Import => self.ask_import(),
            Event::ExportPath(text) => self.export_typed(&text),
            Event::ImportPath(text) => self.import_typed(&text),
            #[cfg(any(target_os = "linux", windows))]
            Event::DismissChanges => self.dismiss_changes(),
            #[cfg(any(target_os = "linux", windows))]
            Event::KeepChanges => self.answer_changes(changes::Answer::Keep),
            #[cfg(any(target_os = "linux", windows))]
            Event::RestoreChanges => self.answer_changes(changes::Answer::Restore),
            Event::Back => self.open(Page::Main),
            Event::OpenBuilds => self.open(Page::Builds),
            Event::RequestBuild => self.request_build(),
            Event::OpenMods => {
                #[cfg(any(target_os = "linux", windows))]
                {
                    self.library.reload();
                    self.look_at_failure();
                }
                self.open(Page::Mods);
            }
            #[cfg(any(target_os = "linux", windows))]
            Event::Mod(action) => self.mod_action(action),
            // The systems without the Mods page have no event that comes from it.
            #[cfg(not(any(target_os = "linux", windows)))]
            Event::Mod(_) => {}
            #[cfg(any(target_os = "linux", windows))]
            Event::MoveIn(action) => self.move_in_action(action),
            // macOS has no places to look at; the button alone stands on Saves.
            #[cfg(not(any(target_os = "linux", windows)))]
            Event::MoveIn(_) => {}
            Event::OpenSaves => {
                #[cfg(any(target_os = "linux", windows))]
                self.current_saves();
                self.open(Page::Saves);
            }
            #[cfg(any(target_os = "linux", windows))]
            Event::Saves(request, action) => self.save_action(request, action),
            Event::OpenLogs => self.open(Page::Logs),
            Event::PickGame(index) => self.choose_row(index),
            Event::ShowLog => self.show_log(),
            Event::ShowReport => self.show_report(),
            Event::ToggleCompare => self.toggle_compare(),
            Event::SaveReport => self.ask_save_report(),
            Event::ReportPath(text) => self.report_place_typed(&text),
            Event::StopReportPath => self.screen.logs.typing_report = None,
            Event::AnswerReplace(number, is_agreed) => self.answer_replacing(number, is_agreed),
            #[cfg(any(target_os = "linux", windows))]
            Event::ClearStorage(part) => self.storage_clear(part),
            #[cfg(any(target_os = "linux", windows))]
            Event::OpenStorage(part) => self.storage_open(part),
            #[cfg(any(target_os = "linux", windows))]
            Event::AddToSteam => self.steam_add(),
            Event::InterfaceSize(index) => {
                if let Some(percent) = shown::INTERFACE_SIZES.get(index) {
                    self.more.interface_size = *percent;
                    self.changed(Spot::InterfaceSize);
                }
            }
            Event::StartMaximized(on) => {
                self.more.start_maximized = on;
                self.changed(Spot::StartMaximized);
            }
            Event::Recommended(section) => {
                let spot = Spot::Recommended(section);
                match section {
                    Section::Launcher => {
                        self.more.reset(Part::InterfaceSize);
                        self.more.reset(Part::StartMaximized);
                        self.changed(spot);
                    }
                    Section::Sources => self.reset_sources(),
                    // What a folder takes up has no recommended value.
                    Section::Storage => {}
                    Section::Graphics => {
                        self.more.reset(Part::Graphics);
                        self.changed(spot);
                    }
                    Section::Proton => {
                        self.more.reset(Part::Proton);
                        #[cfg(target_os = "linux")]
                        {
                            self.viewed_proton = None;
                        }
                        self.changed(spot);
                    }
                    Section::Folders => {
                        // The data folder in use stays until the recommended one is judged.
                        let reset =
                            self.more.data_folder.is_some() || !self.more.extra_folders.is_empty();
                        let in_use = self.more.data_folder.clone();
                        self.more.reset(Part::Folders);
                        let recommended = std::mem::replace(&mut self.more.data_folder, in_use);
                        if reset {
                            self.folders_reset =
                                self.typing_folder.as_ref().map(|(folder, _)| *folder);
                            self.typing_folder = None;
                        }
                        self.changed(spot);
                        if recommended != self.more.data_folder {
                            self.change_data_folder(recommended);
                        }
                    }
                    Section::Updates => {
                        self.more.reset(Part::Updates);
                        self.changed(spot);
                    }
                    Section::Safety => {
                        self.more.reset(Part::Advanced);
                        self.changed(spot);
                    }
                }
            }
            #[cfg(target_os = "linux")]
            Event::PickProton(index) => self.pick_proton(index),
            Event::ProtonSwitch(switch, on) => {
                let more = &mut self.more;
                match switch {
                    ProtonSwitch::RawInput => switch_option(more, RAW_INPUT, on),
                    ProtonSwitch::NoFrame => switch_option(more, NO_FRAME, on),
                    ProtonSwitch::Hdr => more.hdr = on,
                    ProtonSwitch::Ntsync => more.ntsync = on,
                }
                self.changed(Spot::Switch(switch));
            }
            Event::AddVariable(Variable { name, value }) => self.add_variable(&name, &value),
            Event::RemoveVariable(index) => self.remove_variable(index),
            Event::ExtraWritable(index, writable) => {
                if let Some(folder) = self.more.extra_folders.get_mut(index) {
                    folder.writable = writable;
                    self.changed(Spot::Writable(index));
                }
            }
            Event::RemoveExtraFolder(index) => {
                if index < self.more.extra_folders.len() {
                    self.more.extra_folders.remove(index);
                    self.changed(Spot::ExtraFolders);
                }
            }
            Event::DailyCheck(on) => {
                self.more.daily_update_check = on;
                self.changed(Spot::DailyCheck);
            }
            Event::SandboxOff(off) => {
                self.more.sandbox_off = off;
                self.changed(Spot::Sandbox);
            }
            Event::ListsOff(off) => {
                self.more.lists_off = off;
                self.changed(Spot::ListsOff);
            }
            Event::CheckUpdates => {
                self.check_updates();
            }
            Event::TakeOffer(what, version) => self.take_offer(what, version),
            Event::GetLauncher(clicked) => self.get_launcher(clicked),
            Event::CancelLauncher => self.cancel_launcher(),
            Event::Relaunch => {
                self.forget_kept_play();
                self.try_relaunch();
            }
            #[cfg(any(target_os = "linux", windows))]
            Event::PickProfile(index) => self.pick_profile(index),
            #[cfg(any(target_os = "linux", windows))]
            Event::ApplyFix => self.apply_fix(),
            Event::CopyReport => {
                #[cfg(any(target_os = "linux", windows))]
                if self.screen.page != Page::Logs {
                    return self.copy_report();
                }
                self.copy_session_report();
            }
            #[cfg(any(target_os = "linux", windows))]
            Event::OpenFullLog => self.open_full_log(),
            #[cfg(any(target_os = "linux", windows))]
            Event::Play => self.press_play(),
            #[cfg(target_os = "linux")]
            Event::ResetWindowsFolder => self.begin(Kind::Reset),
            #[cfg(target_os = "linux")]
            Event::OpenWinecfg => self.begin(Kind::Winecfg),
            #[cfg(any(target_os = "linux", windows))]
            Event::Stop => self.stop(),
            #[cfg(any(target_os = "linux", windows))]
            Event::StopAndClose => {
                self.forget_kept_play();
                match &mut self.job {
                    Some(job) if job.started.is_some() => {
                        job.close_after = true;
                        self.stop();
                    }
                    // The game ended meanwhile, or never started.
                    Some(_) | None => self.screen.close = true,
                }
            }
            // No game runs on macOS.
            #[cfg(not(any(target_os = "linux", windows)))]
            Event::StopAndClose => {
                self.forget_kept_play();
                self.screen.close = true;
            }
            #[cfg(any(target_os = "linux", windows))]
            Event::CancelGetting => {
                if let Some(job) = &self.job {
                    job.cancel.cancel();
                }
            }
            #[cfg(windows)]
            Event::Elevate => self.elevate(),
            #[cfg(any(target_os = "linux", windows))]
            Event::ChooseBuild(build) => self.choose_build(build),
            #[cfg(any(target_os = "linux", windows))]
            Event::InstallBuild(build, consent, warned) => {
                self.install_build(&build, &consent, warned);
            }
            #[cfg(any(target_os = "linux", windows))]
            Event::TryBuild(build, consent) => self.try_build(&build, &consent),
            #[cfg(any(target_os = "linux", windows))]
            Event::RemoveBuild(build, consent) => self.remove_build(&build, &consent),
            #[cfg(any(target_os = "linux", windows))]
            Event::CheckBuilds => self.check_builds(),
            #[cfg(any(target_os = "linux", windows))]
            Event::CancelBuild => self.cancel_build(),
            #[cfg(any(target_os = "linux", windows))]
            Event::OpenBuildSheet => self.open_build_sheet(),
            #[cfg(any(target_os = "linux", windows))]
            Event::CloseBuildSheet => self.close_build_sheet(),
            #[cfg(any(target_os = "linux", windows))]
            Event::OpenAddBuild => self.open_add_build(),
            #[cfg(any(target_os = "linux", windows))]
            Event::CloseAddBuild => self.close_add_build(),
            #[cfg(any(target_os = "linux", windows))]
            Event::AddOwnBuild(text) => self.add_own_build(&text),
            #[cfg(any(target_os = "linux", windows))]
            Event::AnswerAddBuild(yes) => self.answer_add_build(yes),
            #[cfg(any(target_os = "linux", windows))]
            Event::PickOwnFile(build, name) => self.pick_own_file(&build, &name),
            #[cfg(any(target_os = "linux", windows))]
            Event::OtherOwnFile(build) => self.other_own_file(&build),
            #[cfg(any(target_os = "linux", windows))]
            Event::PickOwnProgram(build, program) => self.pick_own_program(&build, &program),
            #[cfg(any(target_os = "linux", windows))]
            Event::ConfirmOwnBuild(build, consent) => self.confirm_own_build(&build, &consent),
            event @ (Event::AddSourceAddress(..)
            | Event::RemoveSourceAddress(..)
            | Event::AddSourceHost(_)
            | Event::RemoveSourceHost(_)) => self.source_event(event),
            // Only Windows offers a fix that needs administrator rights.
            #[cfg(target_os = "linux")]
            Event::Elevate => {}
            // The Proton page, which these come from, is left out on Windows.
            #[cfg(windows)]
            Event::PickProton(_) | Event::ResetWindowsFolder | Event::OpenWinecfg => {}
            // The Proton page is left out on macOS, which starts no game yet: there is no crash,
            // no saves to look after and no fix that needs administrator rights.
            #[cfg(not(any(target_os = "linux", windows)))]
            Event::PickProfile(_)
            | Event::Saves(..)
            | Event::ApplyFix
            | Event::OpenFullLog
            | Event::PickProton(_)
            | Event::ResetWindowsFolder
            | Event::OpenWinecfg
            | Event::Play
            | Event::Stop
            | Event::CancelGetting
            | Event::Elevate
            | Event::ChooseBuild(_)
            | Event::InstallBuild(..)
            | Event::TryBuild(..)
            | Event::RemoveBuild(..)
            | Event::CheckBuilds
            | Event::CancelBuild
            | Event::OpenBuildSheet
            | Event::CloseBuildSheet
            | Event::OpenAddBuild
            | Event::CloseAddBuild
            | Event::AddOwnBuild(_)
            | Event::AnswerAddBuild(_)
            | Event::PickOwnFile(..)
            | Event::OtherOwnFile(_)
            | Event::PickOwnProgram(..)
            | Event::ConfirmOwnBuild(..)
            | Event::DismissChanges
            | Event::KeepChanges
            | Event::RestoreChanges
            | Event::ClearStorage(_)
            | Event::OpenStorage(_)
            | Event::AddToSteam => {}
        }
    }

    /// Brings `page` to the front. Settings remembers the part it shows, Logs lists the starts
    /// anew, a build that cannot be picked is shown only while the person looks at it, and the
    /// build sheet over Play closes.
    fn open(&mut self, page: Page) {
        #[cfg(target_os = "linux")]
        {
            self.viewed_proton = None;
        }
        #[cfg(any(target_os = "linux", windows))]
        self.close_build_sheet();
        if matches!(page, Page::Settings(_) | Page::Logs) {
            self.settings_part = page;
        }
        #[cfg(any(target_os = "linux", windows))]
        if page != self.screen.page {
            self.discard_mod();
        }
        #[cfg(any(target_os = "linux", windows))]
        if page != self.screen.page && matches!(self.screen.page, Page::Settings(Section::Graphics))
        {
            self.graphics_form = None;
        }
        #[cfg(any(target_os = "linux", windows))]
        if page.shows(Section::Storage) {
            self.storage_opened_page();
        }
        self.screen.page = page;
        if page != Page::Main {
            self.screen.move_in.result = None;
        }
        if page == Page::Logs {
            self.list_logs();
        } else {
            // A game's report stands while its page is in front; coming back opens a fresh one.
            self.close_report();
            self.screen.logs.comparing = false;
        }
    }

    /// Counts `bytes` of a part of the first Play as here, or all of it where they are more.
    #[cfg(any(target_os = "linux", windows))]
    fn count(&mut self, part: setup::Part, bytes: u64) {
        let downloads = self.downloads.iter_mut().flatten();
        for download in downloads.filter(|download| download.part == part) {
            download.have = bytes.min(download.size);
        }
    }

    /// Whether what `job` tells about `part` is about the part the stars count. The job fills the
    /// data folder it began in and runs the Proton it began with: its parts are another folder's
    /// once the person changed the data folder, and its Proton is another one's once they picked
    /// another.
    #[cfg(target_os = "linux")]
    fn counts(&self, job: &Underway, part: setup::Part) -> bool {
        self.data_folder().as_deref() == Some(job.data.path())
            && (part != setup::Part::Proton || same_build(&job.proton, &self.more.proton))
    }

    /// Whether what `job` tells about a part is about the part the stars count: its parts are
    /// another folder's once the person changed the data folder.
    #[cfg(windows)]
    fn counts(&self, job: &Underway, _part: setup::Part) -> bool {
        self.data_folder().as_deref() == Some(job.data.path())
    }

    /// How far the computer is from the first game: nothing on macOS, which neither checks the
    /// computer nor gets anything for a start yet.
    #[cfg(not(any(target_os = "linux", windows)))]
    fn readiness(&self) -> Readiness {
        Readiness::default()
    }

    /// How far the computer is from the first game: the check's verdict, and of every part the
    /// first Play downloads the bytes that are on the computer.
    #[cfg(any(target_os = "linux", windows))]
    fn readiness(&self) -> Readiness {
        let checked = self
            .report
            .as_ref()
            .is_some_and(|report| !report.problems.iter().any(Problem::blocks));
        let downloads = self.downloads.iter().flatten();
        let (have, total) = downloads.fold((0_u64, 0_u64), |(have, total), download| {
            (
                have.saturating_add(download.have),
                total.saturating_add(download.size),
            )
        });
        Readiness {
            checked,
            have,
            total,
        }
    }

    /// Starts the game, a reset of its Windows folder or winecfg beside the window, once the data
    /// folder passes its judgement against the two game paths as they are now. One job runs at a
    /// time: none starts while another runs, and a game refuses to start while a reset or winecfg
    /// runs.
    #[cfg(any(target_os = "linux", windows))]
    fn begin(&mut self, kind: Kind) {
        if self.job.is_some() || self.ready_to_begin(kind).is_some() {
            return;
        }
        if kind.is_game() {
            self.give_up_paths();
            if self.wait_for_look() {
                return;
            }
        }
        let Some(updates) = self.updates.clone() else {
            return;
        };
        #[cfg(target_os = "linux")]
        let Some((config, person_home)) = self
            .parts
            .folders
            .as_ref()
            .ok()
            .map(|folders| folders.config.clone())
            .zip(self.parts.home.clone())
        else {
            return;
        };
        // The paths on the screen are the ones judged, and the ones the game is started with.
        self.save();
        let Some(state) = self.state.as_mut() else {
            return;
        };
        let data = match state.judge() {
            Ok(data) => data,
            Err(error) => {
                self.log_data_folder(&error);
                let sentence = words::start_error(&error, self.parts.home.as_deref());
                self.judged = None;
                self.refused(kind, sentence, Cause::DataFolder);
                return;
            }
        };
        if kind == Kind::Game && matches!(launch::is_running(data.path()), Ok(true)) {
            self.refused(kind, words::ALREADY_RUNNING.to_owned(), Cause::Running);
            return;
        }
        let settings = state.settings().clone();
        let card = self.known_card.as_ref();
        if kind.is_game() {
            // No list is taken and no host asked from here until the game has ended, so the files
            // chosen below are the ones the start records.
            updates.game_started();
            self.cancel_launcher();
        }
        // The tools start no build and no larp from a repository: a chosen build that is gone or
        // a link whose larp is missing, unconfirmed or refused leaves them larp's own files.
        #[cfg(target_os = "linux")]
        let files = match kind {
            Kind::Game => self.start_files(&updates, &settings, data.path()),
            Kind::Reset | Kind::Winecfg => {
                if let setup::SavedProton::LeftOut { why, .. } = setup::SavedProton::of(&settings) {
                    (self.parts.log)(&format!("the tested Proton is used instead: {why}"));
                }
                Files::for_start_official(&updates, card, &settings)
                    .map(|files| {
                        let official = files.clone();
                        files
                            .choose_build(
                                &updates,
                                data.path(),
                                self.current_build_card(),
                                &settings,
                            )
                            .unwrap_or(official)
                    })
                    .map_err(engine_builds::StartError::Files)
            }
        };
        #[cfg(windows)]
        let files = self.start_files(&updates, &settings, data.path());
        let files = match files {
            Ok(files) => files,
            Err(error) => {
                (self.parts.log)(&format!("the files of the start: {error}"));
                let maker = card.map(|card| card.maker);
                if kind == Kind::Game {
                    updates.game_ended();
                }
                self.refused(kind, self.start_sentence(&error, maker), Cause::Files);
                // The chosen build's files may have gone from the disk: show its card as it is.
                self.look_at_builds();
                return;
            }
        };
        let (preset, preset_info, run) = if kind.is_game() {
            let (preset, preset_info, run) = self.planned(&files, &updates);
            (preset, preset_info, Some(run))
        } else {
            (Vec::new(), None, None)
        };
        let saves = match kind {
            Kind::Game => {
                self.after = None;
                // The start itself tells why they do not open, once it knows that the game is there.
                let saves = Saves::open(data.clone(), &settings);
                if !self.starting_game(saves.as_ref().ok().map(Saves::id)) {
                    updates.game_ended();
                    return;
                }
                // The makers' repositories are asked only while no game runs, and are asked anew
                // once the game has ended.
                self.stop_build_check();
                Some(saves)
            }
            #[cfg(target_os = "linux")]
            Kind::Reset | Kind::Winecfg => {
                self.reset_done = None;
                self.tool_failure = None;
                None
            }
        };
        let getting = Gotten {
            compiles: if kind.is_game() {
                self.compiles(&files, &updates)
            } else {
                Compiles::Untold
            },
            build: files.build.as_ref().map_or_else(String::new, |build| {
                self.larp_build_name(build, data.path())
            }),
            ..Gotten::default()
        };
        self.jobs = self.jobs.wrapping_add(1);
        let cancel = fetch::Cancel::default();
        #[cfg(target_os = "linux")]
        let proton = settings.proton.clone();
        let given = shown::Given {
            sandbox_off: settings.sandbox_off,
            allowed: self.screen.allowed.clone(),
            extra: settings
                .extra_folders
                .iter()
                .map(|folder| (folder.path.clone(), folder.writable))
                .collect(),
        };
        let job = Job {
            number: self.jobs,
            kind,
            data: data.clone(),
            saves,
            files,
            #[cfg(target_os = "linux")]
            host: Host {
                person_home,
                config,
            },
            #[cfg(windows)]
            home: self.parts.home.clone(),
            cancel: cancel.clone(),
            #[cfg(target_os = "linux")]
            extra: settings
                .extra_folders
                .iter()
                .map(|folder| folder.path.clone())
                .collect(),
            settings,
            #[cfg(target_os = "linux")]
            report: self.report.clone().map(|mut report| {
                report.card.clone_from(&self.known_card);
                report
            }),
            preset,
            preset_info,
            updates,
            calls: Calls {
                prepare: self.parts.prepare,
                #[cfg(target_os = "linux")]
                reset: self.parts.reset,
                #[cfg(target_os = "linux")]
                winecfg: self.parts.winecfg,
                start: self.parts.start,
            },
            log: Arc::clone(&self.parts.log),
            sender: self.sender.clone(),
        };
        self.job = Some(Underway {
            number: self.jobs,
            kind,
            data,
            #[cfg(target_os = "linux")]
            proton,
            cancel,
            getting,
            shaders_furthest: None,
            given,
            run,
            started: None,
            running_since: None,
            stopping: false,
            status: Status::default(),
            #[cfg(target_os = "linux")]
            lost: BTreeSet::new(),
            #[cfg(target_os = "linux")]
            open: false,
            close_after: false,
        });
        let name = match kind {
            Kind::Game => "game",
            #[cfg(target_os = "linux")]
            Kind::Reset => "reset",
            #[cfg(target_os = "linux")]
            Kind::Winecfg => "winecfg",
        };
        if let Err(error) = thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || job.run())
        {
            self.log(&format!("the {name} thread"), &error);
            self.job = None;
            if kind == Kind::Game
                && let Some(updates) = &self.updates
            {
                updates.game_ended();
            }
            self.refused(kind, words::FAULT.to_owned(), Cause::Start);
        }
    }

    /// Which shaders the start of `files` compiles, after what was played in this data folder.
    #[cfg(any(target_os = "linux", windows))]
    fn compiles(&self, files: &Files, updates: &Updates) -> Compiles {
        // A record that cannot be read says nothing of a first start.
        let Some(record) = &self.history else {
            return Compiles::Untold;
        };
        if let Some(build) = &files.build {
            let is_link = engine_builds::is_repository_larp(build);
            return Compiles::of(record, Some(&build.id), &build.version, is_link, None);
        }
        let maker = self.known_card.as_ref().and_then(CardMaker::of);
        let next = updates.with_start(maker, |_, next| next);
        let taken = next
            .before
            .larp
            .and(next.larp)
            .map(|larp| larp.shaders_compile_again);
        Compiles::of(record, None, "", false, taken)
    }

    /// What a game started now gets of the preset the window shows, with the person's changes, the
    /// preset it picked for the run history, and what it is started with, for its end.
    #[cfg(any(target_os = "linux", windows))]
    fn planned(
        &self,
        files: &Files,
        updates: &Updates,
    ) -> (Vec<Setting>, Option<state::history::PresetInfo>, crash::Run) {
        let computer = self.computer();
        let (preset_info, launch) = updates.with_lists(|lists| {
            let (chosen, launch) = preset::for_start(Some(lists.current()), &computer, &self.more);
            (
                state::history::PresetInfo::from_chosen(chosen.as_ref()),
                launch,
            )
        });
        let preset = launch
            .settings
            .iter()
            .map(|applied| applied.setting.clone())
            .collect();
        #[cfg(target_os = "linux")]
        // The one the start uses, which the lists may put in place of the saved one.
        let proton = match &files.proton {
            setup::Proton::Installed(path) => folder_name(path),
            setup::Proton::Download(package) => package.version.clone(),
        };
        #[cfg(windows)]
        let proton = "none".to_owned();
        let data = self.data_folder().unwrap_or_default();
        let (larp, report_larp, official) = match &files.build {
            Some(build) => {
                let name = self.larp_build_name(build, &data);
                let larp = format!("{name} {}", build.version);
                // The copied report leaves the link out: a larp from a repository is named by its
                // version and marked as not the official release there.
                let report_larp = if engine_builds::is_repository_larp(build) {
                    format!("{} (not the official release)", build.version)
                } else {
                    larp.clone()
                };
                (larp, report_larp, false)
            }
            None => {
                #[cfg(target_os = "linux")]
                let version = files.larp.version.clone();
                #[cfg(windows)]
                let version = files
                    .larp
                    .as_ref()
                    .expect("an official start has larp's package")
                    .version
                    .clone();
                (version.clone(), version, true)
            }
        };
        let run = crash::Run {
            larp,
            report_larp,
            official,
            proton,
            card: self.known_card.clone(),
            launch: play::with_page_settings(launch, &self.more),
            computer,
            choice: self.play_choice(),
            lists: None,
        };
        (preset, preset_info, run)
    }

    /// The files the game starts from with these settings: the chosen build's, the link's larp in
    /// larp's place, or larp's official ones, all by the one rule every start reads.
    #[cfg(any(target_os = "linux", windows))]
    fn start_files(
        &self,
        updates: &Updates,
        settings: &Settings,
        data_folder: &Path,
    ) -> Result<Files, engine_builds::StartError> {
        let card = if settings.build.is_some() {
            self.current_build_card()
        } else {
            self.known_card.as_ref()
        };
        engine_builds::start_files(updates, card, settings, data_folder)
    }

    /// Says why a job did not begin or did not end well: beside Play for the game, beside its own
    /// button for each of the others.
    #[cfg(any(target_os = "linux", windows))]
    fn refused(&mut self, kind: Kind, sentence: String, cause: Cause) {
        match kind {
            Kind::Game => {
                self.after = Some(After {
                    stage: Stage::Failed(sentence),
                    failure: Some(Failure {
                        choice: self.play_choice(),
                        cause,
                    }),
                    crash: None,
                    played: None,
                    no_backup: None,
                });
            }
            #[cfg(target_os = "linux")]
            Kind::Reset | Kind::Winecfg => self.tool_failure = Some((kind, sentence)),
        }
    }

    /// What is picked to play now; `None` while a slot holds no path.
    #[cfg(any(target_os = "linux", windows))]
    fn play_choice(&self) -> Option<PlayChoice> {
        let game_folder = self.screen.folder.beneath().path()?.to_owned();
        let game_exe = self.screen.exe.beneath().path()?.to_owned();
        let data_folder = self.data_folder()?;
        Some(PlayChoice {
            build: self.more.build.clone(),
            paths: Judgement {
                data_folder,
                title: crate::engine::find::title_id(&game_folder).ok(),
                game_folder,
                game_exe,
            },
        })
    }

    /// Takes the sentence of a failed Play away once the person picked something else to play, and
    /// once the window itself found what it names: that goes as soon as the window finds it gone.
    #[cfg(any(target_os = "linux", windows))]
    fn forget_other_failure(&mut self) {
        let Some(After {
            stage: Stage::Failed(said),
            failure: Some(failure),
            ..
        }) = &self.after
        else {
            return;
        };
        let other = match (&failure.choice, self.play_choice()) {
            (Some(failed), Some(now)) => now != *failed,
            (None, _) | (_, None) => false,
        };
        #[cfg(target_os = "linux")]
        let other =
            other || matches!(&failure.cause, Cause::Proton(failed) if *failed != self.more.proton);
        let found =
            matches!(self.stage_before_play(), Some(Stage::Blocked(found)) if found == *said);
        if other || found {
            self.after = None;
        }
    }

    /// What the last Play failed on, while its sentence stands.
    #[cfg(any(target_os = "linux", windows))]
    fn failed_on(&self) -> Option<&Cause> {
        Some(&self.after.as_ref()?.failure.as_ref()?.cause)
    }

    /// Takes the sentence of a failed Play away once what it names is no longer there.
    #[cfg(any(target_os = "linux", windows))]
    fn look_at_failure(&mut self) {
        let Some(data_folder) = self.data_folder() else {
            return;
        };
        if self
            .failed_on()
            .is_some_and(|cause| !cause.holds(&data_folder))
        {
            self.after = None;
        }
    }

    /// Something that decides which files Play starts from was looked at again: a Play that failed
    /// for want of them is over once the ones picked now are there.
    #[cfg(any(target_os = "linux", windows))]
    fn files_looked_for(&mut self) {
        if !matches!(self.failed_on(), Some(Cause::Files)) {
            return;
        }
        let (Some(updates), Some(data_folder)) = (&self.updates, self.data_folder()) else {
            return;
        };
        if self.start_files(updates, &self.more, &data_folder).is_ok() {
            self.after = None;
        }
    }

    /// Why a job of this kind cannot begin now, in the sentence the window shows for it; `None`
    /// once both game paths are there and nothing stands in the way.
    #[cfg(any(target_os = "linux", windows))]
    fn ready_to_begin(&self, kind: Kind) -> Option<String> {
        if let Some(missing) = crate::ui::view::missing_file(&self.screen) {
            return Some(missing.to_owned());
        }
        if let Some(job) = &self.job {
            #[cfg(target_os = "linux")]
            return Some(match (job.kind, job.started.is_some(), job.open) {
                (Kind::Game, true, _) => words::ALREADY_RUNNING.to_owned(),
                (Kind::Winecfg, _, true) => words::WINECFG_OPEN.to_owned(),
                (Kind::Reset, ..) => words::WINDOWS_FOLDER.to_owned(),
                (Kind::Game | Kind::Winecfg, ..) => "Getting everything ready...".to_owned(),
            });
            #[cfg(windows)]
            return Some(if job.started.is_some() {
                words::ALREADY_RUNNING.to_owned()
            } else {
                "Getting everything ready...".to_owned()
            });
        }
        let before = match kind {
            Kind::Game => self.stage_before_play(),
            // The tools use the chosen build where it may start, else larp's official release.
            #[cfg(target_os = "linux")]
            Kind::Reset | Kind::Winecfg => self.stage_before_job(),
        };
        match before {
            Some(Stage::Blocked(sentence)) => return Some(sentence),
            Some(Stage::Checking) => return Some("Checking your system.".to_owned()),
            Some(Stage::CheckingSaves) => return Some(saves::CHECKING.to_owned()),
            _ => {}
        }
        match kind {
            Kind::Game => None,
            // The tools write into the data folder only once it was judged against both paths.
            #[cfg(target_os = "linux")]
            Kind::Reset | Kind::Winecfg => match &self.judged {
                Some((_, Ok(()))) => None,
                Some((_, Err(sentence))) => Some(sentence.clone()),
                None => Some("Checking your system.".to_owned()),
            },
        }
    }

    /// Stops the game beside the window; the screen says R7 until its processes have ended.
    #[cfg(any(target_os = "linux", windows))]
    fn stop(&mut self) {
        let Some(job) = &mut self.job else {
            return;
        };
        let Some(started) = &job.started else {
            // Before the game runs, Stop cancels what gets it ready.
            job.cancel.cancel();
            return;
        };
        job.stopping = true;
        let (stopper, log) = (started.stopper.clone(), Arc::clone(&self.parts.log));
        self.spawn("stop", move || {
            if let Err(error) = stopper.stop() {
                log(&format!("stopping the game: {error}"));
            }
        });
    }

    /// What a job told, when it is the one under way.
    #[cfg(any(target_os = "linux", windows))]
    fn told(&mut self, number: u64, told: Told) {
        if matches!(told, Told::Ended(..)) {
            // A game may have written into larp's own mods folder meanwhile.
            self.library.reload_other();
        }
        let Some(job) = self.job.as_ref().filter(|job| job.number == number) else {
            return;
        };
        let job_is_game = job.kind.is_game();
        let mut here: Vec<(setup::Part, u64)> = match &told {
            Told::Setup(event) => bytes_here(event).into_iter().collect(),
            Told::OnDisk(parts) => parts.clone(),
            _ => Vec::new(),
        };
        here.retain(|(part, _)| self.counts(job, *part));
        for (part, bytes) in here {
            self.count(part, bytes);
        }
        if matches!(
            told,
            Told::Setup(setup::Event::Done {
                part: setup::Part::Larp
            })
        ) {
            // The official card's state is on the disk now, however the start goes on. The look
            // reads the data folder in use, which may be another one by now, and takes the place
            // of one that began before.
            self.look_at_builds();
        }
        if matches!(told, Told::Unready)
            && job_is_game
            && let Some(updates) = &self.updates
            && let Err(error) = updates.take_back()
        {
            self.log("going back to the versions before", &error);
        }
        if matches!(told, Told::Ended(..)) {
            self.changes_ended();
        }
        let Some(job) = self.job.as_mut() else {
            return;
        };
        match told {
            Told::Setup(event) => {
                #[cfg(target_os = "linux")]
                if job.kind == Kind::Winecfg
                    && event
                        == (setup::Event::Done {
                            part: setup::Part::WindowsFolder,
                        })
                {
                    job.open = true;
                }
                job.getting.take(event);
            }
            Told::Started(started) => {
                job.started = Some(started);
                job.running_since = Some(SystemTime::now());
                self.screen.left_out = None;
            }
            // Its sentence follows.
            Told::Unready | Told::OnDisk(_) => {}
            #[cfg(target_os = "linux")]
            Told::Reach(Reach { way, reached }) => {
                let lost = match way {
                    Way::Speakers => Lost::Speakers,
                    Way::Microphone => Lost::Microphone,
                };
                if reached {
                    job.lost.remove(&lost);
                } else {
                    job.lost.insert(lost);
                }
            }
            Told::Status(status) => {
                job.shaders_furthest = match status.shaders {
                    None => None,
                    Some(shaders) => match shaders.all {
                        None => job.shaders_furthest,
                        Some(all) => {
                            let done = all.saturating_sub(shaders.left);
                            let share = thousandths(done, all);
                            Some(job.shaders_furthest.unwrap_or(0).max(share))
                        }
                    },
                };
                job.status = status;
            }
            Told::Ended(outcome, backup) => {
                let run = job.run.take();
                let (left_out, lists) = match job.started.as_mut() {
                    Some(started) => (std::mem::take(&mut started.left_out), started.lists.take()),
                    None => (Vec::new(), None),
                };
                let run = run.map(|mut run| {
                    run.lists = lists;
                    run
                });
                let crash = run.and_then(|run| self.crashed(run, &outcome));
                let stage = match outcome.ending.verdict {
                    #[cfg(target_os = "linux")]
                    Verdict::Stopped => match &outcome.breach {
                        Some(breach) => Stage::Advised(words::breach(breach).to_owned()),
                        None => Stage::Stopped,
                    },
                    #[cfg(windows)]
                    Verdict::Stopped => Stage::Stopped,
                    Verdict::Ended => Stage::Closed,
                    Verdict::Crashed(_) => Stage::Crashed(outcome.ending.last_lines),
                };
                let ending = After {
                    stage,
                    failure: None,
                    crash,
                    played: self.game_played(),
                    no_backup: backup.as_ref().err().cloned(),
                };
                self.ended(ending, backup.unwrap_or_else(Some));
                // The run's entry is ended on disk now: Play's figures take the new total and how
                // this game ran.
                self.refresh_history();
                if self.after.is_some() {
                    self.screen.left_out = words::settings_left_out(&left_out);
                }
            }
            Told::Failed(Refusal { sentence, cause }) => {
                let kind = job.kind;
                let current = kind != Kind::Game || self.game_failure();
                self.finish();
                if current {
                    self.refused(kind, sentence, cause);
                }
                // An extra folder that was fine before the start may be what it broke on.
                #[cfg(target_os = "linux")]
                if kind == Kind::Game {
                    self.extra_judged = None;
                }
            }
            #[cfg(target_os = "linux")]
            Told::Reset(kept) => {
                self.reset_done = Some(words::reset_done(&kept));
                self.finish();
            }
            #[cfg(target_os = "linux")]
            Told::Closed => self.finish(),
        }
    }

    /// The game's job ended: its ending shows unless the title or data folder no longer
    /// matches, while a changed build or exe keeps the ending and resets the saves view.
    #[cfg(any(target_os = "linux", windows))]
    fn ended(&mut self, ending: After, notice: Option<String>) {
        match self.game_backup(notice) {
            saves::GameEnd::Bound | saves::GameEnd::EndingOnly => {
                self.after = Some(ending);
                self.forget_other_ending();
            }
            saves::GameEnd::Dropped => {}
        }
        // What its start left out goes with how it ended.
        if self.after.is_none() {
            self.screen.left_out = None;
        }
        self.finish();
    }

    /// The job under way has ended.
    #[cfg(any(target_os = "linux", windows))]
    fn finish(&mut self) {
        let Some(job) = self.job.take() else {
            return;
        };
        if job.kind == Kind::Game
            && let Some(updates) = &self.updates
        {
            updates.game_ended();
        }
        self.take_waiting_offers();
        if job.close_after {
            self.screen.close = true;
        }
        // A job that ended early may have brought larp's official release before it did.
        self.look_at_builds();
    }

    /// The window is gone: the game it started ends with it, and so does anything getting ready.
    #[cfg(any(target_os = "linux", windows))]
    fn quit(&mut self) {
        self.forget_kept_play();
        self.cancel_launcher();
        self.give_up_window(|_| true);
        #[cfg(any(target_os = "linux", windows))]
        self.end_mod_work();
        self.finish_saves();
        self.finish_changes();
        #[cfg(any(target_os = "linux", windows))]
        if let Some(cancel) = &self.move_in.cancel {
            cancel.cancel();
        }
        self.finish_storage();
        self.finish_steam();
        self.finish_replacement();
        if let Some(job) = &self.job {
            job.cancel.cancel();
            if let Some(started) = &job.started
                && let Err(error) = started.stopper.stop()
            {
                self.log("stopping the game", &error);
            }
        }
    }

    /// The window is gone. macOS started nothing else that would outlive it.
    #[cfg(not(any(target_os = "linux", windows)))]
    fn quit(&mut self) {
        self.forget_kept_play();
        self.cancel_launcher();
        self.finish_replacement();
    }

    /// Keeps the size the window closed at with the settings; a window without the claim writes
    /// nothing.
    fn keep_window_size(&mut self, size: [u16; 2]) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        if state.settings().window_size != Some(size) {
            state.settings_mut().window_size = Some(size);
            self.save();
        }
    }

    /// A change in Settings, made with the control at `spot`: kept like the others.
    fn changed(&mut self, spot: Spot) {
        self.touched = true;
        self.save();
        self.unsaved_spot = self.unsaved.then_some(spot);
        // The running check follows the switch, whether or not the change could be saved.
        if matches!(spot, Spot::DailyCheck | Spot::Recommended(Section::Updates))
            && let Some(updates) = &self.updates
        {
            updates.set_daily(self.more.daily_update_check);
        }
        // The sandbox's own conditions, the Proton build's size and what is still to download are
        // asked again when what the check judges changed.
        #[cfg(target_os = "linux")]
        if Some(self.sandbox_off()) != self.checked_sandbox_off
            || self
                .checked_proton
                .as_ref()
                .is_some_and(|checked| checked != &self.more.proton)
        {
            self.start_check();
        }
    }

    /// Starts the fix of the shader-heap advice in front, beside the window. The files it runs with
    /// administrator rights are proved first; [`Self::heap_proved`] then asks for the rights.
    #[cfg(windows)]
    fn elevate(&mut self) {
        let Some(fix) = self.fix_in_front() else {
            return;
        };
        if matches!(&self.heap, Heap::Raising { fix: under_way, .. } if *under_way == fix) {
            return;
        }
        self.heap = Heap::Raising {
            fix: fix.clone(),
            requested: false,
        };
        let sender = self.sender.clone();
        self.spawn("shader heap", move || {
            let proved = setup::proved_larp(&fix.data_folder, &fix.files).is_some();
            deliver(&sender, Message::HeapProved(Box::new(fix), proved));
        });
    }

    /// The fix of the advice in front. A read of the saves covers the advice for a moment and takes
    /// nothing back.
    #[cfg(windows)]
    fn fix_in_front(&self) -> Option<HeapFix> {
        let beside = self.beside_play();
        if beside.stage == Stage::CheckingSaves && !self.unsaved && self.recovered.is_none() {
            return self.advice()?.fix;
        }
        beside.fix
    }

    /// Asks Windows for the administrator rights once the files of `fix` are proved, while it is
    /// still the fix of the advice in front: the prompt waits for the person beside the window.
    /// Anything else asks for nothing and has the check look again.
    #[cfg(windows)]
    fn heap_proved(&mut self, fix: Box<HeapFix>, proved: bool) {
        // An answer for a fix that was asked for no more, or whose prompt is out already.
        if !matches!(&self.heap, Heap::Raising { fix: asked, requested: false } if *asked == *fix) {
            return;
        }
        if !proved || self.fix_in_front().as_ref() != Some(&*fix) {
            (self.parts.log)("the shader heap: larp's folder or the card changed, nothing was run");
            self.heap = Heap::Untouched;
            self.start_check();
            return;
        }
        self.heap = Heap::Raising {
            fix: (*fix).clone(),
            requested: true,
        };
        let (raise, sender) = (self.parts.raise_shader_heap, self.sender.clone());
        self.spawn("shader heap", move || {
            let raised = raise(&fix.larp_exe, fix.wanted);
            deliver(&sender, Message::Raised(fix, raised));
        });
    }

    /// The fix of this shader-heap problem, where larp's own profile holds the heap, which is the
    /// only one the fix changes, and the problem is about what Play starts now: the official larp
    /// folder of the packages the signed list names for the card, in the data folder in use.
    #[cfg(windows)]
    fn heap_fix(&self, problem: &Problem) -> Option<HeapFix> {
        let Problem::SmallShaderHeap {
            wanted,
            larp: Some(larp_exe),
            ..
        } = problem
        else {
            return None;
        };
        let card = self.report.as_ref()?.card.clone()?;
        let data_folder = self.data_folder()?;
        let updates = self.updates.as_ref()?;
        let files =
            engine_builds::start_files(updates, Some(&card), &self.more, &data_folder).ok()?;
        if files.build.is_some() {
            return None;
        }
        let official = setup::prepared_larp(&data_folder, &files)?
            .join("bin")
            .join("larp.exe");
        (*larp_exe == official).then_some(HeapFix {
            data_folder,
            files,
            card,
            larp_exe: official,
            wanted: *wanted,
        })
    }

    /// The fix the last report asks for, whatever stands in front of its advice.
    #[cfg(windows)]
    fn reported_heap_fix(&self) -> Option<HeapFix> {
        let problems = &self.report.as_ref()?.problems;
        problems.iter().find_map(|problem| self.heap_fix(problem))
    }

    /// Drops the command that raises the heap by hand once a report no longer asks for that very
    /// fix.
    #[cfg(windows)]
    fn forget_other_heap(&mut self) {
        if let Heap::ByHand { fix, .. } = &self.heap
            && self.reported_heap_fix().as_ref() != Some(fix)
        {
            self.heap = Heap::Untouched;
        }
    }

    /// How this fix of the shader heap ended. One that held clears its advice and asks the check
    /// again; one that did not run leaves the command that does it by hand in the advice's place.
    /// An answer for another fix than the report asks for now changes nothing the window shows.
    #[cfg(windows)]
    fn raised(&mut self, fix: HeapFix, raised: Result<Raised, HeapError>) {
        let current = self.reported_heap_fix().as_ref() == Some(&fix);
        if matches!(&self.heap, Heap::Raising { fix: asked, .. } if *asked == fix) {
            self.heap = Heap::Untouched;
        }
        match raised {
            Ok(Raised::Cleared { found }) => {
                (self.parts.log)(&format!("the shader heap is {found} MiB now"));
                if current && let Some(report) = &mut self.report {
                    report
                        .problems
                        .retain(|problem| !matches!(problem, Problem::SmallShaderHeap { .. }));
                }
                self.start_check();
            }
            Ok(Raised::StillSmall { found }) => {
                (self.parts.log)(&format!("the shader heap is still {found} MiB"));
                self.start_check();
            }
            Err(error) => {
                self.log("the shader heap", &error);
                if current {
                    let sentence = match &error {
                        HeapError::Declined { command }
                        | HeapError::Elevation { command, .. }
                        | HeapError::Unread { command } => words::heap_by_hand(command),
                        HeapError::Size { .. } => words::FAULT.to_owned(),
                    };
                    self.heap = Heap::ByHand { fix, sentence };
                }
            }
        }
    }

    /// Picks the build at `index` of the Proton section's list. One that cannot be picked is shown
    /// with why, and the one in use stays.
    #[cfg(target_os = "linux")]
    fn pick_proton(&mut self, index: usize) {
        let listed = self.builds();
        let pickable =
            |build: &Build| build.refused.is_none() || (self.more.lists_off && build.other_runtime);
        let proton = match index.checked_sub(1) {
            None => Proton::tested(),
            Some(index) => match listed.get(index) {
                Some(build) if !pickable(build) => {
                    self.viewed_proton = Some(build.path.clone());
                    return;
                }
                Some(build) if find::colon(&build.path).is_err() => {
                    // The listing says why already; a path not yet judged says it beside its row
                    // now, and the pick is refused all the same.
                    let path = build.path.clone();
                    let refused = Some(words::proton_colon(&path));
                    match self.protons.iter_mut().find(|proton| proton.path == path) {
                        Some(known) => known.refused = refused,
                        None => self.protons.push(Build {
                            path: path.clone(),
                            refused,
                            other_runtime: false,
                        }),
                    }
                    self.viewed_proton = Some(path);
                    return;
                }
                Some(build) => Proton::installed(build.path.clone()),
                None => return,
            },
        };
        self.viewed_proton = None;
        if let Proton::Installed { path, .. } = &proton
            && !self.installed_protons.contains(path)
        {
            self.installed_protons.push(path.clone());
        }
        if !same_build(&proton, &self.more.proton) {
            self.forget_kept_play();
            self.more.proton = proton;
            self.changed(Spot::ProtonVersion);
        }
    }

    /// The installed Protons in the order the Proton section lists them after the tested one: those
    /// found, then those chosen since the start that were not.
    #[cfg(target_os = "linux")]
    fn builds(&self) -> Vec<Build> {
        let mut builds = self.protons.clone();
        for path in &self.installed_protons {
            if !builds.iter().any(|build| build.path == *path) {
                builds.push(Build {
                    path: path.clone(),
                    refused: None,
                    other_runtime: false,
                });
            }
        }
        builds
    }

    /// Looks beside the window for the GE-Protons installed for Steam, and judges the ones chosen
    /// since the start as the start would.
    #[cfg(target_os = "linux")]
    fn find_protons(&self) {
        let Some(home) = self.parts.home.clone() else {
            return;
        };
        let chosen = self.installed_protons.clone();
        let sender = self.sender.clone();
        self.spawn("protons", move || {
            let mut builds: Vec<Build> = setup::installed_protons(&home)
                .into_iter()
                .map(|installed| Build {
                    other_runtime: matches!(
                        installed.refused,
                        Some(SetupError::OtherRuntime { .. })
                    ),
                    refused: installed.refused.as_ref().and_then(|refused| {
                        words::refused_proton(refused, &folder_name(&installed.path))
                    }),
                    path: installed.path,
                })
                .collect();
            for path in chosen {
                let real = fs::canonicalize(&path).ok();
                match builds
                    .iter_mut()
                    .find(|build| Some(&build.path) == real.as_ref())
                {
                    // Under the name the settings keep it by.
                    Some(found) => found.path = path,
                    None => {
                        let error = setup::check_installed_proton(&path).err();
                        let other_runtime = matches!(error, Some(SetupError::OtherRuntime { .. }));
                        let refused = error.as_ref().and_then(|refused| {
                            words::refused_proton(refused, &folder_name(&path))
                        });
                        builds.push(Build {
                            path,
                            refused,
                            other_runtime,
                        });
                    }
                }
            }
            deliver(&sender, Message::Protons(builds));
        });
    }

    /// Refuses a data folder typed by hand that is not there, which a slip or half a path would
    /// otherwise make as an empty one. The recommended folder and the one the settings name are made
    /// at their first use. While nobody can change the data folder, nothing is refused either.
    fn refuse_missing(&self, typed: &Path) -> Result<(), StartError> {
        let Ok(folders) = &self.parts.folders else {
            return Ok(());
        };
        let can_change =
            self.state.is_some() || matches!(self.state_problem, Some(Unopened::DataFolder(_)));
        // The judgement refuses a path that is not a full one, and says so.
        if !can_change || !typed.is_absolute() {
            return Ok(());
        }
        let data = state::resolve(typed);
        let is_named = [Some(&folders.data), self.more.data_folder.as_ref()]
            .into_iter()
            .flatten()
            .any(|named| state::resolve(named) == data);
        match data.metadata() {
            Err(source) if source.kind() == io::ErrorKind::NotFound && !is_named => {
                Err(DataFolderError::Io { path: data, source }.into())
            }
            Ok(_) | Err(_) => Ok(()),
        }
    }

    /// Tries `chosen` as the data folder, `None` for the recommended one: the settings name it, and
    /// `engine/state` judges it as at a start. A refused folder leaves the one in use, with why
    /// beside the data folder's row.
    fn change_data_folder(&mut self, chosen: Option<PathBuf>) {
        let Ok(folders) = self.parts.folders.as_ref().map(Folders::clone) else {
            return;
        };
        self.forget_kept_play();
        self.touched = true;
        // The recommended folder chosen by hand stays the recommended one.
        let chosen =
            chosen.filter(|chosen| state::resolve(chosen) != state::resolve(&folders.data));
        let current = self
            .more
            .data_folder
            .clone()
            .unwrap_or_else(|| folders.data.clone());
        let unchanged = match &chosen {
            None => self.more.data_folder.is_none(),
            Some(chosen) => state::resolve(chosen) == state::resolve(&current),
        };
        if self.state.is_some() && unchanged {
            self.data_folder_problem = None;
            return;
        }
        #[cfg(any(target_os = "linux", windows))]
        {
            self.discard_mod();
            if self.changing_mod() {
                self.data_folder_problem = self.mod_work();
                return;
            }
        }
        // Written while this launcher holds the settings, or while nobody does after a start that
        // was refused for its data folder alone; dropping the state lets the choice be claimed. A
        // file this window never could read is moved aside by the save, never written over. One it
        // did read holds the person's settings, whatever keeps it from being read now, and nothing
        // is written then. With what was written goes the data folder the file named before.
        let written = match self.state.take() {
            Some(mut state) => {
                let data_folder = &mut state.settings_mut().data_folder;
                let before = std::mem::replace(data_folder, chosen.clone());
                match state.save() {
                    Ok(()) => Some((state.settings().clone(), before)),
                    Err(error) => {
                        self.log("saving the settings", &error);
                        state.settings_mut().data_folder = before;
                        self.state = Some(state);
                        self.data_folder_problem = Some(words::DATA_FOLDER_NOT_SAVED.to_owned());
                        None
                    }
                }
            }
            None if matches!(self.state_problem, Some(Unopened::DataFolder(_))) => {
                let Loaded {
                    mut settings,
                    unreadable,
                } = Settings::load(&folders.config);
                if let Some(why) = unreadable.filter(|why| self.was_read || why.is_in_use()) {
                    self.log("the settings", &why);
                    self.data_folder_problem = Some(words::DATA_FOLDER_NOT_SAVED.to_owned());
                    return;
                }
                let before = std::mem::replace(&mut settings.data_folder, chosen.clone());
                match settings.save(&folders.config) {
                    Ok(()) => Some((settings, before)),
                    Err(error) => {
                        self.log("saving the settings", &error);
                        self.data_folder_problem = Some(words::DATA_FOLDER_NOT_SAVED.to_owned());
                        None
                    }
                }
            }
            None => {
                self.data_folder_problem = Some(words::DATA_FOLDER_NOT_SAVED.to_owned());
                None
            }
        };
        let Some((mut settings, before)) = written else {
            return;
        };
        let path = chosen.as_deref().unwrap_or(&folders.data);
        let answering = self.own.answering.as_ref();
        match State::open_holding(folders.clone(), self.held_data(path), answering) {
            Ok(state) => {
                // With the choice, which the file names by now. State::judge records the folder as
                // used and claims it once both game paths are set.
                self.adopt(state);
                self.state_problem = None;
                self.data_folder_problem = None;
                // The play time and sessions of the folder left go; the next judge reads the new
                // one's record.
                self.history = None;
                self.show_history();
                self.sync_logs();
                self.cancel_launcher();
                // What the last check counted belongs to the old folder.
                #[cfg(any(target_os = "linux", windows))]
                {
                    self.downloads = None;
                    self.build_target_changed();
                }
            }
            // The file names the choice by now, and opens with it once the other program lets go.
            Err(StartError::SettingsHeld { .. }) => {
                self.data_folder_problem = None;
                self.open_state();
            }
            Err(error) => {
                self.log("the data folder chosen", &error);
                let refused = words::start_error(&error, self.parts.home.as_deref());
                settings.data_folder = before;
                if let Err(error) = settings.save(&folders.config) {
                    self.log("saving the settings", &error);
                }
                self.open_state();
                self.data_folder_problem = Some(refused);
            }
        }
        self.catch_up();
        // The space, the folders and the builds of the data folder in use are looked at again.
        #[cfg(any(target_os = "linux", windows))]
        self.start_check();
        #[cfg(any(target_os = "linux", windows))]
        self.look_at_builds();
    }

    /// macOS runs no job and looks after no saves, which hold a data folder elsewhere.
    #[cfg(not(any(target_os = "linux", windows)))]
    #[allow(
        clippy::unused_self,
        clippy::allow_attributes,
        reason = "the jobs that hold a data folder come with macOS's start"
    )]
    fn held_data(&self, _chosen: &Path) -> Option<&DataFolder> {
        None
    }

    /// The data folder in use, or while the settings are not open, as during a game started outside
    /// the window, the one they name: the same path as once they are.
    fn data_folder(&self) -> Option<PathBuf> {
        if let Some(state) = &self.state {
            return Some(state.data_folder().to_path_buf());
        }
        let folders = self.parts.folders.as_ref().ok()?;
        let chosen = self.more.data_folder.as_ref().unwrap_or(&folders.data);
        Some(state::resolve(chosen))
    }

    /// The versions of larp's official release for this computer's card, and of the tested Proton,
    /// that the next start uses: those the signed list names, until the person has others.
    fn next_versions(&self) -> (Option<String>, String) {
        #[cfg(any(target_os = "linux", windows))]
        let maker = self.known_card.as_ref().and_then(CardMaker::of);
        #[cfg(not(any(target_os = "linux", windows)))]
        let maker = None;
        match (&self.updates, &self.lists) {
            (Some(updates), _) => updates.with_start(maker, |_, next| {
                (next.larp.map(|larp| larp.version), next.proton.version)
            }),
            (None, Some(lists)) => {
                let list = lists.current();
                let larp = Larp::for_card(&list.larp, SYSTEM, maker);
                (
                    larp.map(|larp| larp.version.clone()),
                    list.proton.version.clone(),
                )
            }
            (None, None) => (None, String::new()),
        }
    }

    /// Settings as `more` holds them.
    fn more_shown(&self) -> More {
        let settings = &self.more;
        let recommended = |part: Part| {
            let mut recommended = settings.clone();
            recommended.reset(part);
            recommended == *settings
        };
        let (larp_version, tested_proton) = self.next_versions();
        let news = self.update_news();
        #[cfg(target_os = "linux")]
        let (proton, proton_version) = self.proton_shown(!recommended(Part::Proton), tested_proton);
        // The Proton page is Linux's alone.
        #[cfg(not(target_os = "linux"))]
        let (proton, proton_version) = {
            drop(tested_proton);
            (shown::ProtonSettings::default(), None)
        };
        let graphics = self.graphics_shown();
        #[cfg(target_os = "linux")]
        let verdicts = self.extra_verdicts();
        // No sandbox judges extra folders elsewhere.
        #[cfg(not(target_os = "linux"))]
        let verdicts: Option<&[Option<String>]> = None;
        More {
            graphics: Box::new(graphics),
            proton,
            folders: shown::FolderSettings {
                data_folder: self.shown_data_folder(),
                data_folder_problem: self.data_folder_problem.clone().or_else(|| {
                    let (_, verdict) = self.judged.as_ref()?;
                    verdict.clone().err()
                }),
                extra: settings
                    .extra_folders
                    .iter()
                    .enumerate()
                    .map(
                        |(index, ExtraFolder { path, writable, .. })| shown::ExtraFolder {
                            path: path.clone(),
                            writable: *writable,
                            problem: verdicts
                                .and_then(|verdicts| verdicts.get(index).cloned().flatten()),
                        },
                    )
                    .collect(),
                changed: !recommended(Part::Folders),
                typing: self.typing_folder.clone(),
            },
            updates: Box::new(shown::UpdateSettings {
                larp: larp_version,
                larp_current: self.offers_count(),
                proton: proton_version,
                news,
                checking: self.checking_updates(),
                checked: self
                    .checked_at()
                    .map(|at| words::checked_ago(at, (self.parts.clock)())),
                current: self.offers_count(),
                #[cfg(any(target_os = "linux", windows))]
                current_builds: self.current_builds(),
                daily: settings.daily_update_check,
                changed: !recommended(Part::Updates),
                offers: self.offers_shown(),
                #[cfg(any(target_os = "linux", windows))]
                taken: self.taken().into_iter().map(|(what, _)| what).collect(),
                new_launcher: self.own.notice.clone(),
                ..shown::UpdateSettings::default()
            }),
            sources: self.sources_shown(),
            advanced: shown::AdvancedSettings {
                // Only Linux has a sandbox to turn off.
                sandbox_off: Platform::THIS == Platform::Linux && settings.sandbox_off,
                lists_off: settings.lists_off,
                changed: !recommended(Part::Advanced),
            },
            window: shown::WindowSettings {
                interface_size: shown::interface_size_near(settings.interface_size),
                start_maximized: settings.start_maximized,
                changed: !recommended(Part::InterfaceSize) || !recommended(Part::StartMaximized),
                kept_size: settings.window_size,
            },
            unsaved: self.unsaved_spot,
        }
    }

    /// The Graphics page's rows for the preset that counts, the computer, the HDR switch and the
    /// person's changes.
    fn graphics_shown(&self) -> shown::GraphicsSettings {
        let changes = &self.more.profile_switches;
        let rows_of = |chosen: Option<preset::PresetRef<'_>>,
                       computer: &preset::Computer,
                       own: &[(&'static str, &'static str)]| {
            preset::graphics(Overrides::of(&self.more), chosen, computer, changes, own)
        };
        #[cfg(any(target_os = "linux", windows))]
        let own = self.own_defaults_for(&self.more);
        #[cfg(any(target_os = "linux", windows))]
        let built = self.with_pick(|_, computer, chosen, _| {
            let chosen = chosen.filter(|chosen| self.is_settled(chosen));
            rows_of(chosen.map(preset::Chosen::preset), computer, &own)
        });
        #[cfg(any(target_os = "linux", windows))]
        let built = built.unwrap_or_else(|| rows_of(None, &preset::Computer::default(), &own));
        #[cfg(not(any(target_os = "linux", windows)))]
        let built = rows_of(None, &preset::Computer::default(), &[]);
        #[cfg(any(target_os = "linux", windows))]
        let mut built = built;
        #[cfg(any(target_os = "linux", windows))]
        {
            built.build = self.chosen_build();
        }
        // Something differs from what SixStar recommends: a single change, or another preset than
        // the one the automatic pick gives this computer.
        #[cfg(any(target_os = "linux", windows))]
        let differs = self.with_pick(|list, computer, chosen, _| match chosen {
            Some(preset::Chosen::Own(_)) => true,
            Some(preset::Chosen::Listed(picked)) => preset::pick(list, computer, None)
                .is_none_or(|automatic| automatic.preset.id != picked.preset.id),
            None => !matches!(self.more.profile, Profile::Automatic { .. }),
        });
        #[cfg(not(any(target_os = "linux", windows)))]
        let differs: Option<bool> = None;
        let differs = differs.unwrap_or(!matches!(self.more.profile, Profile::Automatic { .. }));
        let mut graphics = shown::GraphicsSettings::from_settings(&built, &self.more);
        graphics.changed = !self.more.profile_switches.is_empty() || differs;
        let (reveal_name, reveal_serial) = self.graphics_reveal();
        graphics.reveal = reveal_name.and_then(|name| {
            graphics.rows.iter().position(|row| {
                matches!(
                    row.kind,
                    shown::GraphicsKind::Option | shown::GraphicsKind::Custom
                ) && row.name == name
            })
        });
        graphics.reveal_serial = reveal_serial;
        graphics.own = self
            .more
            .profile
            .own_name()
            .filter(|name| {
                self.more
                    .own_presets
                    .iter()
                    .any(|preset| preset.name == *name)
            })
            .map(str::to_owned);
        graphics.locked = self.state.is_none();
        graphics.form.clone_from(&self.graphics_form);
        graphics.notice.clone_from(&self.graphics_notice);
        graphics
    }

    /// Sets the Graphics option `name` to `value` as the person's single change; the preset's own
    /// value takes it away again. The Proton page's switches own their names, so no change of them
    /// is kept here. A name with a section, such as `picture/foo`, is one of the person's own
    /// settings and keeps its value.
    fn pick_graphics(&mut self, name: &str, value: &str) {
        if crate::engine::list::split_custom(name).is_some() {
            self.set_custom_setting(name, value);
            return;
        }
        let Some(allowed) = ALLOWED.iter().find(|allowed| allowed.name == name) else {
            return;
        };
        #[cfg(any(target_os = "linux", windows))]
        if self
            .chosen_build()
            .is_some_and(|(_, rules)| rules.unused(allowed))
        {
            return;
        }
        let overrides = Overrides::of(&self.more);
        if allowed.switch_decided() || overrides.setting(name, value, None).is_err() {
            return;
        }
        let rows_of = |chosen: Option<preset::PresetRef<'_>>,
                       computer: &preset::Computer,
                       own: &[(&'static str, &'static str)]| {
            preset::graphics(overrides, chosen, computer, &BTreeMap::new(), own)
        };
        #[cfg(any(target_os = "linux", windows))]
        let own = self.own_defaults_for(&self.more);
        #[cfg(any(target_os = "linux", windows))]
        let without_changes = self.with_pick(|_, computer, chosen, _| {
            let chosen = chosen.filter(|chosen| self.is_settled(chosen));
            rows_of(chosen.map(preset::Chosen::preset), computer, &own)
        });
        #[cfg(any(target_os = "linux", windows))]
        let without_changes =
            without_changes.unwrap_or_else(|| rows_of(None, &preset::Computer::default(), &own));
        #[cfg(not(any(target_os = "linux", windows)))]
        let without_changes = rows_of(None, &preset::Computer::default(), &[]);
        let is_recommended = without_changes
            .rows
            .iter()
            .find(|row| row.name == name)
            .is_some_and(|row| match &row.value {
                preset::RowValue::Preset(preset) => preset.value == value,
                preset::RowValue::Own { value: own } => own == value,
                preset::RowValue::Person { .. } | preset::RowValue::Default => false,
            });
        if is_recommended {
            self.more.profile_switches.remove(name);
        } else {
            self.more
                .profile_switches
                .insert(name.to_owned(), value.to_owned());
        }
        self.more.decided(name);
        let rows = self.graphics_shown().rows;
        let spot = rows
            .iter()
            .position(|row| row.kind == shown::GraphicsKind::Option && row.name == name)
            .unwrap_or(0);
        self.changed(Spot::Graphics(spot));
    }

    /// The Proton section as Settings hold it, `changed` from the recommended values, with the
    /// version of the Proton in use. `tested` is the version of the one the signed list names.
    #[cfg(target_os = "linux")]
    fn proton_shown(
        &self,
        changed: bool,
        tested: String,
    ) -> (shown::ProtonSettings, Option<String>) {
        let settings = &self.more;
        let option = |name: &str| {
            settings
                .wayland_driver_options
                .get(name)
                .map(String::as_str)
        };
        let listed = self.builds();
        let installed = listed.iter().map(|build| {
            let untested = settings.lists_off && build.other_runtime && build.refused.is_some();
            ProtonBuild {
                name: folder_name(&build.path),
                refused: if untested {
                    None
                } else {
                    build.refused.clone()
                },
                untested,
            }
        });
        let builds: Vec<ProtonBuild> = [ProtonBuild {
            name: tested,
            refused: None,
            untested: false,
        }]
        .into_iter()
        .chain(installed)
        .collect();
        // In the list's order, after the tested build.
        let place = |path: &PathBuf| {
            listed
                .iter()
                .position(|build| build.path == *path)
                .map(|index| index + 1)
        };
        let in_use = match &settings.proton {
            Proton::Installed { path, .. } => place(path).unwrap_or(0),
            Proton::Tested { .. } | Proton::Unknown { .. } => 0,
        };
        let chosen = self
            .viewed_proton
            .as_ref()
            .and_then(place)
            .unwrap_or(in_use);
        let version = builds.get(in_use).map(|build| build.name.clone());
        let failure = |tool: Kind| {
            let (failed, sentence) = self.tool_failure.as_ref()?;
            (*failed == tool).then(|| sentence.clone())
        };
        let proton = shown::ProtonSettings {
            builds,
            chosen,
            on: [
                (ProtonSwitch::RawInput, option(RAW_INPUT) == Some("1")),
                (ProtonSwitch::NoFrame, option(NO_FRAME) == Some("1")),
                (ProtonSwitch::Hdr, settings.hdr),
                (ProtonSwitch::Ntsync, settings.ntsync),
            ]
            .into_iter()
            .filter_map(|(switch, on)| on.then_some(switch))
            .collect(),
            variables: lists::variable_rows(settings),
            changed,
            unavailable: self.ready_to_begin(Kind::Reset),
            reset_done: self.reset_done.clone(),
            reset_failure: failure(Kind::Reset),
            winecfg_failure: failure(Kind::Winecfg),
        };
        (proton, version)
    }

    /// The data folder the Folders page names: the one in use, or the one chosen while none is.
    fn shown_data_folder(&self) -> Option<PathBuf> {
        match (&self.state, &self.more.data_folder) {
            (None, Some(chosen)) => Some(chosen.clone()),
            _ => self.data_folder(),
        }
    }

    /// What the extra folders are judged on now; `None` where there are none.
    #[cfg(target_os = "linux")]
    fn folder_inputs(&self) -> Option<FolderInputs> {
        let settings = &self.more;
        if settings.extra_folders.is_empty() {
            return None;
        }
        let installed_proton = match &settings.proton {
            Proton::Installed { path, .. } => Some(path.clone()),
            Proton::Tested { .. } | Proton::Unknown { .. } => None,
        };
        let data_folder = self.data_folder()?;
        let known = self.state.as_ref().map_or(settings, State::settings);
        Some(FolderInputs {
            home: self.parts.home.clone()?,
            config: self.parts.folders.as_ref().ok()?.config.clone(),
            other_data_folders: known.other_data_folders(&data_folder),
            data_folder,
            installed_proton,
            game: [&self.screen.folder, &self.screen.exe]
                .into_iter()
                .filter_map(|slot| slot.beneath().path())
                .map(Path::to_path_buf)
                .collect(),
            extra: settings
                .extra_folders
                .iter()
                .map(|folder| (folder.path.clone(), folder.writable))
                .collect(),
            wayland: self
                .report
                .as_ref()
                .and_then(|report| report.wayland.clone()),
            sandbox_off: settings.sandbox_off,
        })
    }

    /// Judges the extra folders beside the window, as the sandbox would at the start, whenever
    /// what it would be given differs from what they were judged on. With the sandbox off only
    /// the colon rule applies, which is judged at once.
    #[cfg(target_os = "linux")]
    fn judge_extra_folders(&mut self) {
        let inputs = self.folder_inputs();
        if self.extra_judged.as_ref().map(|(judged, _)| judged) == inputs.as_ref() {
            return;
        }
        let Some(inputs) = inputs else {
            self.extra_judged = None;
            return;
        };
        self.folders_judged = self.folders_judged.wrapping_add(1);
        if inputs.sandbox_off {
            let extra: Vec<sandbox::ExtraFolder> = inputs
                .extra
                .iter()
                .map(|(path, writable)| sandbox::ExtraFolder {
                    path: path.clone(),
                    writable: *writable,
                })
                .collect();
            let verdicts = sandbox::check_extra_colons(&extra)
                .into_iter()
                .map(|verdict| {
                    let refused = verdict.err()?;
                    Some(words::extra_folder(&refused, &inputs.home, &inputs.config))
                })
                .collect();
            self.extra_judged = Some((inputs, Some(verdicts)));
            return;
        }
        let judged = self.folders_judged;
        self.extra_judged = Some((inputs.clone(), None));
        let (sender, log) = (self.sender.clone(), Arc::clone(&self.parts.log));
        self.spawn("extra folders", move || {
            // The person's folders; the launcher's own come after them.
            let verdicts = sandbox::check_extra(&inputs.sandbox())
                .into_iter()
                .take(inputs.extra.len())
                .map(|verdict| {
                    let refused = verdict.err()?;
                    log(&format!(
                        "the sandbox would refuse an extra folder: {refused}"
                    ));
                    Some(words::extra_folder(&refused, &inputs.home, &inputs.config))
                })
                .collect();
            deliver(&sender, Message::FoldersJudged(judged, verdicts));
        });
    }

    /// For each extra folder, why the sandbox would refuse it, once it was judged as it is now.
    #[cfg(target_os = "linux")]
    fn extra_verdicts(&self) -> Option<&[Option<String>]> {
        let (judged, verdicts) = self.extra_judged.as_ref()?;
        (Some(judged) == self.folder_inputs().as_ref())
            .then_some(verdicts.as_deref())
            .flatten()
    }

    fn slot(&mut self, which: Which) -> &mut Slot {
        match which {
            Which::Folder => &mut self.screen.folder,
            Which::Exe => &mut self.screen.exe,
        }
    }

    /// Puts what a search found or the settings keep into a slot. A box to type in over it stays
    /// open, with what was typed so far.
    fn put(&mut self, which: Which, slot: Slot) {
        *self.slot(which).beneath_mut() = slot;
    }

    /// Whether both slots hold a path, so that there is a game to start.
    #[cfg(any(target_os = "linux", windows))]
    fn game_chosen(&self) -> bool {
        [&self.screen.folder, &self.screen.exe]
            .iter()
            .all(|slot| slot.beneath().path().is_some())
    }

    /// Opens the desktop's window to choose in, beside the launcher's, in the folder the path it
    /// chooses lies in now. The one asked for before is given up.
    fn choose(&mut self, choice: Choice) {
        self.forget_kept_play();
        self.give_up_window(|_| true);
        #[cfg(not(target_os = "linux"))]
        if let Some(at) = self
            .still_open
            .iter()
            .position(|open| open.choice == choice)
        {
            self.choosing = Some(self.still_open.swap_remove(at));
            return;
        }
        self.choices = self.choices.wrapping_add(1);
        let number = self.choices;
        #[cfg(target_os = "linux")]
        let window = Arc::new(Window::default());
        self.choosing = Some(Choosing {
            number,
            choice: choice.clone(),
            opened: SystemTime::now(),
            #[cfg(target_os = "linux")]
            window: Arc::clone(&window),
        });
        let now = match &choice {
            Choice::Slot(which) => self.slot(*which).beneath().path().map(Path::to_path_buf),
            Choice::DataFolder => self.shown_data_folder(),
            Choice::ModFile
            | Choice::ModFolder
            | Choice::MoveInFolder
            | Choice::ExportSave
            | Choice::ReportSave
            | Choice::SettingsFile
            | Choice::SaveSet { .. }
            | Choice::SaveArchive
            | Choice::SaveFolder => None,
            Choice::ExtraFolder => self
                .more
                .extra_folders
                .last()
                .map(|folder| folder.path.clone()),
        };
        // A path that is not a full one, such as a refused data folder, starts nowhere.
        let start_in = now
            .as_deref()
            .filter(|now| now.is_absolute())
            .and_then(Path::parent)
            .map(Path::to_path_buf);
        let portal = self.parts.portal.clone();
        let sender = self.sender.clone();
        let opened = thread::Builder::new()
            .name("chooser".to_owned())
            .spawn(move || {
                #[cfg(target_os = "linux")]
                let answer = portal.choose_in(&window, &choice, start_in.as_deref());
                #[cfg(not(target_os = "linux"))]
                let answer = portal.choose(choice, start_in.as_deref());
                deliver(&sender, Message::Chosen(number, answer));
            });
        if let Err(error) = opened {
            self.log("the chooser thread", &error);
            self.chosen(number, Err(PortalError::NotOpened(error.to_string())));
        }
    }

    /// Gives up the wait for the desktop's window where `is_meant` says so of what it is for: its
    /// answer counts no longer. On Linux the window closes. The other systems give no hold on
    /// theirs, which stays open until the next press for the same choice waits for it again.
    fn give_up_window(&mut self, is_meant: impl FnOnce(&Choice) -> bool) {
        let Some(given_up) = self.choosing.take_if(|open| is_meant(&open.choice)) else {
            return;
        };
        #[cfg(target_os = "linux")]
        if let Err(error) = given_up.window.close() {
            self.log("closing the desktop's window", &error);
        }
        #[cfg(not(target_os = "linux"))]
        self.still_open.push(given_up);
    }

    /// Takes the answer of the window with this number, unless that one was given up.
    fn chosen(&mut self, number: u64, answer: Result<Option<PathBuf>, PortalError>) {
        let Some(Choosing { choice, opened, .. }) =
            self.choosing.take_if(|choosing| choosing.number == number)
        else {
            #[cfg(not(target_os = "linux"))]
            self.still_open.retain(|open| open.number != number);
            return;
        };
        match (choice, answer) {
            #[cfg(any(target_os = "linux", windows))]
            (choice @ (Choice::ModFile | Choice::ModFolder), answer) => {
                self.mod_chosen(choice, answer);
            }
            #[cfg(any(target_os = "linux", windows))]
            (Choice::SaveSet { .. } | Choice::SaveArchive | Choice::SaveFolder, answer) => {
                self.save_chosen(opened, answer);
            }
            (Choice::ReportSave, answer) => self.report_place_chosen(opened, answer),
            #[cfg(any(target_os = "linux", windows))]
            (Choice::MoveInFolder, answer) => self.move_in_chosen(answer),
            #[cfg(not(any(target_os = "linux", windows)))]
            (Choice::MoveInFolder, _) => {}
            (_, Ok(None)) => {}
            (Choice::Slot(which), Ok(Some(path))) => self.pick(which, path),
            (Choice::DataFolder, Ok(Some(path))) => self.take_folder(FolderBox::Data, path),
            (Choice::ExtraFolder, Ok(Some(path))) => self.take_folder(FolderBox::Extra, path),
            (Choice::ExportSave, Ok(Some(path))) => {
                self.start_export(path, place::Agreed::InWindow(opened));
            }
            (Choice::SettingsFile, Ok(Some(path))) => self.start_import(path),
            (Choice::Slot(which), Err(error)) => {
                self.log("the desktop's window to choose in", &error);
                let sentence = self.unopened_chooser(&error);
                let slot = self.slot(which);
                let earlier = Box::new(std::mem::take(slot.beneath_mut()));
                *slot = Slot::Typing { sentence, earlier };
            }
            (Choice::DataFolder, Err(error)) => self.type_folder(FolderBox::Data, &error),
            (Choice::ExtraFolder, Err(error)) => self.type_folder(FolderBox::Extra, &error),
            (Choice::ExportSave, Err(error)) => {
                self.log("the desktop's window to save in", &error);
                self.graphics_form = Some(shown::GraphicsForm::ExportPath {
                    why: self.unopened_chooser(&error),
                });
            }
            (Choice::SettingsFile, Err(error)) => {
                self.log("the desktop's window to choose in", &error);
                self.graphics_form = Some(shown::GraphicsForm::ImportPath {
                    why: self.unopened_chooser(&error),
                });
            }
            // The systems without the Mods page choose no mod.
            #[cfg(not(any(target_os = "linux", windows)))]
            (Choice::ModFile | Choice::ModFolder, Ok(Some(_)) | Err(_)) => {}
            // macOS starts no game yet, whose saves these four are for.
            #[cfg(not(any(target_os = "linux", windows)))]
            (
                Choice::SaveSet { .. } | Choice::SaveArchive | Choice::SaveFolder,
                Ok(Some(_)) | Err(_),
            ) => {}
        }
    }

    /// Opens the box of the Folders page to type this folder in, where no window to choose in
    /// opened.
    fn type_folder(&mut self, folder: FolderBox, error: &PortalError) {
        self.log("the desktop's window to choose in", error);
        self.typing_folder = Some((folder, self.unopened_chooser(error)));
    }

    fn stop_typing_folder(&mut self, folder: FolderBox) {
        self.typing_folder.take_if(|(open, _)| *open == folder);
    }

    /// Takes a folder the person chose or typed: the page says beside it when it cannot be used.
    fn take_folder(&mut self, folder: FolderBox, path: PathBuf) {
        self.stop_typing_folder(folder);
        self.forget_kept_play();
        // A folder typed with `..` is the folder it leads to, not a path to refuse.
        let path =
            if path.is_absolute() && path.components().any(|part| part == Component::ParentDir) {
                state::resolve(&path)
            } else {
                path
            };
        match folder {
            FolderBox::Data => self.change_data_folder(Some(path)),
            FolderBox::Extra => {
                let extra = &mut self.more.extra_folders;
                if extra.iter().all(|folder| folder.path != path) {
                    extra.push(ExtraFolder::new(path, false));
                    self.changed(Spot::ExtraFolders);
                }
            }
        }
    }

    /// The sentence in a box whose Choose found no window to choose in: the missing portal's
    /// package the system check found, or no portal reaching the window, or why the chooser did
    /// not answer with a local file.
    #[cfg(target_os = "linux")]
    fn unopened_chooser(&self, error: &PortalError) -> String {
        let missing = self.report.as_ref().and_then(|report| {
            report.problems.iter().find_map(|problem| match problem {
                Problem::NoDesktopPortal { package } => Some(*package),
                _ => None,
            })
        });
        if let Some(package) = missing {
            return words::no_portal(package);
        }
        match error {
            PortalError::Bus(_) => words::no_portal(None),
            PortalError::NotAFile(_) => words::CHOOSER_NO_LOCAL_FILE.to_owned(),
            PortalError::Ended(_)
            | PortalError::Gone
            | PortalError::NotOpened(_)
            | PortalError::NoBrowser(_) => words::CHOOSER_FAILED.to_owned(),
        }
    }

    /// The sentence in a slot whose Choose found no window to choose in. Windows and macOS have no
    /// desktop portal to install.
    #[cfg(not(target_os = "linux"))]
    fn unopened_chooser(&self, _error: &PortalError) -> String {
        words::CHOOSER_UNOPENED.to_owned()
    }

    /// Starts the search from a path the person picked; one still under way is dropped.
    fn pick(&mut self, which: Which, path: PathBuf) {
        self.forget_kept_play();
        self.touched = true;
        self.stop_typing(which);
        self.half_mut(which).open = true;
        self.half_mut(other(which)).waiting = None;
        self.search(which, path, false);
    }

    /// Closes the box to type in over a slot, which holds again what it held before.
    fn stop_typing(&mut self, which: Which) {
        let slot = self.slot(which);
        *slot = std::mem::take(slot.beneath_mut());
    }

    /// Starts the search from `path`; a box to type in over the slot stays open.
    fn search(&mut self, which: Which, path: PathBuf, from_list: bool) {
        if let Some(cancel) = self.cancel.take() {
            cancel.stop();
            // The dropped search's answer is not taken: it carries an older number. A path the
            // person picked stays theirs, unsearched; one picked from a list goes with its search,
            // and the game's own comes back.
            for which in [Which::Folder, Which::Exe] {
                let is_own = self.half(which).open;
                let slot = self.slot(which).beneath_mut();
                let Slot::Searching { path, .. } = slot else {
                    continue;
                };
                if is_own {
                    *slot = Slot::Filled {
                        path: std::mem::take(path),
                        origin: Origin::Chosen,
                    };
                } else {
                    *slot = Slot::Empty;
                    self.show_half(which);
                }
            }
        }
        self.search += 1;
        let search = self.search;
        let cancel = Cancel::new();
        self.cancel = Some(cancel.clone());
        let searching = Slot::Searching {
            path: path.clone(),
            slow: false,
        };
        self.put(which, searching);
        let sender = self.sender.clone();
        let (exe_from_folder, folder_from_exe) =
            (self.parts.exe_from_folder, self.parts.folder_from_exe);
        self.spawn("search", move || {
            let found = match which {
                Which::Folder => Found::Folder {
                    answer: exe_from_folder(&path, &cancel),
                    picked: path,
                    from_list,
                },
                Which::Exe => Found::Exe {
                    answer: folder_from_exe(&path, &cancel),
                    picked: path,
                },
            };
            deliver(&sender, Message::Found(search, found));
        });
        let sender = self.sender.clone();
        self.spawn("search clock", move || {
            thread::sleep(PATIENCE);
            deliver(&sender, Message::Slow(search));
        });
    }

    fn pick_match(&mut self, which: Which, index: usize) {
        let Slot::Several { matches, .. } = self.slot(which) else {
            return;
        };
        let Some(Match { path, origin }) = matches.get(index).cloned() else {
            return;
        };
        self.forget_kept_play();
        self.touched = true;
        match origin {
            // The list came with the path in the other slot, also while a newer pick there still
            // searches: the two are the game until that one is found good.
            Some(origin) => {
                *self.half_mut(which) = Half::found(Some(&path));
                self.put(which, Slot::Filled { path, origin });
                self.save();
            }
            // A game folder from those below the pick: its exe is still to be found.
            None => {
                self.half_mut(which).open = false;
                self.half_mut(other(which)).waiting = None;
                self.search(which, path, true);
            }
        }
    }

    fn found(&mut self, found: Found) {
        match found {
            Found::Folder {
                picked,
                from_list,
                answer,
            } => self.found_from_folder(picked, from_list, answer),
            Found::Exe { picked, answer } => self.found_from_exe(picked, answer),
        }
        self.settle();
    }

    fn found_from_folder(
        &mut self,
        picked: PathBuf,
        from_list: bool,
        answer: Result<FolderAnswer, Stop>,
    ) {
        let answer = match answer {
            Ok(answer) => answer,
            Err(stop) => {
                self.refuse(Which::Folder, picked, &stop);
                return;
            }
        };
        let stopped = answer.stopped.is_some();
        self.log_problems(&answer.problems, answer.stopped.as_ref());
        match answer.outcome {
            FolderOutcome::Game { folder, how, exe } => {
                if from_list {
                    *self.half_mut(Which::Folder) = Half::found(Some(&folder));
                }
                let origin = match how {
                    GameFolderHow::Picked if !from_list => Origin::Chosen,
                    GameFolderHow::Picked | GameFolderHow::Below => Origin::FoundBelow,
                };
                let slot = if stopped && how == GameFolderHow::Below {
                    Slot::Told {
                        path: folder,
                        sentence: words::STOPPED_WITH_MATCH.to_owned(),
                    }
                } else {
                    Slot::Filled {
                        path: folder,
                        origin,
                    }
                };
                self.put(Which::Folder, slot);
                let found: Vec<Match> = exe
                    .found
                    .iter()
                    .map(|found| Match {
                        path: found.path.clone(),
                        origin: Some(exe_origin(found.place)),
                    })
                    .collect();
                let nothing = if stopped {
                    Slot::Refused {
                        path: None,
                        sentence: words::stopped_without_match(Which::Exe),
                        kept: None,
                    }
                } else if !exe.problems.is_empty() {
                    Slot::Refused {
                        path: None,
                        sentence: words::UNREADABLE_NEARBY.to_owned(),
                        kept: None,
                    }
                } else {
                    Slot::NotFound
                };
                self.fill_other(Which::Exe, found, stopped, words::SEVERAL_EXES, nothing);
            }
            FolderOutcome::Several(folders) => {
                let list = Slot::Several {
                    path: Some(picked),
                    sentence: words::SEVERAL_FOLDERS.to_owned(),
                    matches: folders
                        .into_iter()
                        .map(|path| Match { path, origin: None })
                        .collect(),
                };
                self.put(Which::Folder, list);
                self.empty_other(Which::Exe, Slot::Empty);
            }
            FolderOutcome::NotAGameFolder => {
                let sentence = if stopped {
                    words::stopped_without_match(Which::Folder)
                } else {
                    words::NO_GAME_FOLDER.to_owned()
                };
                self.refuse_pick(Which::Folder, picked, sentence);
            }
            FolderOutcome::Config(problem) => {
                self.log("the game folder's config", &problem);
                self.refuse_pick(Which::Folder, picked, words::UNREADABLE_CONFIG.to_owned());
            }
        }
    }

    fn found_from_exe(&mut self, picked: PathBuf, answer: Result<ExeAnswer, Stop>) {
        let answer = match answer {
            Ok(answer) => answer,
            Err(stop) => {
                self.refuse(Which::Exe, picked, &stop);
                return;
            }
        };
        let stopped = answer.stopped.is_some();
        self.log_problems(&answer.problems, answer.stopped.as_ref());
        let exe = Slot::Filled {
            path: picked,
            origin: Origin::Chosen,
        };
        self.put(Which::Exe, exe);
        let found: Vec<Match> = answer
            .found
            .iter()
            .map(|found| Match {
                path: found.path.clone(),
                origin: Some(folder_origin(found.place)),
            })
            .collect();
        let nothing = if stopped {
            Slot::Refused {
                path: None,
                sentence: words::stopped_without_match(Which::Folder),
                kept: None,
            }
        } else if !answer.problems.is_empty() {
            Slot::Refused {
                path: None,
                sentence: words::UNREADABLE_NEARBY.to_owned(),
                kept: None,
            }
        } else {
            Slot::NotFound
        };
        self.fill_other(
            Which::Folder,
            found,
            stopped,
            words::SEVERAL_NAMING,
            nothing,
        );
        self.look_at_the_folder_beside();
    }

    /// Puts what a search found into the slot it did not start from.
    fn fill_other(
        &mut self,
        which: Which,
        found: Vec<Match>,
        stopped: bool,
        several: &str,
        nothing: Slot,
    ) {
        let next = match <[Match; 1]>::try_from(found) {
            Ok([Match { path, .. }]) if stopped => Slot::Told {
                path,
                sentence: words::STOPPED_WITH_MATCH.to_owned(),
            },
            Ok([Match { path, origin }]) => Slot::Filled {
                path,
                origin: origin.unwrap_or(Origin::Chosen),
            },
            Err(found) if found.is_empty() => {
                self.empty_other(which, nothing);
                return;
            }
            Err(matches) => Slot::Several {
                path: None,
                sentence: several.to_owned(),
                matches,
            },
        };
        *self.half_mut(which) = Half::found(next.path());
        self.put(which, next);
    }

    /// Nothing was found for the slot a search did not start from: a path of an earlier game goes
    /// unless it is what stays beside this pick; a box to type in stays too.
    fn empty_other(&mut self, which: Which, nothing: Slot) {
        if !self.stays_beside_a_pick(which) {
            self.put(which, nothing);
        }
    }

    fn refuse(&mut self, which: Which, picked: PathBuf, stop: &Stop) {
        self.log("the search", stop);
        if let Some(sentence) = words::stop(stop, which) {
            self.refuse_pick(which, picked, sentence);
        }
    }

    fn log_problems(&self, problems: &[find::Problem], stopped: Option<&find::StoppedEarly>) {
        for problem in problems {
            let path = problem.path.display();
            (self.parts.log)(&match &problem.kind {
                ProblemKind::Folder(kind) => format!("the search could not list {path}: {kind}"),
                ProblemKind::Config(config) => format!("the search skipped {path}: {config}"),
                ProblemKind::Exe(kind) => format!("the search could not read {path}: {kind}"),
            });
        }
        if let Some(stopped) = stopped {
            self.log("the search", stopped);
        }
    }

    /// What stands beside Play: the job under way, else the first thing that stops the game, else
    /// how the last game ended, else advice.
    fn beside_play(&self) -> Beside {
        if let Some(stage) = self.stage_before_advice() {
            return stage.into();
        }
        #[cfg(any(target_os = "linux", windows))]
        if let Some(advice) = self.advice() {
            return advice;
        }
        Stage::Ready.into()
    }

    /// The advice that stands beside Play when nothing goes before it.
    #[cfg(any(target_os = "linux", windows))]
    fn advice(&self) -> Option<Beside> {
        // What the next start would refuse stands before every other advice: the line says what
        // Play would do. Without a game to start, the game is what is missing first.
        if self.game_chosen()
            && let Some(refusal) = self.start_refusal()
        {
            return Some(refusal.into());
        }
        // The preset's need at the game's size decides whether the card has video memory enough:
        // larp's one figure for every preset would warn the cards a preset is made for. The box
        // under the preset carries a card short of the chosen preset alone.
        self.report
            .as_ref()?
            .problems
            .iter()
            .filter(|problem| !matches!(problem, Problem::LowVideoMemory { .. }))
            .find_map(|problem| self.advice_on(problem))
            .or_else(|| Some(Stage::Advised(self.update_advice()?).into()))
    }

    /// The advice on a problem of the last report.
    #[cfg(target_os = "linux")]
    #[expect(
        clippy::unnecessary_wraps,
        clippy::unused_self,
        reason = "on Windows a problem can be about something Play no longer starts"
    )]
    fn advice_on(&self, problem: &Problem) -> Option<Beside> {
        Some(Stage::Advised(words::problem(problem)).into())
    }

    /// The advice on a problem of the last report, with the fix it offers. A shader heap that was
    /// read for something Play no longer starts gives none: the next report says how it is now.
    #[cfg(windows)]
    fn advice_on(&self, problem: &Problem) -> Option<Beside> {
        if !matches!(problem, Problem::SmallShaderHeap { larp: Some(_), .. }) {
            return Some(Stage::Advised(words::problem(problem)).into());
        }
        let fix = self.heap_fix(problem)?;
        let sentence = match &self.heap {
            Heap::ByHand {
                fix: tried,
                sentence,
            } if *tried == fix => sentence.clone(),
            Heap::ByHand { .. } | Heap::Untouched | Heap::Raising { .. } => words::problem(problem),
        };
        Some(Beside {
            stage: Stage::Advised(sentence),
            fix: Some(fix),
        })
    }

    /// What stands beside Play in place of the system check's advice: the job under way, what
    /// stops the game, how the last game ended, a change that could not be saved and settings that
    /// could not be read.
    fn stage_before_advice(&self) -> Option<Stage> {
        #[cfg(any(target_os = "linux", windows))]
        if let Some(job) = &self.job {
            return Some(job_stage(job));
        }
        #[cfg(any(target_os = "linux", windows))]
        if self.screen.close
            && let Some(after) = &self.after
        {
            return Some(after.stage.clone());
        }
        let before = self.stage_before_play();
        // How the last game ended stays in front while the saves are read after it.
        #[cfg(any(target_os = "linux", windows))]
        if matches!(before, Some(Stage::CheckingSaves))
            && let Some(after) = &self.after
        {
            return Some(after.stage.clone());
        }
        if before.is_some() {
            return before;
        }
        #[cfg(any(target_os = "linux", windows))]
        if let Some(after) = &self.after {
            return Some(after.stage.clone());
        }
        if self.unsaved {
            return Some(Stage::Advised(words::NOT_SAVED.to_owned()));
        }
        self.recovered.clone().map(Stage::Advised)
    }

    /// Why nobody can look into the data folder or change it: the settings are not open, as while a
    /// game started outside the window or another launcher holds them, or the folder was refused.
    #[cfg(any(target_os = "linux", windows))]
    fn folder_refusal(&self) -> Option<String> {
        if let Some(Unopened::DataFolder(sentence) | Unopened::Other(sentence)) =
            &self.state_problem
        {
            return Some(sentence.clone());
        }
        if let Some((_, verdict)) = &self.judged {
            return verdict.clone().err();
        }
        self.data_held.clone()
    }

    /// What keeps Play from starting anything: what keeps every job from it, then a chosen build
    /// that the list calls malware.
    fn stage_before_play(&self) -> Option<Stage> {
        let before = self.stage_before_job();
        #[cfg(any(target_os = "linux", windows))]
        let before = before.or_else(|| self.blocked_build());
        before
    }

    /// What keeps every job, Play's and the tools', from starting: the settings, then the system
    /// check and what it stands for.
    fn stage_before_job(&self) -> Option<Stage> {
        if let Some(Unopened::DataFolder(sentence) | Unopened::Other(sentence)) =
            &self.state_problem
        {
            return Some(Stage::Blocked(sentence.clone()));
        }
        self.stage_before_start()
    }

    /// What keeps Play from starting the game once the settings are open: the system check, the
    /// data folder's judgement and the extra folders, the check of which still running counts as
    /// not ready.
    #[cfg(any(target_os = "linux", windows))]
    fn stage_before_start(&self) -> Option<Stage> {
        let Some(report) = &self.report else {
            return Some(Stage::Checking);
        };
        if let Some(problem) = report.problems.iter().find(|problem| problem.blocks()) {
            return Some(Stage::Blocked(words::problem(problem)));
        }
        if let Some(sentence) = self.folder_refusal() {
            return Some(Stage::Blocked(sentence));
        }
        #[cfg(target_os = "linux")]
        {
            if self.folder_inputs().is_some() && self.extra_verdicts().is_none() {
                return Some(Stage::Checking);
            }
            // The start would refuse such a folder; the Folders page says which and why.
            if self
                .extra_verdicts()
                .is_some_and(|verdicts| verdicts.iter().any(Option::is_some))
            {
                return Some(Stage::Blocked(words::EXTRA_FOLDER_TO_FIX.to_owned()));
            }
        }
        // An install or removal may replace or delete the folder a start would run from.
        let work = self.build_work_underway();
        #[cfg(any(target_os = "linux", windows))]
        let work = work.or_else(|| self.mod_work());
        work.map(Stage::Blocked)
            .or_else(|| self.storage_stage())
            .or_else(|| self.gone_stage())
            .or_else(|| self.save_stage())
    }

    /// macOS starts no game in this version: the steps that play it there without SixStar stand
    /// beside Play.
    #[cfg(not(any(target_os = "linux", windows)))]
    #[allow(
        clippy::unnecessary_wraps,
        clippy::allow_attributes,
        reason = "the system check that lets a start through there comes with macOS's start"
    )]
    fn stage_before_start(&self) -> Option<Stage> {
        Some(Stage::Blocked(words::MAC_PORT_STEPS.to_owned()))
    }

    /// Judges the data folder against both game paths once the screen holds both and they differ
    /// from what it was judged on, and claims it the first time it passes. A start whose settings
    /// name both paths claims it at once. Without both paths another launcher may still hold the
    /// folder: the window says so, as it would at its start.
    fn judge_data_folder(&mut self) {
        // A box to type in leaves the game under it judged, so that closing it changes nothing.
        let folder = self.screen.folder.beneath().path().map(Path::to_path_buf);
        let exe = self.screen.exe.beneath().path().map(Path::to_path_buf);
        let (Some(game_folder), Some(game_exe)) = (folder.as_deref(), exe.as_deref()) else {
            self.judged = None;
            #[cfg(any(target_os = "linux", windows))]
            self.judge_data_held();
            return;
        };
        let Some(state) = self.state.as_ref() else {
            self.judged = None;
            return;
        };
        #[cfg(any(target_os = "linux", windows))]
        if self.data_held.is_some() {
            // The judgement below says it again if the folder is still another's.
            self.data_held = None;
            self.refused_at = None;
        }
        let judgement = Judgement {
            data_folder: state.data_folder().to_owned(),
            title: crate::engine::find::title_id(game_folder).ok(),
            game_folder: game_folder.to_owned(),
            game_exe: game_exe.to_owned(),
        };
        if self
            .judged
            .as_ref()
            .is_some_and(|(judged, _)| *judged == judgement)
        {
            return;
        }
        let settings = state.settings();
        if settings.game_folder.as_ref() != Some(&judgement.game_folder)
            || settings.game_exe.as_ref() != Some(&judgement.game_exe)
        {
            self.save();
        }
        let Some(state) = self.state.as_mut() else {
            return;
        };
        let verdict = state.judge().map(drop).map_err(|error| {
            if !matches!(error, StartError::GameNotChosen) {
                (self.parts.log)(&format!("the data folder: {error}"));
            }
            #[cfg(any(target_os = "linux", windows))]
            if matches!(error, StartError::DataInUse { .. }) {
                self.refused_at = Some((self.parts.clock)());
            }
            words::start_error(&error, self.parts.home.as_deref())
        });
        let judged_ok = verdict.is_ok();
        self.judged = Some((judgement, verdict));
        // What judging claimed may be what a killed build act left: look at the builds again.
        #[cfg(windows)]
        if judged_ok {
            self.look_at_builds();
        }
        if judged_ok {
            self.refresh_history();
        } else {
            self.history = None;
            self.show_history();
            self.sync_logs();
        }
    }

    /// While no game is judged here, looks whether another launcher holds the data folder: the
    /// window says so, as it would at its start, and asks again by its clock.
    #[cfg(any(target_os = "linux", windows))]
    fn judge_data_held(&mut self) {
        let held = match self.state.as_ref() {
            Some(state)
                if state.data_held_by_another()
                    && game_runs(state.data_folder()).unwrap_or(false) =>
            {
                Some(words::RUNNING_ELSEWHERE.to_owned())
            }
            Some(state) if state.data_held_by_another() => Some(words::start_error(
                &StartError::DataInUse {
                    path: state.data_folder().to_owned(),
                },
                self.parts.home.as_deref(),
            )),
            _ => None,
        };
        if held.is_some() {
            if self.refused_at.is_none() {
                self.refused_at = Some((self.parts.clock)());
            }
        } else if self.state.is_some() {
            self.refused_at = None;
        }
        self.data_held = held;
    }

    /// The mark of a card nobody played the game with on Linux, from the card the last report
    /// named: a report that names none leaves no mark. Windows and macOS carry a line of their
    /// own for the whole system instead.
    #[cfg(target_os = "linux")]
    fn untested_card(&self) -> Option<UntestedCard> {
        let card = self.report.as_ref()?.card.as_ref()?;
        let tested =
            card.maker == hardware::Maker::Amd && preset::model_name(&card.name) == TESTED_CARD;
        (!tested).then_some(UntestedCard)
    }

    /// The Elevate button for the fix that the advice beside Play offers.
    #[cfg(windows)]
    fn elevate_shown(&self, offered: Option<&HeapFix>) -> Elevate {
        match (&self.heap, offered) {
            (_, None) => Elevate::None,
            (Heap::Raising { fix, .. }, Some(offered)) if fix == offered => Elevate::Running,
            (_, Some(_)) => Elevate::Offered,
        }
    }

    fn show(&mut self) {
        self.judge_data_folder();
        self.own.notice = self.launcher_notice();
        #[cfg(target_os = "linux")]
        self.judge_extra_folders();
        #[cfg(any(target_os = "linux", windows))]
        {
            self.show_saves();
            self.show_storage();
            self.screen.saves.reading = self.saves.reading;
            self.forget_other_failure();
        }
        let beside = self.beside_play();
        #[cfg(windows)]
        {
            self.screen.elevate = self.elevate_shown(beside.fix.as_ref());
        }
        self.screen.stage = beside.stage;
        #[cfg(any(target_os = "linux", windows))]
        self.look_at_changes();
        #[cfg(any(target_os = "linux", windows))]
        {
            // It goes with how that game ended, which something that stops Play stands in front of.
            let ending = self.after.as_ref();
            let ending = ending.filter(|after| after.stage == self.screen.stage);
            self.screen.no_backup = ending.and_then(|after| after.no_backup.clone());
        }
        self.screen.last_game = self
            .history
            .as_ref()
            .and_then(state::history::Record::last)
            .and_then(LastGame::of);
        self.screen.more = self.more_shown();
        self.clear_graphics_reveal();
        #[cfg(any(target_os = "linux", windows))]
        {
            self.screen.given = self
                .job
                .as_ref()
                .filter(|job| job.kind.is_game())
                .map(|job| job.given.clone());
            let built = self.builds_shown();
            *self.screen.builds = built;
            self.screen.faults.builds =
                self.screen.builds.unavailable.is_some() && self.builds_fault();
            self.screen.picture = self.picture_shown();
            self.screen.crash = self.crash_shown();
        }
        self.screen.request = self.request.clone();
        #[cfg(any(target_os = "linux", windows))]
        {
            self.screen.mods = self.mods_shown();
            self.screen.faults.mods = self.mods_fault();
        }
        #[cfg(any(target_os = "linux", windows))]
        self.show_move_in();
        self.screen.ready = self.readiness();
        #[cfg(any(target_os = "linux", windows))]
        {
            self.screen.shaders_share = self.job.as_ref().and_then(|job| job.shaders_furthest);
        }
        self.screen.check_answered = self.check_answered();
        self.check_usable();
        #[cfg(target_os = "linux")]
        {
            self.screen.untested_card = self.untested_card();
        }
        if self.shown.as_ref() != Some(&self.screen) {
            self.shown = Some(self.screen.clone());
            #[cfg(any(target_os = "linux", windows))]
            {
                self.shown_at = Instant::now();
            }
            (self.show)(self.screen.clone());
        }
        self.screen.maximize = false;
    }
}

/// What a job under way shows beside Play.
#[cfg(any(target_os = "linux", windows))]
fn job_stage(job: &Underway) -> Stage {
    match (job.kind, &job.started) {
        (Kind::Game, Some(started)) => {
            let mut lines = running_lines(job, started);
            let phase = if job.stopping {
                Phase::Stopping
            } else if let Some(shaders) = job.status.shaders {
                if let Some(sentence) = job.getting.compiles.sentence() {
                    lines.insert(0, sentence.to_owned());
                }
                Phase::Shaders {
                    left: shaders.left,
                    all: shaders.all,
                }
            } else if job.status.pictures {
                Phase::Playing
            } else {
                Phase::Starting
            };
            Stage::Running(Running {
                phase,
                since: job.running_since,
                lines,
            })
        }
        #[cfg(target_os = "linux")]
        (Kind::Winecfg, _) if job.open => Stage::Blocked(words::WINECFG_OPEN.to_owned()),
        // A game before it runs, and the tools, get their files ready.
        _ => Stage::Getting(job.getting.shown()),
    }
}

/// What holds while the game runs, one sentence each: what the sandbox and the sound could not
/// give it.
#[cfg(target_os = "linux")]
fn running_lines(job: &Underway, started: &Started) -> Vec<String> {
    let mut lines = Vec::new();
    if job.lost.contains(&Lost::Speakers) {
        lines.push(words::NO_SPEAKERS.to_owned());
    }
    if job.lost.contains(&Lost::Microphone) {
        lines.push(words::NO_MICROPHONE.to_owned());
    }
    if started.plain_window {
        lines.push(words::PLAIN_WINDOW.to_owned());
    }
    if started.pads_unwatched {
        lines.push(words::PADS_UNWATCHED.to_owned());
    }
    lines.extend(
        started
            .withheld
            .iter()
            .map(|switch| words::withheld(*switch)),
    );
    lines
}

/// What holds while the game runs on Windows: nothing, as no sandbox keeps anything from it and
/// larp plays its sound itself.
#[cfg(windows)]
fn running_lines(_job: &Underway, _started: &Started) -> Vec<String> {
    Vec::new()
}

/// The last part of a path, as a build is named by its folder.
#[cfg(target_os = "linux")]
fn folder_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// Both name the same build, whatever a newer launcher kept beside it.
#[cfg(target_os = "linux")]
fn same_build(one: &Proton, other: &Proton) -> bool {
    match (one, other) {
        (Proton::Tested { .. }, Proton::Tested { .. }) => true,
        (Proton::Installed { path, .. }, Proton::Installed { path: other, .. }) => path == other,
        _ => false,
    }
}

/// Sets a Wayland driver option to 1, or removes it.
fn switch_option(settings: &mut Settings, name: &str, on: bool) {
    if on {
        settings
            .wayland_driver_options
            .insert(name.to_owned(), "1".to_owned());
    } else {
        settings.wayland_driver_options.remove(name);
    }
}

/// The text of a log, or its last part where it is longer than the window holds.
fn log_end(path: &Path) -> io::Result<String> {
    state::log_tail(path, LOG_SHOWN)
}

/// The path a box was left with. A text that is still the one the box began with names the path it
/// was `held` for, which can have letters no box can show.
fn typed_path(held: Option<&Path>, typed: PathBuf) -> PathBuf {
    let is_as_shown = |held: &&Path| {
        typed.to_str() == Some(crate::ui::view::printable(&held.to_string_lossy()).as_str())
    };
    held.filter(is_as_shown)
        .map(Path::to_path_buf)
        .unwrap_or(typed)
}

fn other(which: Which) -> Which {
    match which {
        Which::Folder => Which::Exe,
        Which::Exe => Which::Folder,
    }
}

fn exe_origin(place: ExePlace) -> Origin {
    match place {
        ExePlace::InFolder | ExePlace::InSubfolder | ExePlace::InSubfolderTwoLevels => {
            Origin::FoundInside
        }
        ExePlace::BesideFolder | ExePlace::InOuterFolderTwoLevels | ExePlace::BesideOuterFolder => {
            Origin::FoundBeside
        }
        ExePlace::LooseBesideFolder | ExePlace::LooseBesideOuterFolder => Origin::FoundAbove,
    }
}

fn folder_origin(place: FolderPlace) -> Origin {
    match place {
        FolderPlace::ExeFolder | FolderPlace::InSubfolder | FolderPlace::UnpackedInSubfolder => {
            Origin::FoundInside
        }
        FolderPlace::Beside | FolderPlace::UnpackedBeside | FolderPlace::BesideAbove => {
            Origin::FoundBeside
        }
        FolderPlace::Above | FolderPlace::AboveTwoLevels => Origin::FoundAbove,
    }
}

/// 2026-12-22, a day on which no list of the tests is stale.
#[cfg(test)]
pub(crate) fn test_day() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_hours(499_416)
}

/// The person the tests' reports leave out.
#[cfg(test)]
pub(crate) fn test_person() -> Person {
    Person {
        user: "zebra".to_owned(),
        host: "stripes".to_owned(),
        home: PathBuf::from("/home/zebra"),
        folders: Vec::new(),
    }
}

#[cfg(test)]
#[path = "../../tests/unit/launcher/updates.rs"]
mod update_tests;

#[cfg(all(test, any(target_os = "linux", windows)))]
#[path = "../../tests/unit/launcher/selfupdate.rs"]
mod self_update_tests;

#[cfg(all(test, target_os = "linux"))]
#[path = "../../tests/unit/launcher/crash.rs"]
mod crash_tests;

#[cfg(all(test, target_os = "linux"))]
#[path = "../../tests/unit/launcher/history.rs"]
mod history_tests;

#[cfg(all(test, windows))]
#[path = "../../tests/unit/launcher/heap.rs"]
mod heap_tests;

#[cfg(test)]
#[cfg(target_os = "linux")]
#[path = "../../tests/unit/launcher/mods.rs"]
mod mod_tests;

#[cfg(all(test, windows))]
#[path = "../../tests/unit/launcher/mods_windows.rs"]
mod mod_windows_tests;

#[cfg(all(test, any(target_os = "linux", windows)))]
#[path = "../../tests/unit/launcher/settings_held.rs"]
mod settings_held_tests;

#[cfg(all(test, any(target_os = "linux", windows)))]
#[path = "../../tests/unit/launcher/move_in.rs"]
mod move_in_tests;

#[cfg(test)]
#[cfg(target_os = "linux")]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::engine::hardware::{Maker, SystemFacts};
    use crate::engine::state::{Profile, SourcePart};

    impl Worker {
        fn stage(&self) -> Stage {
            self.beside_play().stage
        }
    }

    /// C3-l: while the judgement of the extra folders has not answered, Play starts nothing.
    #[test]
    fn play_waits_for_the_judgement_of_the_extra_folders() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let game = root.join("game");
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join("game.exe"), b"MZ").unwrap();
        fs::write(game.join(find::CONFIG_FILE), b"<Game/>").unwrap();
        fs::create_dir_all(root.join("films")).unwrap();
        let folders = Folders {
            config: root.join("config"),
            data: root.join("data"),
        };
        let mut settings = Settings::default();
        settings.game_folder = Some(game.clone());
        settings.game_exe = Some(game.join("game.exe"));
        settings.extra_folders = vec![ExtraFolder::new(root.join("films"), false)];
        settings.save(&folders.config).unwrap();
        let parts = Parts {
            folders: Ok(folders),
            home: Some(root.to_owned()),
            portal: Portal::at("unix:path=/nonexistent/sixstar-test-bus".to_owned()),
            exe_from_folder: find::exe_from_folder,
            folder_from_exe: find::folder_from_exe,
            look: Arc::new(|_, _| None),
            check: Arc::new(|_: &Needs| unreachable!("no check in this test")),
            trial: Arc::new(|| Sandbox::Works),
            log: Arc::new(|_: &str| {}),
            prepare: |_, _, host, _, _| {
                fs::write(host.person_home.join("prepared"), b"").unwrap();
                Err(SetupError::Cancelled)
            },
            reset: |_, _, _, _, _| Err(SetupError::Cancelled),
            winecfg: |_, _, _, _, _, _| Err(SetupError::Cancelled),
            start: |_, _, _| Err(launch::StartError::AlreadyRunning),
            updates: Some(Arc::new(
                Updates::start(
                    Lists::open(&root.join("config")),
                    &root.join("config"),
                    None,
                    false,
                    |_| {},
                )
                .unwrap(),
            )),
            update_events: None,
            clock: test_day,
            download_folder: None,
            person: test_person(),
            look_up: no_look_up(),
            install_build: no_install(),
            ask_site: Arc::new(|| Some(200)),
            open_browser: Arc::new(|_| Ok(())),
        };
        let (sender, _receiver) = mpsc::channel();
        let mut worker = Worker::new(parts, Box::new(|_| {}), sender);
        worker.open_state();
        worker.report = Some(Report {
            cards: Vec::new(),
            card: None,
            wayland: None,
            memory: None,
            threads: None,
            display: None,
            system: SystemFacts::default(),
            problems: Vec::new(),
        });
        // The judgement runs on its own thread, whose answer this test never hands back.
        worker.judge_extra_folders();
        worker.judge_data_folder();
        assert_eq!(worker.stage_before_play(), Some(Stage::Checking));
        worker.event(Event::Play);
        assert!(worker.job.is_none());
        assert!(!root.join("prepared").exists());
    }

    /// W2: a click on Play kept over the read of the saves also waits for the extra folders'
    /// judgement and for the look at larp's files, which it asks for itself, and starts once all
    /// have answered.
    #[test]
    fn a_kept_click_waits_for_the_extra_folders_judgement_too() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let (folders, mut settings) = home_folders(root);
        fs::create_dir_all(root.join("films")).unwrap();
        settings.sandbox_off = false;
        settings.extra_folders = vec![ExtraFolder::new(root.join("films"), false)];
        settings.save(&folders.config).unwrap();
        let updates = Arc::new(
            Updates::start(
                Lists::open(&folders.config),
                &folders.config,
                None,
                false,
                |_| {},
            )
            .unwrap(),
        );
        let parts = parts_on(root, folders, updates);
        let (sender, receiver) = mpsc::channel();
        let mut worker = Worker::new(parts, Box::new(|_| {}), sender);
        worker.open_state();
        worker.report = Some(Report {
            cards: Vec::new(),
            card: None,
            wayland: None,
            memory: None,
            threads: None,
            display: None,
            system: SystemFacts::default(),
            problems: Vec::new(),
        });
        // The judgement runs on its own thread, whose answer this test never hands back.
        worker.judge_extra_folders();
        worker.judge_data_folder();
        assert_eq!(worker.stage_before_play(), Some(Stage::Checking));
        worker.saves.reading = true;
        worker.event(Event::Play);
        assert!(worker.job.is_none());
        assert!(worker.play_kept.is_some());

        // The saves answer first: the click waits for the extra folders' judgement.
        worker.saves.reading = false;
        worker.go_on_with_play();
        assert!(
            worker.play_kept.is_some(),
            "the click went before the extra folders were judged"
        );
        assert!(worker.job.is_none());

        // The judgement answers: the look at larp's files, which no screen started yet, is left.
        if let Some((_, verdicts)) = worker.extra_judged.as_mut() {
            *verdicts = Some(vec![None]);
        }
        worker.go_on_with_play();
        assert!(
            worker.job.is_none(),
            "Play started before the look at larp's files"
        );

        // It answers too: the game starts once.
        let (number, key, opened) = loop {
            if let Message::ChangesChecked(number, key, opened) =
                receiver.recv_timeout(Duration::from_secs(30)).unwrap()
            {
                break (number, key, opened);
            }
        };
        worker.changes_checked(number, &key, opened);
        worker.go_on_with_play();
        assert!(worker.play_kept.is_none());
        assert!(worker.job.is_some(), "Play did not start once all answered");
    }

    #[test]
    fn log_longer_than_what_is_shown_keeps_its_end() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("sixstar-run-000001.log");
        let shown = usize::try_from(LOG_SHOWN).unwrap();
        // The part cut off ends in the middle of a line, which goes; the lines after it stay.
        let mut lines = vec![b'x'; shown + 3];
        lines.extend(b"\nlast\n");
        std::fs::write(&path, &lines).unwrap();
        assert_eq!(log_end(&path).unwrap(), "last\n");

        // One line longer than what is shown, ending in its line end: its end stays.
        let mut line = vec![b'x'; shown + 3];
        line.push(b'\n');
        std::fs::write(&path, &line).unwrap();
        let end = log_end(&path).unwrap();
        assert!(
            end.as_bytes() == &line[4..],
            "{} bytes kept of {shown}",
            end.len()
        );

        // One line longer than what is shown, without a line end: its end stays too.
        line.pop();
        std::fs::write(&path, &line).unwrap();
        let end = log_end(&path).unwrap();
        assert!(
            end.as_bytes() == &line[3..],
            "{} bytes kept of {shown}",
            end.len()
        );

        // Cut right after a line end: no line is cut, so every line shown stays.
        let mut lines = b"cut\n".to_vec();
        lines.extend(vec![b'y'; shown - 4]);
        lines.extend(b"\nok\n");
        std::fs::write(&path, &lines).unwrap();
        let end = log_end(&path).unwrap();
        assert!(
            end.as_bytes() == &lines[4..],
            "{} bytes kept of {shown}",
            end.len()
        );
    }

    /// C3-a, G0 and G0-eta: the minutes left follow the rate seen once enough of it is there.
    #[test]
    fn the_minutes_left_follow_the_rate_seen() {
        assert_eq!(time_left(1_000_000, 0, Duration::from_secs(5)), None);
        assert_eq!(
            time_left(1_000_000, 500_000, Duration::from_millis(1999)),
            None
        );
        assert_eq!(
            time_left(1_000_000, 500_000, Duration::from_secs(2)),
            Some(Duration::from_secs(2))
        );
        assert_eq!(
            time_left(1_000_000, 1_000_000, Duration::from_secs(2)),
            Some(Duration::from_secs(0))
        );
        assert_eq!(
            time_left(60_000_000, 1_000_000, Duration::from_secs(10)),
            Some(Duration::from_secs(590))
        );

        let mut gotten = Gotten {
            compiles: Compiles::First,
            ..Gotten::default()
        };
        assert_eq!(gotten.shown().left, None);
        gotten.take(setup::Event::Plan(vec![setup::Planned {
            part: setup::Part::Larp,
            version: "v1.3.1".to_owned(),
            is_here: false,
            download: 1_000_000,
            size: 1_000_000,
        }]));
        let in_minutes = |minutes| {
            let left = Duration::from_mins(minutes);
            Some(words::time_to_game((minutes > 0).then_some(left)))
        };
        assert_eq!(gotten.shown().left, in_minutes(0));
        gotten.received.push((setup::Part::Larp, 500_000));
        let since = Instant::now().checked_sub(Duration::from_secs(2)).unwrap();
        gotten.since = Some((since, 0));
        assert_eq!(gotten.shown().left, in_minutes(1));
        // Bytes that were there from an earlier try took none of that time: 1,000 bytes in 2 s
        // leave more than 16 minutes.
        gotten.since = Some((since, 499_000));
        assert_eq!(gotten.shown().left, in_minutes(17));
    }

    /// The bar over several downloads runs to its end once: it stands under it while a part is
    /// left, whatever that part does, and a download that starts over takes nothing back.
    #[test]
    fn the_whole_work_is_one_share_that_only_grows() {
        use fetch::Step::{Checking, Downloading, Unpacking, Waiting};
        const LARP: setup::Part = setup::Part::Larp;
        const SDL: setup::Part = setup::Part::ControllerSupport;
        const COMPILER: setup::Part = setup::Part::ShaderCompiler;
        let planned = |part, download: u64| setup::Planned {
            part,
            version: String::new(),
            is_here: download == 0,
            download,
            size: download,
        };
        let fetching = |part, step, done, total| setup::Event::Fetching {
            part,
            progress: fetch::Progress { step, done, total },
        };
        let mut gotten = Gotten::default();
        let mut last = 0;
        let events = [
            setup::Event::Plan(vec![
                planned(LARP, 1000),
                planned(SDL, 10_000),
                planned(COMPILER, 0),
            ]),
            fetching(LARP, Downloading, 500, 1000),
            fetching(LARP, Downloading, 1000, 1000),
            fetching(LARP, Checking, 1000, 1000),
            fetching(LARP, Unpacking, 3000, 3000),
            fetching(SDL, Downloading, 6000, 10_000),
            fetching(SDL, Waiting, 6000, 10_000),
            fetching(SDL, Downloading, 0, 10_000),
            fetching(SDL, Downloading, 10_000, 10_000),
            fetching(SDL, Unpacking, 20_000, 20_000),
            setup::Event::Done { part: LARP },
            setup::Event::Done { part: SDL },
        ];
        for event in events {
            let what = format!("{event:?}");
            gotten.take(event);
            let share = gotten.shown().share;
            assert!(share >= last, "{what}: {share} after {last}");
            assert!(share < Getting::ALL_DONE, "{what}: {share}");
            last = share;
        }
        // The large download is most of it.
        assert!(last > 950, "{last}");
        gotten.take(setup::Event::Done { part: COMPILER });
        assert_eq!(gotten.shown().share, Getting::ALL_DONE);
    }

    /// C3-c: the preset's facts come from the report's card and memory, the display and threads.
    #[test]
    fn the_preset_is_picked_for_the_report_and_the_display() {
        let report = Report {
            cards: Vec::new(),
            card: None,
            wayland: None,
            memory: Some(8 << 30),
            threads: None,
            display: None,
            system: SystemFacts::default(),
            problems: Vec::new(),
        };
        let display = Size {
            width: 1000,
            height: 680,
        };
        let computer = super::play::preset_computer(Some(&report), Some(display), Some(12));
        assert_eq!(computer.ram, Some(8 << 30));
        assert_eq!(computer.threads, Some(12));
        assert_eq!(computer.display, Some(display));
        assert!(computer.card.is_none());
        assert_eq!(
            super::play::preset_computer(None, None, None),
            crate::engine::preset::Computer::default()
        );
        let card = Card {
            name: "A card".to_owned(),
            maker: Maker::Nvidia,
            kind: hardware::Kind::Own,
            video_memory: 16 << 30,
            driver: hardware::Driver {
                id: hardware::DriverId::Other,
                name: "a driver".to_owned(),
                version: "1".to_owned(),
                number: [1, 0, 0],
            },
            missing: Vec::new(),
            full_ray_tracing: true,
            uuid: None,
        };
        let with_card = Report {
            cards: vec![card.clone()],
            card: Some(card),
            wayland: None,
            memory: None,
            threads: None,
            display: None,
            system: SystemFacts::default(),
            problems: Vec::new(),
        };
        assert_eq!(
            super::play::preset_computer(Some(&with_card), None, None).card,
            Some(crate::engine::preset::Card {
                name: "A card".to_owned(),
                maker: Some(CardMaker::Nvidia),
                video_memory: Some(16 << 30),
            })
        );
    }

    /// What the box under the preset says of a card with `found` MiB where `needed` MiB are needed.
    fn low_memory(found: u64, needed: u32) -> String {
        words::low_memory(&crate::engine::preset::Short {
            card: "AMD Radeon RX 6600".to_owned(),
            found: found << 20,
            output: Size {
                width: 1920,
                height: 1080,
            },
            needed,
        })
    }

    fn amd(mebibytes: u64) -> Card {
        Card {
            name: "AMD Radeon RX 6600".to_owned(),
            maker: Maker::Amd,
            kind: hardware::Kind::Own,
            video_memory: mebibytes << 20,
            driver: hardware::Driver {
                id: hardware::DriverId::Radv,
                name: "radv".to_owned(),
                version: "Mesa 26.3.1".to_owned(),
                number: [26, 3, 1],
            },
            missing: Vec::new(),
            full_ray_tracing: true,
            uuid: None,
        }
    }

    /// Rest-memory: a card with less video memory than the chosen preset needs is warned in the
    /// box under the preset alone, one MiB below the need and not at it, for a preset the person
    /// chose and for one the launcher picked; Play stays enabled and no sentence stands beside it.
    /// A card below the game's own floor keeps its sentence beside Play.
    #[test]
    fn a_short_card_is_warned_under_the_preset_and_the_floor_beside_play() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let (folders, mut settings) = home_folders(root);
        settings.daily_update_check = false;
        let updates = open_updates(&folders, &settings, |_| {}).unwrap();
        let mut worker = Worker::new(
            parts_on(root, folders, updates),
            Box::new(|_| {}),
            mpsc::channel().0,
        );
        worker.open_state();
        worker.display = Some(Size {
            width: 1920,
            height: 1080,
        });
        let report = |mebibytes: u64| Report {
            cards: vec![amd(mebibytes)],
            card: Some(amd(mebibytes)),
            wayland: None,
            memory: None,
            threads: None,
            display: None,
            system: SystemFacts::default(),
            problems: Vec::new(),
        };
        // The person chose Low, which needs 4885 MiB at 1080p.
        worker.more.profile = Profile::named("low".to_owned());
        worker.report = Some(report(4884));
        assert_eq!(worker.stage(), Stage::Ready, "no sentence beside Play");
        assert_eq!(worker.stage_before_play(), None, "Play stays enabled");
        assert_eq!(worker.picture_shown().short, Some(low_memory(4884, 4885)));
        worker.report = Some(report(4885));
        assert_eq!(worker.picture_shown().short, None);
        assert_eq!(worker.stage(), Stage::Ready);
        // The launcher picked: a 4 GB card gets Very Low, which needs 4701 MiB at 720p.
        worker.more.profile = Settings::default().profile;
        worker.report = Some(report(4096));
        assert_eq!(worker.stage(), Stage::Ready, "no sentence beside Play");
        assert_eq!(worker.stage_before_play(), None, "Play stays enabled");
        assert_eq!(worker.picture_shown().short, Some(low_memory(4096, 4701)));
        worker.report = Some(report(4700));
        assert!(worker.picture_shown().short.is_some());
        worker.report = Some(report(4701));
        assert_eq!(worker.picture_shown().short, None);
        assert_eq!(worker.stage(), Stage::Ready);
        // A card whose memory the check could not read says nothing, also as last known.
        worker.report = Some(report(0));
        assert_eq!(worker.picture_shown().short, None);
        worker.report = Some(Report {
            card: None,
            ..report(0)
        });
        worker.known_card = Some(amd(4096));
        assert_eq!(worker.picture_shown().short, Some(low_memory(4096, 4701)));
        assert_eq!(worker.stage(), Stage::Ready);

        // A card below the game's own floor keeps its sentence beside Play, which it stops.
        let floor = Problem::TooLittleVideoMemory {
            card: "AMD Radeon RX 6600".to_owned(),
            found: 3 << 30,
            needed: 4 << 30,
        };
        worker.report = Some(Report {
            problems: vec![floor],
            ..report(3072)
        });
        assert_eq!(
            worker.stage(),
            Stage::Blocked(
                "Your AMD Radeon RX 6600 has 3.0\u{a0}GB of video memory, but the game needs \
                 4.0\u{a0}GB. No setting gets around this."
                    .to_owned()
            )
        );
        assert!(worker.stage_before_play().is_some());
    }

    /// The box under the preset follows the preset's need at the size the game gets alone:
    /// larp's one recommendation, which the check reports for a card under 7 GiB, warns no card
    /// at or above the need, for a preset the launcher picked or the person chose, and no
    /// shortage sentence stands beside Play.
    #[test]
    fn the_box_under_the_preset_follows_the_presets_need_alone() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let (folders, mut settings) = home_folders(root);
        settings.daily_update_check = false;
        let updates = open_updates(&folders, &settings, |_| {}).unwrap();
        let mut worker = Worker::new(
            parts_on(root, folders, updates),
            Box::new(|_| {}),
            mpsc::channel().0,
        );
        worker.open_state();
        worker.display = Some(Size {
            width: 1920,
            height: 1080,
        });
        // A 6 GB card, with the advice the check gives it.
        let larp = Problem::LowVideoMemory {
            card: "AMD Radeon RX 6600".to_owned(),
            found: 6144 << 20,
            recommended: 8 << 30,
        };
        let report = |problems: Vec<Problem>| Report {
            cards: vec![amd(6144)],
            card: Some(amd(6144)),
            wayland: None,
            memory: None,
            threads: None,
            display: None,
            system: SystemFacts::default(),
            problems,
        };
        // The launcher picks Low for 6 GB, which needs 4885 MiB at 1080p.
        worker.report = Some(report(vec![larp.clone()]));
        assert_eq!(worker.stage(), Stage::Ready);
        assert_eq!(worker.picture_shown().short, None);
        // The person chose Low.
        worker.more.profile = Profile::named("low".to_owned());
        assert_eq!(worker.stage(), Stage::Ready);
        assert_eq!(worker.picture_shown().short, None);
        let little_memory = Problem::LowMemory {
            found: 15 << 30,
            tight: 16 << 30,
        };
        worker.report = Some(report(vec![larp.clone(), little_memory]));
        assert_eq!(
            worker.stage(),
            Stage::Advised(
                "This computer has 15.0\u{a0}GB of RAM. The game runs smoother with more than \
                 16.0\u{a0}GB. Close other programs before playing."
                    .to_owned()
            )
        );
        assert_eq!(worker.picture_shown().short, None);
        // The person chose Very High, which needs 7006 MiB at 1080p: the box warns while Play
        // stays ready.
        worker.more.profile = Profile::named("very-high".to_owned());
        worker.report = Some(report(vec![larp]));
        assert_eq!(worker.stage(), Stage::Ready);
        assert_eq!(worker.picture_shown().short, Some(low_memory(6144, 7006)));
    }

    /// The check's largest display and online threads count wherever it reported them; the
    /// window's display and threads count only for each fact the report lacks. The warning and
    /// Play use the same computer `--play` and `print-start` build from the report.
    #[test]
    fn the_checks_display_and_threads_count_over_the_windows_fallback() {
        let four_k = Size {
            width: 3840,
            height: 2160,
        };
        let window_display = Size {
            width: 1920,
            height: 1080,
        };
        let full = Report {
            cards: vec![amd(24_576)],
            card: Some(amd(24_576)),
            wayland: None,
            memory: Some(64 << 30),
            threads: Some(24),
            display: Some(four_k),
            system: SystemFacts::default(),
            problems: Vec::new(),
        };
        let computer = play::preset_computer(Some(&full), Some(window_display), Some(12));
        assert_eq!(computer, preset::Computer::of(&full));
        assert_eq!(computer.display, Some(four_k));
        assert_eq!(computer.threads, Some(24));
        let no_display = Report {
            display: None,
            ..full.clone()
        };
        let fallback_display =
            play::preset_computer(Some(&no_display), Some(window_display), Some(12));
        assert_eq!(
            (fallback_display.display, fallback_display.threads),
            (Some(window_display), Some(24))
        );
        let no_threads = Report {
            threads: None,
            ..full
        };
        let fallback_threads =
            play::preset_computer(Some(&no_threads), Some(window_display), Some(12));
        assert_eq!(
            (fallback_threads.display, fallback_threads.threads),
            (Some(four_k), Some(12))
        );
        let bare = play::preset_computer(None, Some(window_display), Some(12));
        assert_eq!(
            (bare.display, bare.threads),
            (Some(window_display), Some(12))
        );

        // Very High with the reported 4K display and 24 threads: 24576 MiB keeps automatic 4K,
        // while 8192 MiB selects 1440p without a shortage. The box under the preset follows the
        // launch's effective output: automatic 1440p on a smaller card, or an explicit 4K
        // override.
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let (folders, mut settings) = home_folders(root);
        settings.daily_update_check = false;
        let updates = open_updates(&folders, &settings, |_| {}).unwrap();
        let mut worker = Worker::new(
            parts_on(root, folders, Arc::clone(&updates)),
            Box::new(|_| {}),
            mpsc::channel().0,
        );
        worker.open_state();
        worker.display = Some(window_display);
        worker.more.profile = Profile::named("very-high".to_owned());
        let report = |shown: u64, display: Option<Size>| Report {
            cards: vec![amd(shown)],
            card: Some(amd(shown)),
            wayland: None,
            memory: None,
            threads: Some(24),
            display,
            system: SystemFacts::default(),
            problems: Vec::new(),
        };
        worker.report = Some(report(24_576, Some(four_k)));
        assert_eq!(worker.stage(), Stage::Ready, "automatic 4K at 24 GB");
        assert_eq!(worker.picture_shown().short, None);
        worker.report = Some(report(8192, Some(four_k)));
        assert_eq!(worker.stage(), Stage::Ready, "automatic 1440p at 8 GB");
        assert_eq!(worker.picture_shown().short, None);
        worker.report = Some(report(7519, Some(four_k)));
        assert_eq!(worker.stage(), Stage::Ready, "at the 1440p need");
        assert_eq!(worker.picture_shown().short, None);
        worker.report = Some(report(7518, Some(four_k)));
        assert_eq!(worker.stage(), Stage::Ready, "one MiB below the 1440p need");
        assert_eq!(
            worker.picture_shown().short,
            Some(low_memory(7518, 7519)),
            "one MiB below the 1440p need"
        );
        worker.more.profile_switches = std::collections::BTreeMap::from([(
            "LARP_RESOLUTION".to_owned(),
            "3840x2160".to_owned(),
        )]);
        worker.report = Some(report(8594, Some(four_k)));
        assert_eq!(worker.stage(), Stage::Ready, "at the explicit 4K need");
        assert_eq!(worker.picture_shown().short, None);
        worker.report = Some(report(8593, Some(four_k)));
        assert_eq!(
            worker.stage(),
            Stage::Ready,
            "one MiB below the explicit 4K need"
        );
        assert_eq!(
            worker.picture_shown().short,
            Some(low_memory(8593, 8594)),
            "one MiB below the explicit 4K need"
        );
        worker.more.profile_switches.clear();
        worker.report = Some(report(8192, None));
        assert_eq!(worker.stage(), Stage::Ready, "the window's 1080p fallback");
        assert_eq!(worker.picture_shown().short, None);
        let mut very_high = Settings::default();
        very_high.profile = Profile::named("very-high".to_owned());
        let (id, resolution) = updates.with_lists(|lists| {
            let (chosen, launch) = preset::for_start(Some(lists.current()), &computer, &very_high);
            let id = match chosen.expect("a preset") {
                preset::Chosen::Listed(picked) => picked.preset.id.clone(),
                preset::Chosen::Own(picked) => picked.preset.name.clone(),
            };
            (id, launch.value("LARP_RESOLUTION").map(str::to_owned))
        });
        assert_eq!(id, "very-high");
        assert_eq!(resolution.as_deref(), Some("3840x2160"));
    }

    /// The box's warning follows the launch's last resolution writer in the start's order: the
    /// preset's automatic choice, then profile changes, Wayland driver options and extra variables,
    /// each valid value overriding the one before; an invalid value is left out. Very High needs
    /// 7006 MiB at 1080p, 7519 MiB at 1440p and 8594 MiB at 4K.
    #[test]
    fn the_shortage_warning_follows_the_launchs_last_resolution_writer() {
        let four_k = Size {
            width: 3840,
            height: 2160,
        };
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let (folders, mut settings) = home_folders(root);
        settings.daily_update_check = false;
        settings.save(&folders.config).unwrap();
        let updates = open_updates(&folders, &settings, |_| {}).unwrap();
        let mut worker = Worker::new(
            parts_on(root, folders, Arc::clone(&updates)),
            Box::new(|_| {}),
            mpsc::channel().0,
        );
        worker.open_state();
        worker.display = Some(Size {
            width: 1920,
            height: 1080,
        });
        worker.more.profile = Profile::named("very-high".to_owned());
        let short_1440: &str = &low_memory(7518, 7519);
        let short_4k: &str = &low_memory(8593, 8594);
        let report = |shown: u64| Report {
            cards: vec![amd(shown)],
            card: Some(amd(shown)),
            wayland: None,
            memory: None,
            threads: Some(24),
            display: Some(four_k),
            system: SystemFacts::default(),
            problems: Vec::new(),
        };
        let resolution = |value: &str| {
            std::collections::BTreeMap::from([("LARP_RESOLUTION".to_owned(), value.to_owned())])
        };
        let clear = |worker: &mut Worker| {
            worker.more.profile_switches.clear();
            worker.more.wayland_driver_options.clear();
            worker.more.extra_variables.clear();
        };
        let warns = |worker: &Worker, expected: Option<&str>, what: &str| {
            assert_eq!(
                worker.stage(),
                Stage::Ready,
                "{what}: no sentence beside Play"
            );
            assert_eq!(worker.picture_shown().short.as_deref(), expected, "{what}");
        };

        clear(&mut worker);
        worker.report = Some(report(24_576));
        warns(&worker, None, "automatic 4K at 24 GB");
        worker.report = Some(report(8192));
        warns(&worker, None, "automatic 1440p at 8 GB");
        worker.report = Some(report(7519));
        warns(&worker, None, "at the automatic 1440p need");
        worker.report = Some(report(7518));
        warns(
            &worker,
            Some(short_1440),
            "one MiB below the automatic 1440p need",
        );

        clear(&mut worker);
        worker.more.profile_switches = resolution("3840x2160");
        worker.report = Some(report(8594));
        warns(&worker, None, "at the profile 4K need");
        worker.report = Some(report(8593));
        warns(&worker, Some(short_4k), "one MiB below the profile 4K need");
        worker.more.profile_switches = resolution("1920x1080");
        worker.report = Some(report(7518));
        warns(&worker, None, "a profile 1080p override is enough at 7518");

        clear(&mut worker);
        worker.more.wayland_driver_options = resolution("3840x2160");
        worker.report = Some(report(8593));
        warns(
            &worker,
            Some(short_4k),
            "a Wayland driver option of 4K warns at 8593",
        );
        worker.report = Some(report(8594));
        warns(
            &worker,
            None,
            "a Wayland driver option of 4K is silent at 8594",
        );
        worker.more.wayland_driver_options = resolution("1920x1080");
        worker.report = Some(report(7518));
        warns(
            &worker,
            None,
            "a Wayland driver option of 1080p is enough at 7518",
        );

        clear(&mut worker);
        worker.more.extra_variables = resolution("3840x2160");
        worker.report = Some(report(8593));
        warns(
            &worker,
            Some(short_4k),
            "an extra variable of 4K warns at 8593",
        );
        worker.report = Some(report(8594));
        warns(&worker, None, "an extra variable of 4K is silent at 8594");
        worker.more.extra_variables = resolution("1920x1080");
        worker.report = Some(report(7518));
        warns(
            &worker,
            None,
            "an extra variable of 1080p is enough at 7518",
        );

        clear(&mut worker);
        worker.more.wayland_driver_options = resolution("3840x2160");
        worker.more.extra_variables = resolution("1920x1080");
        worker.report = Some(report(7518));
        warns(
            &worker,
            None,
            "an extra variable of 1080p follows a Wayland driver option of 4K",
        );
        worker.report = Some(report(8593));
        warns(
            &worker,
            None,
            "the extra variable's 1080p is enough at 8593 too",
        );

        clear(&mut worker);
        worker.more.wayland_driver_options = resolution("1920x1080");
        worker.more.extra_variables = resolution("3840x2160");
        worker.report = Some(report(8593));
        warns(
            &worker,
            Some(short_4k),
            "an extra variable of 4K follows a Wayland driver option of 1080p",
        );
        worker.report = Some(report(8594));
        warns(&worker, None, "the extra variable's 4K is silent at 8594");

        clear(&mut worker);
        worker.more.profile_switches = resolution("3840x2160");
        worker.more.extra_variables = resolution("1920x1080");
        worker.report = Some(report(7518));
        warns(
            &worker,
            None,
            "an extra variable of 1080p follows a profile switch of 4K",
        );

        clear(&mut worker);
        worker.more.profile_switches = resolution("1920x1080");
        worker.more.extra_variables = resolution("3840x2160");
        worker.report = Some(report(8593));
        warns(
            &worker,
            Some(short_4k),
            "an extra variable of 4K follows a profile switch of 1080p",
        );

        clear(&mut worker);
        worker.more.extra_variables = resolution("2560x1440");
        worker.report = Some(report(7518));
        warns(
            &worker,
            Some(short_1440),
            "an override at the automatic 1440p warns at 7518",
        );
        worker.report = Some(report(7519));
        warns(
            &worker,
            None,
            "an override at the automatic 1440p is silent at 7519",
        );

        clear(&mut worker);
        worker.more.profile_switches = resolution("1x1");
        worker.report = Some(report(7518));
        warns(
            &worker,
            Some(short_1440),
            "an invalid profile switch leaves the automatic 1440p",
        );
        worker.more.profile_switches.clear();
        worker.more.wayland_driver_options = resolution("1x1");
        warns(
            &worker,
            Some(short_1440),
            "an invalid Wayland driver option leaves the automatic 1440p",
        );
        worker.more.wayland_driver_options.clear();
        worker.more.extra_variables = resolution("1x1");
        warns(
            &worker,
            Some(short_1440),
            "an invalid extra variable leaves the automatic 1440p",
        );

        clear(&mut worker);
        worker.more.extra_variables = resolution("3840x2160");
        worker.report = Some(Report {
            cards: Vec::new(),
            card: None,
            ..report(0)
        });
        warns(
            &worker,
            None,
            "an unknown card's memory warns nothing, also with an override",
        );
        worker.report = Some(report(8192));
        worker.more.extra_variables = resolution("3440x1440");
        warns(
            &worker,
            None,
            "a size the preset names no need for warns nothing",
        );
    }

    pub(super) fn home_folders(root: &Path) -> (Folders, Settings) {
        let folders = Folders {
            config: root.join("config"),
            data: root.join("data"),
        };
        let game = root.join("game");
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join("game.exe"), b"MZ").unwrap();
        fs::write(game.join(find::CONFIG_FILE), b"<Game/>").unwrap();
        let mut settings = Settings::default();
        settings.game_folder = Some(game.clone());
        settings.game_exe = Some(game.join("game.exe"));
        settings.sandbox_off = true;
        settings.save(&folders.config).unwrap();
        (folders, settings)
    }

    const PERSONAL_LARP: [&str; 2] = [
        "https://larp-one.example/larp.zip",
        "https://larp-two.example/larp.zip",
    ];
    const PERSONAL_SDL3: [&str; 2] = [
        "https://sdl-one.example/sdl.zip",
        "https://sdl-two.example/sdl.zip",
    ];
    const PERSONAL_HOSTS: [&str; 2] = [
        "https://host-one.example/list/",
        "https://host-two.example/list/",
    ];

    fn supplied_card() -> Card {
        Card {
            name: "A graphics card".to_owned(),
            maker: Maker::Nvidia,
            kind: hardware::Kind::Own,
            video_memory: 16 << 30,
            driver: hardware::Driver {
                id: hardware::DriverId::Other,
                name: "a driver".to_owned(),
                version: "1".to_owned(),
                number: [1, 0, 0],
            },
            missing: Vec::new(),
            full_ray_tracing: true,
            uuid: None,
        }
    }

    fn supplied_report(card: Card) -> Report {
        Report {
            cards: vec![card.clone()],
            card: Some(card),
            wayland: None,
            memory: Some(64 << 30),
            threads: Some(24),
            display: None,
            system: SystemFacts::default(),
            problems: Vec::new(),
        }
    }

    /// The system check's next answer. A check that names another card maker also has the builds
    /// looked for, whose answer is passed over.
    fn next_check(
        receiver: &mpsc::Receiver<Message>,
        what: &str,
    ) -> (Report, Option<Vec<Download>>) {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            match receiver.recv_timeout(left).expect(what) {
                Message::Checked(report, downloads) => return (report, downloads),
                Message::BuildsSeen(..) => {}
                _ => panic!("{what}: a message this test does not feed"),
            }
        }
    }

    fn save_answer(receiver: &mpsc::Receiver<Message>) -> (u64, saves::Answer) {
        loop {
            if let Message::Saves(number, result) =
                receiver.recv_timeout(Duration::from_secs(10)).unwrap()
            {
                return (number, *result);
            }
        }
    }

    /// The built-in list's downloads and unpacked bytes for an empty data folder, as
    /// `tests/launcher/play.rs` counts them.
    const SPACE_FOR_THE_FIRST_START: u64 = 919_963_378 + 5 * 910_467_743 + 4_753_904;

    #[test]
    fn window_check_plans_the_persons_larp_and_sdl3_in_order_without_downloading() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let (folders, mut settings) = home_folders(root);
        settings.daily_update_check = false;
        for address in PERSONAL_LARP {
            settings
                .sources
                .add_address(SourcePart::Larp, address)
                .unwrap();
        }
        for address in PERSONAL_SDL3 {
            settings
                .sources
                .add_address(SourcePart::Sdl3, address)
                .unwrap();
        }
        for host in PERSONAL_HOSTS {
            settings.sources.add_host(host).unwrap();
        }
        settings.save(&folders.config).unwrap();
        let updates = open_updates(&folders, &settings, |_| {}).unwrap();
        let list = Lists::open(&folders.config).current().clone();
        let larp = Larp::for_card(&list.larp, System::Linux, Some(CardMaker::Nvidia))
            .expect("a Linux larp")
            .file
            .clone();
        let sdl3 = list.sdl3.files.first().expect("an sdl3").clone();
        let mut expected_hosts: Vec<String> = PERSONAL_HOSTS
            .iter()
            .map(|host| (*host).to_owned())
            .collect();
        expected_hosts.extend(list.hosts.iter().cloned());
        let started = updates.start_inputs();
        assert!(!started.daily);
        assert_eq!(started.hosts, expected_hosts);

        let card = supplied_card();
        let report = supplied_report(card.clone());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let mut parts = parts_on(root, folders.clone(), Arc::clone(&updates));
        let check_asked = Arc::clone(&asked);
        parts.check = Arc::new(move |needs: &Needs| {
            check_asked.lock().unwrap().push(needs.clone());
            report.clone()
        });
        let (sender, receiver) = mpsc::channel();
        let mut worker = Worker::new(parts, Box::new(|_| {}), sender);
        worker.open_state();
        worker.known_card = Some(card);
        let data_folder = worker.data_folder().expect("the data folder");
        let mut expected_larp: Vec<String> = PERSONAL_LARP
            .iter()
            .map(|address| (*address).to_owned())
            .collect();
        expected_larp.extend(larp.addresses.iter().cloned());
        let mut expected_sdl3: Vec<String> = PERSONAL_SDL3
            .iter()
            .map(|address| (*address).to_owned())
            .collect();
        expected_sdl3.extend(sdl3.addresses.iter().cloned());

        worker.start_check();
        let (report, Some(downloads)) = next_check(&receiver, "the check's answer") else {
            panic!("the check reported no downloads")
        };
        let first_parts: Vec<(setup::Part, u64, u64)> = downloads
            .iter()
            .map(|download| (download.part, download.size, download.have))
            .collect();
        worker.checked(report, Some(downloads));
        let first = super::probe::take(&data_folder);
        assert_eq!(first.len(), 1);
        let space_files = first[0].space.as_ref().expect("the disk-space files");
        let planned_files = first[0].downloads.as_ref().expect("the download files");
        for files in [space_files, planned_files] {
            assert_eq!(files.larp.addresses, expected_larp);
            assert_eq!(files.sdl3.addresses, expected_sdl3);
            assert_eq!(files.larp.size, larp.size);
            assert_eq!(files.sdl3.size, sdl3.size);
        }
        let asked_now = asked.lock().unwrap().clone();
        assert_eq!(asked_now.len(), 1);
        assert_eq!(asked_now[0].sandbox, Sandbox::Off);
        assert_eq!(asked_now[0].data_folder, data_folder);
        assert_eq!(asked_now[0].to_download, SPACE_FOR_THE_FIRST_START);
        assert_eq!(
            asked_now[0].to_download,
            setup::space_needed(&data_folder, space_files)
        );
        assert!(
            first_parts.contains(&(setup::Part::Larp, larp.size, 0)),
            "{first_parts:?}"
        );
        assert!(
            first_parts.contains(&(setup::Part::ControllerSupport, sdl3.size, 0)),
            "{first_parts:?}"
        );
        assert!(!folders.data.exists() || fs::read_dir(&folders.data).unwrap().next().is_none());

        worker.more.sources.clear();
        worker.save();
        assert_eq!(
            Settings::load(&folders.config).settings.sources.hosts(),
            &[] as &[String]
        );
        let started = updates.start_inputs();
        assert!(!started.daily);
        assert_eq!(started.hosts, list.hosts);
        worker.start_check();
        let (report, Some(downloads)) = next_check(&receiver, "the cleared check's answer") else {
            panic!("the cleared check reported no downloads")
        };
        let cleared_parts: Vec<(setup::Part, u64, u64)> = downloads
            .iter()
            .map(|download| (download.part, download.size, download.have))
            .collect();
        worker.checked(report, Some(downloads));
        let cleared = super::probe::take(&data_folder);
        assert_eq!(cleared.len(), 1);
        let cleared_space = cleared[0]
            .space
            .as_ref()
            .expect("the cleared disk-space files");
        let cleared_planned = cleared[0]
            .downloads
            .as_ref()
            .expect("the cleared download files");
        for files in [cleared_space, cleared_planned] {
            assert_eq!(files.larp.addresses, larp.addresses);
            assert_eq!(files.sdl3.addresses, sdl3.addresses);
            assert_eq!(files.larp.size, larp.size);
            assert_eq!(files.sdl3.size, sdl3.size);
        }
        assert_ne!(cleared_space.larp.addresses, expected_larp);
        assert_ne!(cleared_space.sdl3.addresses, expected_sdl3);
        assert_ne!(cleared_planned.larp.addresses, expected_larp);
        assert_ne!(cleared_planned.sdl3.addresses, expected_sdl3);
        let asked_after = asked.lock().unwrap().clone();
        assert_eq!(asked_after.len(), 2);
        assert_eq!(asked_after[1].data_folder, data_folder);
        assert_eq!(asked_after[1].to_download, asked_after[0].to_download);
        assert_eq!(asked_after[1].to_download, SPACE_FOR_THE_FIRST_START);
        assert_eq!(cleared_parts, first_parts);
        assert!(!folders.data.exists() || fs::read_dir(&folders.data).unwrap().next().is_none());
    }

    #[test]
    fn a_held_window_update_worker_gets_the_persons_hosts_in_order() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let (folders, mut settings) = home_folders(root);
        settings.daily_update_check = false;
        for host in PERSONAL_HOSTS {
            settings.sources.add_host(host).unwrap();
        }
        settings.save(&folders.config).unwrap();
        let lock = held_lock(root);
        let updates = open_updates(&folders, &settings, |_| {}).unwrap();
        assert!(updates.is_held());
        let list = Lists::open(&folders.config).current().clone();
        let mut expected: Vec<String> = PERSONAL_HOSTS
            .iter()
            .map(|host| (*host).to_owned())
            .collect();
        expected.extend(list.hosts.iter().cloned());
        let started = updates.start_inputs();
        assert!(!started.daily);
        assert_eq!(started.hosts, expected);
        drop(updates);
        drop(lock);
    }

    fn save_worker(root: &Path) -> (Worker, mpsc::Receiver<Message>, Folders) {
        let (folders, mut settings) = home_folders(root);
        settings.daily_update_check = false;
        settings.save(&folders.config).unwrap();
        for (title, value) in [("00000000", "first"), ("0000002A", "second")] {
            let saves = folders.data.join("game/data").join(title).join("saves");
            fs::create_dir_all(&saves).unwrap();
            fs::write(saves.join("slot"), value).unwrap();
        }
        let updates = open_updates(&folders, &settings, |_| {}).unwrap();
        let (sender, receiver) = mpsc::channel();
        let mut worker = Worker::new(
            parts_on(root, folders.clone(), updates),
            Box::new(|_| {}),
            sender,
        );
        worker.open_state();
        worker.open(Page::Saves);
        worker.show();
        apply_save_answer(&mut worker, &receiver);
        assert_eq!(worker.screen.saves.state, crate::ui::SaveState::Ready);
        (worker, receiver, folders)
    }

    /// A size the window reports as it closes is written with the settings; another save in
    /// between keeps it, a close without a size keeps what was kept, and a window without the
    /// claim writes nothing.
    #[test]
    fn the_closed_windows_size_is_kept_with_the_settings() {
        let folder = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        let (folders, mut settings) = home_folders(&root);
        settings.window_size = Some([1300, 900]);
        settings.daily_update_check = false;
        settings.save(&folders.config).unwrap();
        let updates = open_updates(&folders, &settings, |_| {}).unwrap();
        let (sender, _receiver) = mpsc::channel();
        let mut worker = Worker::new(
            parts_on(&root, folders.clone(), updates),
            Box::new(|_| {}),
            sender,
        );
        worker.open_state();
        assert!(worker.state.is_some());
        assert_eq!(worker.more_shown().window.kept_size, Some([1300, 900]));
        worker.more.daily_update_check = true;
        worker.changed(Spot::DailyCheck);
        let kept = Settings::load(&folders.config).settings;
        assert_eq!(kept.window_size, Some([1300, 900]));
        assert!(kept.daily_update_check);

        worker.keep_window_size([1040, 720]);
        let kept = Settings::load(&folders.config).settings;
        assert_eq!(kept.window_size, Some([1040, 720]));
        assert!(kept.daily_update_check);

        let updates = open_updates(&folders, &kept, |_| {}).unwrap();
        let (sender, _receiver) = mpsc::channel();
        let mut parts = parts_on(&root, folders.clone(), updates);
        parts.folders = Err(FolderError::NoHome {
            folder: "config",
            variable: "XDG_CONFIG_HOME",
        });
        let mut refused = Worker::new(parts, Box::new(|_| {}), sender);
        refused.open_state();
        assert!(refused.state.is_none());
        refused.keep_window_size([900, 600]);
        let kept = Settings::load(&folders.config).settings;
        assert_eq!(kept.window_size, Some([1040, 720]));
        worker.quit();
        refused.quit();
    }

    /// A game that ended without a crash.
    fn ending(stage: Stage) -> After {
        After {
            stage,
            failure: None,
            crash: None,
            played: None,
            no_backup: None,
        }
    }

    fn last_end(worker: &Worker) -> Option<&Stage> {
        worker.after.as_ref().map(|after| &after.stage)
    }

    fn apply_save_answer(worker: &mut Worker, receiver: &mpsc::Receiver<Message>) {
        let (number, answer) = save_answer(receiver);
        worker.saves_answered(number, answer);
        worker.show();
    }

    /// F7's other side: an answer of a save job that already changed the disk is not dropped when
    /// the window changed meanwhile; the look at larp's files is asked again.
    #[test]
    fn a_stale_restore_answer_still_asks_for_the_files_to_be_looked_at() {
        use crate::ui::SaveAction;

        let folder = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        let (mut worker, receiver, _folders) = save_worker(&root);
        worker.report = Some(Report {
            cards: Vec::new(),
            card: None,
            wayland: None,
            memory: None,
            threads: None,
            display: None,
            system: SystemFacts::default(),
            problems: Vec::new(),
        });
        worker.show();
        let slot = root.join("data/game/data/00000000/saves/slot");
        let request = worker.screen.saves.request;
        worker.event(Event::Saves(request, SaveAction::Backup));
        apply_save_answer(&mut worker, &receiver);
        let id = worker.screen.saves.rows[0].id.clone();
        fs::write(&slot, b"changed").unwrap();

        let request = worker.screen.saves.request;
        worker.event(Event::Saves(request, SaveAction::Restore(id)));
        worker.show();
        let (number, answer) = save_answer(&receiver);
        let elsewhere = root.join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        worker.change_data_folder(Some(elsewhere));
        worker.show();
        assert!(!worker.changes.moved);
        worker.saves_answered(number, answer);
        assert!(
            worker.changes.moved,
            "the restore answer was dropped after the files went"
        );
        worker.quit();
    }

    #[test]
    fn a_replaced_title_rejects_held_inventory_choices_and_notices() {
        use crate::ui::{SaveAction, SaveState};

        for action in [
            SaveAction::Refresh,
            SaveAction::Private(true),
            SaveAction::Backup,
            SaveAction::Restore(String::new()),
        ] {
            let folder = tempfile::tempdir().unwrap();
            let root = fs::canonicalize(folder.path()).unwrap();
            let (mut worker, receiver, folders) = save_worker(&root);
            worker.event(Event::Saves(
                worker.screen.saves.request,
                SaveAction::Backup,
            ));
            apply_save_answer(&mut worker, &receiver);
            let row = &worker.screen.saves.rows[0];
            assert_eq!(row.bytes, 5);
            let restore = SaveAction::Restore(row.id.clone());
            let old = folders.data.join("game/data/00000000/saves/slot");
            fs::write(&old, b"updated").unwrap();
            let request = worker.screen.saves.request;
            let restoring = matches!(action, SaveAction::Restore(_));
            let switching = action == SaveAction::Private(true);
            let action = if restoring { restore.clone() } else { action };
            worker.event(Event::Saves(request, action));
            worker.show();
            let (late, result) = save_answer(&receiver);
            assert_eq!(worker.screen.saves.request, late);
            if restoring {
                assert_eq!(fs::read(&old).unwrap(), b"first");
            }
            let mut settings = Settings::load(&folders.config).settings;
            // The first title has its separate saves by now: that is recorded for it alone.
            if switching {
                settings.choose_saves(&folders.data, 0, None, true);
            }
            fs::write(
                root.join("game").join(find::CONFIG_FILE),
                b"<Game><TitleId>2a</TitleId></Game>",
            )
            .unwrap();
            worker.saves_answered(late, result);
            worker.show();
            assert_eq!(worker.screen.saves.state, SaveState::Reading);
            assert_eq!(worker.screen.saves.rows, []);
            assert_eq!(worker.screen.saves.notice, None);
            assert_eq!(worker.save_stage(), Some(Stage::CheckingSaves));
            apply_save_answer(&mut worker, &receiver);
            let fresh = worker.screen.saves.clone();
            assert_eq!(fresh.state, SaveState::Ready);
            assert_eq!(fresh.notice, None);
            assert_eq!(fresh.rows, []);
            assert!(!fresh.private);
            for stale in [request, late] {
                worker.event(Event::Saves(stale, restore.clone()));
                worker.event(Event::Saves(stale, SaveAction::Automatic(false)));
                worker.event(Event::Saves(stale, SaveAction::Private(true)));
                worker.event(Event::Saves(stale, SaveAction::Backup));
            }
            worker.show();
            assert_eq!(worker.screen.saves, fresh);
            assert_eq!(Settings::load(&folders.config).settings, settings);
            assert!(
                !folders
                    .data
                    .join("save-store/0000002A")
                    .try_exists()
                    .unwrap()
            );
            worker.event(Event::Saves(fresh.request, SaveAction::Backup));
            apply_save_answer(&mut worker, &receiver);
            let [row] = worker.screen.saves.rows.as_slice() else {
                panic!("the fresh backup must be the only receipt");
            };
            assert_eq!(row.bytes, 6);
            let state = worker.state.as_mut().unwrap();
            let store = crate::engine::saves::Saves::open(state.judge().unwrap(), state.settings())
                .unwrap();
            let saved = store.list().unwrap();
            assert_eq!(saved[0].identity(), row.id);
            assert_eq!(
                fs::read(saved[0].contents().join("saves/slot")).unwrap(),
                b"second"
            );
            worker.quit();
        }
    }

    #[test]
    fn a_title_change_after_display_revokes_the_visible_actions() {
        use crate::ui::{SaveAction, SaveState};

        for action in [
            SaveAction::Automatic(false),
            SaveAction::Private(true),
            SaveAction::Backup,
            SaveAction::Restore(String::new()),
        ] {
            let folder = tempfile::tempdir().unwrap();
            let root = fs::canonicalize(folder.path()).unwrap();
            let (mut worker, receiver, folders) = save_worker(&root);
            worker.event(Event::Saves(
                worker.screen.saves.request,
                SaveAction::Backup,
            ));
            apply_save_answer(&mut worker, &receiver);
            let shown = worker.screen.saves.clone();
            let action = if matches!(action, SaveAction::Restore(_)) {
                SaveAction::Restore(shown.rows[0].id.clone())
            } else {
                action
            };
            let settings = Settings::load(&folders.config).settings;
            fs::write(
                root.join("game").join(find::CONFIG_FILE),
                b"<Game><TitleId>2a</TitleId></Game>",
            )
            .unwrap();
            worker.event(Event::Saves(shown.request, action));
            worker.show();
            assert_eq!(worker.screen.saves.state, SaveState::Reading);
            assert_eq!(worker.screen.saves.rows, []);
            apply_save_answer(&mut worker, &receiver);
            assert_eq!(worker.screen.saves.state, SaveState::Ready);
            assert_eq!(worker.screen.saves.notice, None);
            assert_eq!(Settings::load(&folders.config).settings, settings);
            assert!(
                !folders
                    .data
                    .join("save-store/0000002A")
                    .try_exists()
                    .unwrap()
            );
            worker.event(Event::Saves(
                worker.screen.saves.request,
                SaveAction::Automatic(false),
            ));
            worker.show();
            assert!(!Settings::load(&folders.config).settings.automatic_backups);
            worker.quit();
        }
    }

    #[test]
    fn returning_to_saves_rechecks_the_title_before_offering_an_old_receipt() {
        use crate::ui::{SaveAction, SaveState};

        let folder = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        let (mut worker, receiver, folders) = save_worker(&root);
        worker.event(Event::Saves(
            worker.screen.saves.request,
            SaveAction::Backup,
        ));
        apply_save_answer(&mut worker, &receiver);
        let previous = worker.screen.saves.clone();
        assert_eq!(previous.rows[0].bytes, 5);
        worker.event(Event::Back);
        worker.show();
        fs::write(
            root.join("game").join(find::CONFIG_FILE),
            b"<Game><TitleId>2a</TitleId></Game>",
        )
        .unwrap();
        let work = folders.data.join("save-store/0000002A/staging");
        fs::create_dir_all(&work).unwrap();
        worker.event(Event::OpenSaves);
        worker.show();
        assert_eq!(worker.screen.saves.state, SaveState::Reading);
        assert_eq!(worker.screen.saves.rows, []);
        assert_eq!(worker.screen.saves.notice, None);
        assert_ne!(worker.screen.saves.request, previous.request);
        apply_save_answer(&mut worker, &receiver);
        let current = worker.screen.saves.clone();
        assert_eq!(current.state, SaveState::Ready);
        assert!(current.notice.is_some());
        assert_ne!(current.notice, previous.notice);
        assert!(!work.try_exists().unwrap());
        worker.event(Event::Saves(
            previous.request,
            SaveAction::Restore(previous.rows[0].id.clone()),
        ));
        worker.show();
        assert_eq!(worker.screen.saves, current);
        worker.quit();
    }

    #[test]
    fn a_failed_inventory_never_revives_a_notice_for_a_different_title() {
        use crate::ui::{SaveAction, SaveState};

        for held in [false, true] {
            let folder = tempfile::tempdir().unwrap();
            let root = fs::canonicalize(folder.path()).unwrap();
            let (mut worker, receiver, folders) = save_worker(&root);
            worker.event(Event::Saves(
                worker.screen.saves.request,
                SaveAction::Backup,
            ));
            apply_save_answer(&mut worker, &receiver);
            let first = worker.screen.saves.clone();
            assert_eq!(first.notice.as_deref(), Some(saves::BACKED_UP));
            let fault = folders.data.join("save-store/00000000/writing");
            fs::write(&fault, b"blocked").unwrap();
            worker.refresh_saves();
            worker.show();
            let (number, answer) = save_answer(&receiver);
            assert_eq!(worker.screen.saves.request, number);
            let config = root.join("game").join(find::CONFIG_FILE);
            let replace = || fs::write(&config, b"<Game><TitleId>2a</TitleId></Game>").unwrap();
            if held {
                replace();
            }
            worker.saves_answered(number, answer);
            worker.show();
            if !held {
                assert_eq!(worker.screen.saves.state, SaveState::Failed);
                assert_ne!(worker.screen.saves.notice, first.notice);
                replace();
                worker.event(Event::Saves(number, SaveAction::Refresh));
                worker.show();
            }
            assert_eq!(worker.screen.saves.state, SaveState::Reading);
            assert_eq!(worker.screen.saves.rows, []);
            assert_eq!(worker.screen.saves.notice, None);
            apply_save_answer(&mut worker, &receiver);
            let fresh = worker.screen.saves.clone();
            assert_eq!(fresh.state, SaveState::Ready);
            assert_eq!(fresh.notice, None);
            assert_eq!(fresh.rows, []);
            worker.event(Event::Saves(first.request, SaveAction::Private(true)));
            worker.event(Event::Saves(fresh.request, SaveAction::Backup));
            apply_save_answer(&mut worker, &receiver);
            let state = worker.state.as_mut().unwrap();
            let store = crate::engine::saves::Saves::open(state.judge().unwrap(), state.settings())
                .unwrap();
            let rows = store.list().unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].identity(), worker.screen.saves.rows[0].id);
            assert_eq!(
                fs::read(rows[0].contents().join("saves/slot")).unwrap(),
                b"second"
            );
            assert!(!store.is_private());
            assert_eq!(fs::read(&fault).unwrap(), b"blocked");
            worker.quit();
        }
    }

    #[test]
    fn the_reopened_worker_distinguishes_cleanup_from_uncertain_recovery() {
        use crate::engine::saves::{Error, Kind, Saves, Step, fail_at};
        use crate::ui::{SaveAction, SaveState};

        let folder = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        let (mut worker, receiver, folders) = save_worker(&root);
        let slot = folders.data.join("game/data/00000000/saves/slot");
        let previous = folders
            .data
            .join("save-store/00000000/finished/old/saves/slot");
        let block = || {
            fail_at(
                Step::Unlink,
                previous.clone(),
                io::ErrorKind::PermissionDenied,
            )
        };
        worker.event(Event::Saves(
            worker.screen.saves.request,
            SaveAction::Backup,
        ));
        apply_save_answer(&mut worker, &receiver);
        let chosen = worker.screen.saves.rows[0].id.clone();
        let kept = fs::read_dir(folders.data.join("save-store/00000000/backups"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path()
            .join("files/saves/slot");
        fs::write(&slot, b"current").unwrap();
        let fired = block();
        worker.event(Event::Saves(
            worker.screen.saves.request,
            SaveAction::Restore(chosen.clone()),
        ));
        apply_save_answer(&mut worker, &receiver);
        fired.try_recv().unwrap();
        let pending = worker.screen.saves.notice.clone().unwrap();
        assert_eq!(worker.screen.saves.state, SaveState::Failed);
        assert_ne!(pending, saves::problem(&Error::Recovery));
        assert_eq!(fs::read(&slot).unwrap(), b"first");
        assert_eq!(fs::read(&previous).unwrap(), b"current");
        worker.quit();
        drop(worker);
        for damaged in [false, true] {
            let updates =
                open_updates(&folders, &Settings::load(&folders.config).settings, |_| {}).unwrap();
            let (sender, receiver) = mpsc::channel();
            let mut worker = Worker::new(
                parts_on(&root, folders.clone(), updates),
                Box::new(|_| {}),
                sender,
            );
            worker.open_state();
            worker.report = Some(Report {
                cards: Vec::new(),
                card: None,
                memory: None,
                threads: None,
                display: None,
                wayland: None,
                system: SystemFacts::default(),
                problems: Vec::new(),
            });
            let fired = if damaged {
                fs::write(&kept, b"damaged").unwrap();
                None
            } else {
                Some(block())
            };
            worker.event(Event::OpenSaves);
            worker.show();
            apply_save_answer(&mut worker, &receiver);
            if let Some(fired) = fired {
                fired.try_recv().unwrap();
            }
            let failed = &worker.screen.saves;
            let reason = if damaged {
                saves::problem(&Error::Recovery)
            } else {
                &pending
            };
            assert_eq!(failed.state, SaveState::Failed);
            assert_eq!(failed.notice.as_deref(), Some(reason));
            assert_eq!(worker.screen.stage, Stage::Blocked(reason.into()));
            worker.event(Event::Play);
            assert!(worker.job.is_none());
            assert_eq!(fs::read(&previous).unwrap(), b"current");
            if damaged {
                fs::write(&kept, b"first").unwrap();
                worker.event(Event::Saves(
                    worker.screen.saves.request,
                    SaveAction::Refresh,
                ));
                apply_save_answer(&mut worker, &receiver);
                let page = &worker.screen.saves;
                assert_eq!(page.state, SaveState::Ready);
                assert_ne!(page.notice.as_deref(), Some(pending.as_str()));
                assert!(page.notice.is_some());
                assert_eq!(worker.screen.stage, Stage::Ready);
                assert_eq!(page.rows[1].id, chosen);
                assert!(!previous.try_exists().unwrap());
                let state = worker.state.as_mut().unwrap();
                let store = Saves::open(state.judge().unwrap(), state.settings()).unwrap();
                let rows = store.list().unwrap();
                assert_eq!(rows[0].kind, Kind::Safety);
                assert_eq!(
                    fs::read(rows[0].contents().join("saves/slot")).unwrap(),
                    b"current"
                );
            }
            worker.quit();
        }
    }

    /// A switch whose copy is in place is the person's choice although the cleanup after it
    /// failed, and the page says that something was interrupted.
    #[test]
    fn a_switch_whose_cleanup_fails_is_recorded_and_said() {
        use crate::engine::saves::{Step, fail_at};
        use crate::ui::{SaveAction, SaveState};

        let folder = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        let (mut worker, receiver, folders) = save_worker(&root);
        let store = folders.data.join("save-store/00000000");
        let fired = fail_at(
            Step::Unlink,
            store.join("finished"),
            io::ErrorKind::PermissionDenied,
        );
        let request = worker.screen.saves.request;
        worker.event(Event::Saves(request, SaveAction::Private(true)));
        apply_save_answer(&mut worker, &receiver);
        fired.try_recv().unwrap();
        assert_eq!(
            fs::read(store.join("sets/larp/00000000/saves/slot")).unwrap(),
            b"first"
        );
        let kept = Settings::load(&folders.config).settings;
        assert!(kept.uses_private_saves(&folders.data, 0));
        let page = &worker.screen.saves;
        assert_eq!(page.state, SaveState::Ready);
        assert!(page.private);
        assert!(page.notice.is_some(), "the failed cleanup is not said");
        worker.quit();
    }

    #[test]
    fn a_failed_backup_keeps_its_reason_through_cleanup_only_for_its_title() {
        use crate::engine::saves::{Error, Kind, Saves, Step, fail_at};
        use crate::ui::{SaveAction, SaveState};

        for change in [false, true] {
            let folder = tempfile::tempdir().unwrap();
            let root = fs::canonicalize(folder.path()).unwrap();
            let (mut worker, receiver, folders) = save_worker(&root);
            let backup = |worker: &mut Worker| {
                let request = worker.screen.saves.request;
                worker.event(Event::Saves(request, SaveAction::Backup));
                worker.show();
                assert_eq!(worker.screen.saves.state, SaveState::Working);
                assert_ne!(worker.screen.saves.request, request);
            };
            backup(&mut worker);
            apply_save_answer(&mut worker, &receiver);
            let first = worker.screen.saves.clone();
            assert_eq!(first.notice.as_deref(), Some(saves::BACKED_UP));
            let slot = folders.data.join("game/data/00000000/saves/slot");
            fs::remove_file(&slot).unwrap();
            backup(&mut worker);
            apply_save_answer(&mut worker, &receiver);
            assert_eq!(worker.screen.saves.rows, first.rows);
            assert_eq!(
                worker.screen.saves.notice.as_deref(),
                Some(saves::problem(&Error::Empty))
            );
            fs::write(&slot, b"changed").unwrap();
            let stage = folders.data.join("save-store/00000000/writing");
            let fault = io::ErrorKind::QuotaExceeded;
            let fired = fail_at(Step::Create, stage.join("record.json"), fault);
            backup(&mut worker);
            let (number, answer) = save_answer(&receiver);
            fired.try_recv().unwrap();
            let staged = stage.join("files/saves/slot");
            assert_eq!(fs::read(&staged).unwrap(), b"changed");
            if change {
                fs::write(
                    root.join("game").join(find::CONFIG_FILE),
                    b"<Game><TitleId>2a</TitleId></Game>",
                )
                .unwrap();
            }
            worker.saves_answered(number, answer);
            worker.show();
            assert_eq!(worker.save_stage(), Some(Stage::CheckingSaves));
            apply_save_answer(&mut worker, &receiver);
            let refreshed = &worker.screen.saves;
            assert_eq!(refreshed.state, SaveState::Ready);
            assert_eq!(fs::read(&slot).unwrap(), b"changed");
            if change {
                assert_eq!(refreshed.notice, None);
                assert_eq!(refreshed.rows, []);
                assert_eq!(fs::read(staged).unwrap(), b"changed");
            } else {
                assert!(!stage.try_exists().unwrap());
                assert_eq!(refreshed.rows, first.rows);
                assert_eq!(
                    refreshed.notice.as_deref(),
                    Some(saves::problem(&Error::File(fault.into())))
                );
            }
            backup(&mut worker);
            apply_save_answer(&mut worker, &receiver);
            assert_eq!(
                worker.screen.saves.notice.as_deref(),
                Some(saves::BACKED_UP)
            );
            let state = worker.state.as_mut().unwrap();
            let store = Saves::open(state.judge().unwrap(), state.settings()).unwrap();
            let receipts = store.list().unwrap();
            let actual = receipts
                .iter()
                .map(|row| {
                    (
                        row.kind,
                        fs::read(row.contents().join("saves/slot")).unwrap(),
                    )
                })
                .collect::<Vec<_>>();
            if change {
                assert_eq!(actual, [(Kind::Manual, b"second".to_vec())]);
            } else {
                assert_eq!(
                    actual,
                    [
                        (Kind::Manual, b"changed".to_vec()),
                        (Kind::Manual, b"first".to_vec()),
                    ]
                );
                assert_eq!(receipts[1].identity(), first.rows[0].id);
            }
            worker.quit();
        }
    }

    #[test]
    fn late_save_jobs_cannot_change_the_new_drive_or_authorize_its_controls() {
        use crate::ui::{SaveAction, SaveState};

        for action in [
            SaveAction::Refresh,
            SaveAction::Private(true),
            SaveAction::Backup,
            SaveAction::Restore(String::new()),
        ] {
            let folder = tempfile::tempdir().unwrap();
            let root = fs::canonicalize(folder.path()).unwrap();
            let (folders, mut settings) = home_folders(&root);
            settings.daily_update_check = false;
            settings.save(&folders.config).unwrap();
            let second = root.join("second");
            for drive in [&folders.data, &second] {
                let saves = drive.join("game/data/00000000/saves");
                fs::create_dir_all(&saves).unwrap();
                fs::write(saves.join("slot"), drive.as_os_str().as_encoded_bytes()).unwrap();
            }
            let updates = open_updates(&folders, &settings, |_| {}).unwrap();
            let (sender, receiver) = mpsc::channel();
            let mut worker = Worker::new(
                parts_on(&root, folders.clone(), updates),
                Box::new(|_| {}),
                sender,
            );
            let answer = || loop {
                if let Message::Saves(number, result) =
                    receiver.recv_timeout(Duration::from_secs(10)).unwrap()
                {
                    break (number, *result);
                }
            };
            worker.open_state();
            worker.report = Some(Report {
                cards: Vec::new(),
                card: None,
                memory: None,
                threads: None,
                display: None,
                wayland: None,
                system: SystemFacts::default(),
                problems: Vec::new(),
            });
            worker.open(Page::Saves);
            worker.show();
            let (number, result) = answer();
            worker.saves_answered(number, result);
            worker.show();
            let request = worker.screen.saves.request;
            let action = if matches!(action, SaveAction::Restore(_)) {
                worker.event(Event::Saves(request, SaveAction::Backup));
                let (number, result) = answer();
                worker.saves_answered(number, result);
                worker.show();
                fs::write(folders.data.join("game/data/00000000/saves/slot"), b"new").unwrap();
                SaveAction::Restore(worker.screen.saves.rows[0].id.clone())
            } else {
                action
            };
            assert_eq!(worker.screen.stage, Stage::Ready);
            assert_eq!(worker.ready_to_begin(Kind::Game), None);
            let request = worker.screen.saves.request;
            worker.event(Event::Saves(request, action.clone()));
            worker.show();
            if action != SaveAction::Refresh {
                assert_eq!(worker.screen.saves.state, SaveState::Working);
                assert!(matches!(worker.save_stage(), Some(Stage::Blocked(_))));
                assert_eq!(worker.save_stage(), Some(worker.screen.stage.clone()));
                assert!(worker.ready_to_begin(Kind::Game).is_some());
                worker.event(Event::Play);
                assert!(worker.job.is_none());
            }
            let (late, result) = answer();
            let state = worker.state.as_mut().unwrap();
            let store = crate::engine::saves::Saves::open(state.judge().unwrap(), state.settings())
                .unwrap();
            let inventory = store.inspect().unwrap();
            let original = folders.data.as_os_str().as_encoded_bytes();
            let contents = inventory
                .backups
                .iter()
                .map(|row| fs::read(row.contents().join("saves/slot")).unwrap())
                .collect::<Vec<_>>();
            match &action {
                SaveAction::Refresh => assert_eq!(contents, Vec::<Vec<u8>>::new()),
                SaveAction::Backup => assert_eq!(contents, [original]),
                SaveAction::Restore(_) => assert_eq!(contents, [b"new".as_slice(), original]),
                SaveAction::Private(true) => {
                    assert_eq!(inventory.stored, [String::new()]);
                    let slot = "save-store/00000000/sets/larp/00000000/saves/slot";
                    assert_eq!(fs::read(folders.data.join(slot)).unwrap(), original);
                }
                _ => unreachable!(),
            }
            assert_eq!(
                fs::read(store.title().join("saves/slot")).unwrap(),
                original
            );
            drop(store);
            worker.change_data_folder(Some(second.clone()));
            worker.show();
            let (current, loaded) = answer();
            worker.saves_answered(current, loaded);
            worker.show();
            let before = worker.screen.saves.clone();
            let mut kept = Settings::load(&folders.config).settings;
            assert_eq!(before.state, SaveState::Ready);
            assert!(!before.private);
            assert_eq!(kept.data_folder.as_ref(), Some(&second));
            // The first drive holds the separate saves by now: that is recorded for it alone.
            if action == SaveAction::Private(true) {
                kept.choose_saves(&folders.data, 0, None, true);
            }
            worker.saves_answered(late, result);
            worker.event(Event::Saves(request, action));
            worker.show();
            assert_eq!(worker.screen.saves, before);
            assert_eq!(Settings::load(&folders.config).settings, kept);
            assert!(!second.join("save-store").try_exists().unwrap());
            assert_eq!(
                fs::read(second.join("game/data/00000000/saves/slot")).unwrap(),
                second.as_os_str().as_encoded_bytes()
            );
            worker.quit();
        }
    }

    #[test]
    fn a_saves_read_waits_with_its_own_sentence_and_keeps_the_last_end() {
        use crate::ui::Stage;

        let folder = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        let (mut worker, _receiver, _folders) = save_worker(&root);
        worker.report = Some(Report {
            cards: Vec::new(),
            card: None,
            wayland: None,
            memory: None,
            threads: None,
            display: None,
            system: SystemFacts::default(),
            problems: Vec::new(),
        });
        worker.after = Some(ending(Stage::Closed));
        assert!(!worker.screen.saves.reading);
        worker.refresh_saves();
        worker.show();
        assert_eq!(worker.screen.stage, Stage::Closed);
        assert_eq!(worker.screen.saves.state, crate::ui::SaveState::Reading);
        assert!(worker.screen.saves.reading);
        assert_eq!(
            worker.ready_to_begin(Kind::Game).as_deref(),
            Some("Checking your saves.")
        );
        worker.quit();

        let folder = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        let (mut worker, _receiver, _folders) = save_worker(&root);
        worker.report = Some(Report {
            cards: Vec::new(),
            card: None,
            wayland: None,
            memory: None,
            threads: None,
            display: None,
            system: SystemFacts::default(),
            problems: Vec::new(),
        });
        worker.refresh_saves();
        worker.show();
        assert_eq!(worker.screen.stage, Stage::CheckingSaves);
        assert!(worker.screen.saves.reading);
        assert_eq!(
            worker.ready_to_begin(Kind::Game).as_deref(),
            Some("Checking your saves.")
        );
        worker.quit();

        let folder = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        let (mut worker, _receiver, _folders) = save_worker(&root);
        worker.report = Some(Report {
            cards: Vec::new(),
            card: None,
            wayland: None,
            memory: None,
            threads: None,
            display: None,
            system: SystemFacts::default(),
            problems: Vec::new(),
        });
        worker.open(Page::Main);
        worker.refresh_saves();
        worker.show();
        assert_eq!(worker.screen.saves.state, crate::ui::SaveState::Reading);
        assert!(!worker.screen.saves.reading);
        assert_eq!(worker.screen.stage, Stage::Ready);
        assert_eq!(worker.ready_to_begin(Kind::Game), None);
        worker.quit();
    }

    #[test]
    fn a_gone_game_folder_stands_after_earlier_refusals_and_before_the_saves() {
        let folder = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        let (mut worker, _receiver, _folders) = save_worker(&root);
        let game = root.join("game");
        assert!(worker.take_look(Looked {
            exe: game.join("game.exe"),
            gone: Some(Gone::Folder(game.clone())),
            folder: game,
            due: Instant::now(),
        }));
        worker.report = Some(supplied_report(supplied_card()));
        let problem = Problem::MissingProgram {
            program: "pipewire",
            package: Some("pipewire"),
        };
        worker
            .report
            .as_mut()
            .unwrap()
            .problems
            .push(problem.clone());
        assert_eq!(
            worker.stage_before_play(),
            Some(Stage::Blocked(words::problem(&problem)))
        );
        worker.report.as_mut().unwrap().problems.clear();
        let refused = "The data folder needs a full path, starting with /. Change it in Settings.";
        worker.state_problem = Some(Unopened::DataFolder(refused.to_owned()));
        assert_eq!(
            worker.stage_before_play(),
            Some(Stage::Blocked(refused.to_owned()))
        );
        worker.state_problem = None;
        worker.saves.blocked =
            Some("Couldn't access the save files. Check the folder permissions.".into());
        let gone = "The game folder isn't there: ~/game. Connect its drive or choose it again.";
        assert_eq!(
            worker.stage_before_play(),
            Some(Stage::Blocked(gone.to_owned()))
        );
        worker.quit();
    }

    #[test]
    fn a_read_that_met_the_taken_lock_leaves_play_to_ask_again() {
        use crate::ui::SaveState;

        let folder = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        let (mut worker, receiver, folders) = save_worker(&root);
        worker.report = Some(Report {
            cards: Vec::new(),
            card: None,
            wayland: None,
            memory: None,
            threads: None,
            display: None,
            system: SystemFacts::default(),
            problems: Vec::new(),
        });
        let lock = launch::lock::GameLock::take(&folders.data)
            .unwrap()
            .unwrap();
        worker.refresh_saves();
        worker.show();
        // Play waits for the first look at larp's files too, which can answer before the read.
        while worker.saves.reading || worker.changes.look_pending() {
            match receiver.recv_timeout(Duration::from_secs(10)).unwrap() {
                Message::Saves(number, answer) => worker.saves_answered(number, *answer),
                Message::ChangesChecked(number, key, opened) => {
                    worker.changes_checked(number, &key, opened);
                }
                _ => {}
            }
        }
        worker.show();
        assert_eq!(worker.screen.saves.state, SaveState::Failed);
        assert_eq!(worker.screen.stage, Stage::Ready);
        worker.event(Event::Play);
        assert_eq!(
            last_end(&worker),
            Some(&Stage::Failed(words::ALREADY_RUNNING.to_owned()))
        );
        assert!(worker.job.is_none());
        drop(lock);
        assert_eq!(worker.ready_to_begin(Kind::Game), None);
        worker.quit();
    }

    /// How the last game ended stays beside Play for another build of the same title, and goes with
    /// the title and the data folder it belongs to.
    #[test]
    fn the_last_ending_goes_with_its_title_and_data_folder_and_not_with_its_build() {
        let another_build: fn(&mut Worker, &Path) =
            |worker, _| worker.more.build = Some("fast".into());
        let another_title: fn(&mut Worker, &Path) = |_, root| {
            fs::write(
                root.join("game").join(find::CONFIG_FILE),
                b"<Game><TitleId>2a</TitleId></Game>",
            )
            .unwrap();
        };
        let another_folder: fn(&mut Worker, &Path) =
            |worker, root| worker.change_data_folder(Some(root.join("second")));
        let nothing: fn(&mut Worker, &Path) = |_, _| {};
        for (what, change, kept, emptied) in [
            ("the build", another_build, true, false),
            ("the title", another_title, false, false),
            ("the data folder", another_folder, false, false),
            // The slot of the game folder holds none in between.
            ("nothing, once the slot was empty", nothing, true, true),
            (
                "the build, once the slot was empty",
                another_build,
                true,
                true,
            ),
            (
                "the title, once the slot was empty",
                another_title,
                false,
                true,
            ),
        ] {
            let folder = tempfile::tempdir().unwrap();
            let root = fs::canonicalize(folder.path()).unwrap();
            let (mut worker, receiver, _folders) = save_worker(&root);
            let crashed = Stage::Crashed(vec!["the last line".to_owned()]);
            worker.after = Some(After {
                played: Some(saves::Played {
                    data: root.join("data"),
                    title: 0,
                }),
                ..ending(crashed.clone())
            });
            worker.saves.notice = Some("Saves backed up!".into());
            let slot = worker.screen.folder.clone();
            if emptied {
                worker.screen.folder = Slot::Empty;
                worker.show();
                assert_eq!(last_end(&worker), Some(&crashed), "{what}: no folder");
            }
            change(&mut worker, &root);
            if emptied {
                worker.show();
                assert_eq!(last_end(&worker), Some(&crashed), "{what}: still none");
                worker.screen.folder = slot;
            }
            worker.event(Event::OpenSaves);
            worker.show();
            assert_eq!(last_end(&worker), kept.then_some(&crashed), "{what}");
            apply_save_answer(&mut worker, &receiver);
            assert_eq!(worker.screen.saves.notice, None, "{what}");
            assert_eq!(last_end(&worker), kept.then_some(&crashed), "{what}: read");
            worker.quit();
        }
    }

    /// Another data folder, and a game folder of another title, take the last ending away before
    /// both slots hold a path again.
    #[test]
    fn the_last_ending_goes_as_soon_as_another_folder_is_known() {
        let another_folder: fn(&mut Worker, &Path) =
            |worker, root| worker.change_data_folder(Some(root.join("second")));
        let another_title: fn(&mut Worker, &Path) = |worker, root| {
            let path = root.join("other");
            fs::create_dir_all(&path).unwrap();
            fs::write(
                path.join(find::CONFIG_FILE),
                b"<Game><TitleId>2a</TitleId></Game>",
            )
            .unwrap();
            worker.screen.folder = Slot::Filled {
                path,
                origin: Origin::Chosen,
            };
        };
        for (what, change) in [
            ("the data folder", another_folder),
            ("the game folder", another_title),
        ] {
            let folder = tempfile::tempdir().unwrap();
            let root = fs::canonicalize(folder.path()).unwrap();
            let (mut worker, _receiver, _folders) = save_worker(&root);
            worker.after = Some(After {
                played: Some(saves::Played {
                    data: root.join("data"),
                    title: 0,
                }),
                ..ending(Stage::Closed)
            });
            worker.screen.exe = Slot::Empty;
            worker.show();
            assert_eq!(last_end(&worker), Some(&Stage::Closed), "{what}: no exe");
            change(&mut worker, &root);
            worker.show();
            assert_eq!(last_end(&worker), None, "{what}");
            worker.quit();
        }
    }

    #[test]
    fn a_job_before_the_game_runs_does_not_say_the_game_is_closed() {
        use crate::ui::SaveState;

        for (kind, mods_wait) in [
            (Kind::Reset, words::WINDOWS_FOLDER),
            (Kind::Winecfg, words::WINECFG_OPEN),
            (
                Kind::Game,
                "Mods can't change while the game is running or getting ready.",
            ),
        ] {
            let folder = tempfile::tempdir().unwrap();
            let root = fs::canonicalize(folder.path()).unwrap();
            let (mut worker, receiver, _folders) = save_worker(&root);
            let data = worker.state.as_mut().unwrap().judge().unwrap();
            worker.screen.saves.notice = Some("Saves backed up!".into());
            worker.saves.notice = Some("kept for later".into());
            worker.job = Some(Underway {
                number: 1,
                kind,
                data,
                proton: Proton::tested(),
                cancel: fetch::Cancel::default(),
                getting: Gotten::default(),
                shaders_furthest: None,
                given: shown::Given::default(),
                run: None,
                started: None,
                running_since: None,
                stopping: false,
                status: Status::default(),
                lost: BTreeSet::new(),
                open: kind == Kind::Winecfg,
                close_after: false,
            });
            worker.show();
            assert_eq!(worker.screen.saves.state, SaveState::Busy, "{kind:?}");
            assert_eq!(
                worker.screen.saves.notice, None,
                "{kind:?}: the busy sentence shows in place of an old notice"
            );
            assert_eq!(worker.saves.notice.as_deref(), Some("kept for later"));
            assert_eq!(worker.screen.mods.status.as_deref(), Some(mods_wait));
            worker.job = None;
            if kind == Kind::Game {
                worker.show();
                assert_eq!(worker.screen.saves.state, SaveState::Reading);
                assert!(worker.screen.saves.reading);
                let (number, answer) = save_answer(&receiver);
                worker.saves_answered(number, answer);
                worker.show();
                assert_eq!(
                    worker.screen.saves.notice.as_deref(),
                    Some("kept for later")
                );
            }
            worker.quit();
        }
    }

    #[test]
    fn changing_the_build_during_a_game_keeps_the_ending_without_its_notice() {
        use crate::ui::Stage;

        let folder = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        let (mut worker, _receiver, _folders) = save_worker(&root);
        let data = worker.state.as_mut().unwrap().judge().unwrap();
        assert!(worker.starting_game(Some(0)));
        worker.job = Some(Underway {
            number: 1,
            kind: Kind::Game,
            data,
            proton: Proton::tested(),
            cancel: fetch::Cancel::default(),
            getting: Gotten::default(),
            shaders_furthest: None,
            given: shown::Given::default(),
            run: None,
            started: None,
            running_since: None,
            stopping: false,
            status: Status::default(),
            lost: BTreeSet::new(),
            open: false,
            close_after: false,
        });
        worker.more.build = Some("fast".into());
        worker.ended(ending(Stage::Stopped), Some("Saves backed up!".into()));
        assert_eq!(last_end(&worker), Some(&Stage::Stopped));
        assert_eq!(worker.screen.saves.notice, None);
        assert_eq!(worker.screen.saves.rows, Vec::new());
        worker.quit();

        let folder = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        let (mut worker, _receiver, _folders) = save_worker(&root);
        let data = worker.state.as_mut().unwrap().judge().unwrap();
        assert!(worker.starting_game(Some(0)));
        worker.job = Some(Underway {
            number: 1,
            kind: Kind::Game,
            data,
            proton: Proton::tested(),
            cancel: fetch::Cancel::default(),
            getting: Gotten::default(),
            shaders_furthest: None,
            given: shown::Given::default(),
            run: None,
            started: None,
            running_since: None,
            stopping: false,
            status: Status::default(),
            lost: BTreeSet::new(),
            open: false,
            close_after: false,
        });
        fs::write(
            root.join("game").join(find::CONFIG_FILE),
            b"<Game><TitleId>2a</TitleId></Game>",
        )
        .unwrap();
        worker.ended(ending(Stage::Closed), Some("Saves backed up!".into()));
        assert_eq!(last_end(&worker), None);
        assert_eq!(worker.screen.saves.notice, None);
        worker.quit();
    }

    fn held_lock(root: &Path) -> fs::File {
        let data = root.join("data");
        fs::create_dir_all(&data).unwrap();
        let lock = fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(data.join("game.lock"))
            .unwrap();
        lock.lock().unwrap();
        lock
    }

    fn update_told() -> (
        mpsc::Receiver<&'static str>,
        impl FnMut(crate::engine::update::Event) + Send + 'static,
    ) {
        let (sender, receiver) = mpsc::channel();
        let told = move |event: crate::engine::update::Event| {
            let line = match event {
                crate::engine::update::Event::Checking => "checking",
                crate::engine::update::Event::Checked(
                    crate::engine::update::Checked::AfterTheGame,
                ) => "after the game",
                crate::engine::update::Event::Checked(_) => "checked",
            };
            if sender.send(line).is_err() {
                return;
            }
            if line == "checking" {
                loop {
                    thread::park();
                }
            }
        };
        (receiver, told)
    }

    pub(super) fn parts_on(root: &Path, folders: Folders, updates: Arc<Updates>) -> Parts {
        Parts {
            folders: Ok(folders),
            home: Some(root.to_owned()),
            portal: Portal::at("unix:path=/nonexistent/sixstar-test-bus".to_owned()),
            exe_from_folder: find::exe_from_folder,
            folder_from_exe: find::folder_from_exe,
            look: Arc::new(|_, _| None),
            check: Arc::new(|_: &Needs| Report {
                cards: Vec::new(),
                card: None,
                wayland: None,
                memory: None,
                threads: None,
                display: None,
                system: SystemFacts::default(),
                problems: Vec::new(),
            }),
            trial: Arc::new(|| Sandbox::Works),
            log: Arc::new(|_: &str| {}),
            prepare: |_, _, _, _, _| Err(SetupError::Cancelled),
            reset: |_, _, _, _, _| Err(SetupError::Cancelled),
            winecfg: |_, _, _, _, _, _| Err(SetupError::Cancelled),
            start: |_, _, _| Err(launch::StartError::AlreadyRunning),
            updates: Some(updates),
            update_events: None,
            clock: test_day,
            download_folder: None,
            person: test_person(),
            look_up: no_look_up(),
            install_build: no_install(),
            ask_site: Arc::new(|| Some(200)),
            open_browser: Arc::new(|_| Ok(())),
        }
    }

    /// A look-up that asks no host.
    fn no_look_up() -> Arc<LookUp> {
        Arc::new(|_: &ListBuild, _: &fetch::Cancel| Err(engine_builds::LookupError::Cancelled))
    }

    /// An install that writes nothing.
    fn no_install() -> Arc<InstallBuild> {
        Arc::new(
            |_: &DataFolder,
             _: &ListBuild,
             _: &engine_builds::Release,
             _: &fetch::Cancel,
             _: &mut dyn FnMut(fetch::Progress)| {
                Err(engine_builds::InstallError::Cancelled)
            },
        )
    }

    fn next_screen(
        screens: &mpsc::Receiver<Screen>,
        what: &str,
        wanted: impl Fn(&Screen) -> bool,
    ) -> Screen {
        let end = Instant::now() + Duration::from_secs(20);
        let mut last = None;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            match screens.recv_timeout(left) {
                Ok(screen) => {
                    if wanted(&screen) {
                        return screen;
                    }
                    last = Some(screen);
                }
                Err(error) => panic!("{what}: {error}; last: {last:?}"),
            }
        }
    }

    /// C3-e, C3-h: a window opened while a game started outside runs holds the update check and,
    /// once that game ends with the window still in front, leaves D9 and lets the check run.
    #[test]
    fn a_held_update_check_is_let_go_when_the_outside_game_ends() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let (folders, settings) = home_folders(root);
        let lock = held_lock(root);
        let (told, told_cb) = update_told();
        let updates = open_updates(&folders, &settings, told_cb).unwrap();
        assert!(updates.is_held(), "the game lock was not seen at the start");
        let (screens_tx, screens_rx) = mpsc::channel();
        let launcher = Launcher::start(
            parts_on(root, folders, Arc::clone(&updates)),
            move |screen| {
                drop(screens_tx.send(screen));
            },
        )
        .unwrap();
        next_screen(&screens_rx, "running elsewhere", |screen| {
            screen.stage == Stage::Blocked(words::RUNNING_ELSEWHERE.to_owned())
        });
        updates.check_now();
        assert_eq!(
            told.recv_timeout(Duration::from_secs(5)).unwrap(),
            "after the game"
        );
        drop(lock);
        assert_eq!(
            told.recv_timeout(Duration::from_secs(5)).unwrap(),
            "checking"
        );
        next_screen(&screens_rx, "ready", |screen| screen.stage == Stage::Ready);
        drop(launcher);
    }

    /// C3-e, C3-h: a window whose update check started held for a game that ended before it opened
    /// lets the check go once it finds no game running.
    #[test]
    fn an_update_check_held_for_a_game_already_gone_is_let_go() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let (folders, settings) = home_folders(root);
        let lock = held_lock(root);
        let (told, told_cb) = update_told();
        let updates = open_updates(&folders, &settings, told_cb).unwrap();
        assert!(updates.is_held(), "the game lock was not seen at the start");
        drop(lock);
        let (screens_tx, screens_rx) = mpsc::channel();
        let launcher = Launcher::start(
            parts_on(root, folders, Arc::clone(&updates)),
            move |screen| {
                drop(screens_tx.send(screen));
            },
        )
        .unwrap();
        assert_eq!(
            told.recv_timeout(Duration::from_secs(5)).unwrap(),
            "checking"
        );
        next_screen(&screens_rx, "ready", |screen| screen.stage == Stage::Ready);
        drop(launcher);
    }

    /// C3-e, C3-h: a game that starts after the window opened still holds the update check and D9.
    #[test]
    fn an_outside_game_started_after_the_window_holds_the_update_check() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let (folders, mut settings) = home_folders(root);
        settings.daily_update_check = false;
        settings.save(&folders.config).unwrap();
        let (told, told_cb) = update_told();
        let updates = open_updates(&folders, &settings, told_cb).unwrap();
        assert!(!updates.is_held());
        let lock = held_lock(root);
        let (screens_tx, screens_rx) = mpsc::channel();
        let launcher = Launcher::start(
            parts_on(root, folders, Arc::clone(&updates)),
            move |screen| {
                drop(screens_tx.send(screen));
            },
        )
        .unwrap();
        next_screen(&screens_rx, "running elsewhere", |screen| {
            screen.stage == Stage::Blocked(words::RUNNING_ELSEWHERE.to_owned())
        });
        updates.check_now();
        assert_eq!(
            told.recv_timeout(Duration::from_secs(5)).unwrap(),
            "after the game"
        );
        drop(lock);
        assert_eq!(
            told.recv_timeout(Duration::from_secs(5)).unwrap(),
            "checking"
        );
        next_screen(&screens_rx, "ready", |screen| screen.stage == Stage::Ready);
        drop(launcher);
    }

    /// C3-m: a start whose files cannot be read lets go of the update check it took before them.
    #[test]
    fn a_start_that_cannot_read_its_files_lets_go_of_the_update_check() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let (folders, mut settings) = home_folders(root);
        settings.daily_update_check = false;
        settings.proton = Proton::Unknown {
            kind: "newer".to_owned(),
            unknown: serde_json::Map::new(),
        };
        settings.save(&folders.config).unwrap();
        let (_told, told_cb) = update_told();
        let updates = open_updates(&folders, &settings, told_cb).unwrap();
        let (sender, _receiver) = mpsc::channel();
        let mut worker = Worker::new(
            parts_on(root, folders, Arc::clone(&updates)),
            Box::new(|_| {}),
            sender,
        );
        worker.open_state();
        worker.report = Some(Report {
            cards: Vec::new(),
            card: None,
            wayland: None,
            memory: None,
            threads: None,
            display: None,
            system: SystemFacts::default(),
            problems: Vec::new(),
        });
        worker.event(Event::Play);
        assert!(!updates.is_held(), "the update check stayed held");
        assert!(matches!(
            worker.after,
            Some(After {
                stage: Stage::Failed(_),
                ..
            })
        ));
        assert!(worker.job.is_none());
    }

    /// D8, as the window says it while another launcher holds the folders.
    const ALREADY_OPEN: &str = "Another SixStar window is already open.";

    /// The folders as `sixstar --play` holds them until it has said how its game ended.
    fn held_as_a_start_does(folders: &Folders) -> State {
        let mut state = State::open(folders.clone()).unwrap();
        drop(state.judge().unwrap());
        state
    }

    /// Another window that only gets a game ready is named as a window, never as a running game.
    /// Once its game runs the window says that, and it opens when both have let go.
    #[test]
    fn a_window_beside_one_that_prepares_a_game_names_that_window_until_the_game_runs() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let (folders, mut settings) = home_folders(root);
        settings.daily_update_check = false;
        settings.save(&folders.config).unwrap();
        let outside = held_as_a_start_does(&folders);
        let setup = launch::lock::mark_setup(&folders.data).unwrap();
        assert!(setup.is_some(), "the setup's lock is free");
        let lock = held_lock(root);
        let playing = fs::File::open(folders.data.join("playing.lock")).unwrap();
        let updates = open_updates(&folders, &settings, |_| {}).unwrap();
        assert!(!updates.is_held(), "no game runs");
        let (screens_tx, screens_rx) = mpsc::channel();
        let launcher = Launcher::start(
            parts_on(root, folders, Arc::clone(&updates)),
            move |screen| {
                drop(screens_tx.send(screen));
            },
        )
        .unwrap();
        let refused = next_screen(&screens_rx, "refused", |screen| {
            matches!(screen.stage, Stage::Blocked(_))
        });
        assert_eq!(refused.stage, Stage::Blocked(ALREADY_OPEN.to_owned()));
        playing.lock().unwrap();
        next_screen(&screens_rx, "running elsewhere", |screen| {
            screen.stage == Stage::Blocked(words::RUNNING_ELSEWHERE.to_owned())
        });
        assert!(updates.is_held(), "a game runs");
        drop((playing, lock, setup, outside));
        next_screen(&screens_rx, "ready", |screen| screen.stage == Stage::Ready);
        assert!(!updates.is_held(), "the update check stayed held");
        drop(launcher);
    }

    /// C3-e: a game outside the window that ends while its start still holds the folders leaves
    /// the window ready once that start lets go of them, without a focus event.
    #[test]
    fn the_window_opens_once_the_start_of_an_outside_game_lets_go() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let (folders, mut settings) = home_folders(root);
        settings.daily_update_check = false;
        settings.save(&folders.config).unwrap();
        let lock = held_lock(root);
        let outside = held_as_a_start_does(&folders);
        let updates = open_updates(&folders, &settings, |_| {}).unwrap();
        let (screens_tx, screens_rx) = mpsc::channel();
        let launcher = Launcher::start(
            parts_on(root, folders, Arc::clone(&updates)),
            move |screen| {
                drop(screens_tx.send(screen));
            },
        )
        .unwrap();
        next_screen(&screens_rx, "running elsewhere", |screen| {
            screen.stage == Stage::Blocked(words::RUNNING_ELSEWHERE.to_owned())
        });
        drop(lock);
        next_screen(&screens_rx, "already open", |screen| {
            screen.stage == Stage::Blocked(ALREADY_OPEN.to_owned())
        });
        drop(outside);
        next_screen(&screens_rx, "ready", |screen| screen.stage == Stage::Ready);
        assert!(!updates.is_held(), "the update check stayed held");
        drop(launcher);
    }

    /// C3-e, C3-h: a window whose update check started held for a game that ended before the
    /// window opened, while the start of that game still holds the folders, opens them once that
    /// start lets go.
    #[test]
    fn a_window_opened_as_an_outside_game_ends_waits_for_its_start_to_let_go() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let (folders, mut settings) = home_folders(root);
        settings.daily_update_check = false;
        settings.save(&folders.config).unwrap();
        let lock = held_lock(root);
        let outside = held_as_a_start_does(&folders);
        let updates = open_updates(&folders, &settings, |_| {}).unwrap();
        assert!(updates.is_held(), "the game lock was not seen at the start");
        drop(lock);
        let (screens_tx, screens_rx) = mpsc::channel();
        let launcher = Launcher::start(
            parts_on(root, folders, Arc::clone(&updates)),
            move |screen| {
                drop(screens_tx.send(screen));
            },
        )
        .unwrap();
        next_screen(&screens_rx, "already open", |screen| {
            screen.stage == Stage::Blocked(ALREADY_OPEN.to_owned())
        });
        drop(outside);
        next_screen(&screens_rx, "ready", |screen| screen.stage == Stage::Ready);
        assert!(!updates.is_held(), "the update check stayed held");
        drop(launcher);
    }
}
