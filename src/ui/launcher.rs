//! Connects the window to the engine: the two searches, the settings with the folders and Protons
//! of Settings, the place in front, the system check with what the stars count, and Play with what
//! it gets ready, starts and stops. All of it runs beside the window, so a drive that sleeps or a
//! driver that hangs never freezes it.

mod builds;
mod play;
mod saves;

use std::collections::BTreeSet;
use std::fmt::Display;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use crate::engine::audio::{Reach, Way};
use crate::engine::builds as engine_builds;
use crate::engine::fetch;
use crate::engine::find::{
    self, Cancel, ExeAnswer, ExePlace, FolderAnswer, FolderOutcome, FolderPlace, GameFolderHow,
    ProblemKind, Stop,
};
use crate::engine::hardware::{self, Card, Computer, Maker, Needs, Problem, Report, Sandbox};
use crate::engine::launch::{self, Desktop, Game, Start};
use crate::engine::list::{Build as ListBuild, CardMaker, Larp, Lists, Setting, Size, System};
use crate::engine::sandbox;
use crate::engine::setup::{self, Files, Host, Ready, SetupError};
use crate::engine::state::{
    self, DataFolder, ExtraFolder, FolderError, Folders, Proton, Section as Part, Settings,
    StartError, State,
};
use crate::engine::update::Updates;
use crate::engine::watch::{Status, Verdict};
use crate::ui::portal::{Choice, Portal, PortalError};
use crate::ui::screen::{
    self as shown, Access, Event, Getting, LogLines, LogText, Match, More, Origin, Page, Phase,
    Progress, ProtonBuild, ProtonSwitch, Readiness, Run, Running, Screen, Section, Slot, Spot,
    Stage, Step, Variable, Which,
};
use crate::ui::words;
use builds::{Seen, Shelf, Worked};
use play::{Calls, Job, Kind, Started, Told};

/// The Wayland driver options the Proton section switches, by the variable each sets to 1.
const RAW_INPUT: &str = "WAYLANDDRV_RAWINPUT";
const NO_FRAME: &str = "PROTON_NO_WM_DECORATION";
/// The most of a log the window holds: the end of a longer one.
const LOG_SHOWN: u64 = 64 << 20;

/// A search that has not answered by then says so in its slot.
const PATIENCE: Duration = Duration::from_secs(1);

/// How often the launcher looks whether a game started outside the window still runs.
const EXTERNAL_POLL: Duration = Duration::from_millis(200);
/// How long the folders are looked at again after a game outside the window ended while its start
/// still held them, as it does until it has said how the game ended: a launcher that holds them
/// longer is another window.
const LETTING_GO: Duration = Duration::from_secs(5);

/// Asks the system check; blocks for as long as the drivers take.
pub type Check = dyn Fn(&Needs) -> Report + Send + Sync;
/// Tries the sandbox, for the check.
pub type Trial = dyn Fn() -> Sandbox + Send + Sync;
/// Takes one line of engine text for the terminal.
pub type Log = dyn Fn(&str) + Send + Sync;
/// Brings what the start needs into the judged data folder: [`setup::prepare`].
pub type Prepare = fn(
    &DataFolder,
    &Files,
    &Host,
    &fetch::Cancel,
    &mut dyn FnMut(setup::Event),
) -> Result<Ready, SetupError>;
/// Makes the game's Windows folder anew: [`setup::reset_windows_folder`].
pub type ResetWindowsFolder = fn(
    &DataFolder,
    &Files,
    &Host,
    &fetch::Cancel,
    &mut dyn FnMut(setup::Event),
) -> Result<setup::Reset, SetupError>;
/// Opens Wine's settings window on the game's Windows folder: [`setup::winecfg`].
pub type Winecfg = fn(
    &DataFolder,
    &Files,
    &Host,
    Option<&Path>,
    &fetch::Cancel,
    &mut dyn FnMut(setup::Event),
) -> Result<(), SetupError>;
/// Starts the game as planned: [`launch::start`].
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

/// What the launcher works with, so that a test can hand in its own.
pub struct Parts {
    pub folders: Result<Folders, FolderError>,
    /// The person's home: shown as `~` in the window's sentences, kept from the game by the
    /// sandbox, and where Steam keeps the Protons they installed.
    pub home: Option<PathBuf>,
    pub portal: Portal,
    pub exe_from_folder: fn(&Path, &Cancel) -> Result<FolderAnswer, Stop>,
    pub folder_from_exe: fn(&Path, &Cancel) -> Result<ExeAnswer, Stop>,
    pub check: Arc<Check>,
    pub trial: Arc<Trial>,
    pub log: Arc<Log>,
    pub prepare: Prepare,
    pub reset: ResetWindowsFolder,
    pub winecfg: Winecfg,
    pub start: StartGame,
    /// The signed list and the versions the person kept; `None` without a config folder.
    pub updates: Option<Arc<Updates>>,
    pub look_up: Arc<LookUp>,
    pub install_build: Arc<InstallBuild>,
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
        let computer = Computer::this();
        let folders = Folders::from_environment();
        // The daily check follows the setting the window opens with and is held from the start
        // while a game of the chosen data folder runs.
        let updates = folders.as_ref().ok().and_then(|folders| {
            let loaded = Settings::load(&folders.config);
            open_updates(folders, &loaded.settings, |_| {})
                .inspect_err(|error| log(&format!("the update thread: {error}")))
                .ok()
        });
        Self {
            folders,
            home: std::env::home_dir(),
            portal: Portal::session(),
            exe_from_folder: find::exe_from_folder,
            folder_from_exe: find::folder_from_exe,
            check: Arc::new(move |needs: &Needs| hardware::check(&computer, needs)),
            trial: Arc::new(|| match sandbox::check() {
                Ok(()) => Sandbox::Works,
                Err(sandbox::Error::BubblewrapMissing) => Sandbox::BubblewrapMissing,
                Err(sandbox::Error::NamespacesForbidden { message }) => {
                    Sandbox::NamespacesForbidden { message }
                }
                // The start names what fails; the check cannot say more than that nobody tried.
                Err(_) => Sandbox::Untried,
            }),
            log,
            prepare: setup::prepare,
            reset: setup::reset_windows_folder,
            winecfg: setup::winecfg,
            start: |start, desktop, told| launch::start(start, desktop, told),
            updates,
            look_up: Arc::new(|build: &ListBuild, cancel: &fetch::Cancel| {
                engine_builds::Newest::default()
                    .look_up(build, cancel)
                    .cloned()
            }),
            install_build: Arc::new(engine_builds::install),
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
    let held = chosen.is_absolute() && launch::is_running(&chosen).unwrap_or(false);
    let lists = Lists::open(&folders.config);
    let started = if held {
        Updates::start_held(lists, &folders.config, None, daily, told)
    } else {
        Updates::start(lists, &folders.config, None, daily, told)
    };
    started.map(Arc::new)
}

/// The running connection. Dropping it ends its thread once the work under way is done.
#[derive(Debug)]
pub struct Launcher {
    sender: mpsc::Sender<Message>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Launcher {
    /// Opens the settings, starts the system check and shows the first screen through `show`,
    /// which gets every screen after it too. `show` is called on the launcher's own thread.
    ///
    /// # Errors
    ///
    /// The system refused a thread.
    pub fn start(parts: Parts, show: impl Fn(Screen) + Send + 'static) -> io::Result<Self> {
        let (sender, receiver) = mpsc::channel();
        let worker = Worker::new(parts, Box::new(show), sender.clone());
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

    /// The window came back to the front: whatever the person fixed meanwhile is looked at again.
    pub fn came_to_front(&self) {
        self.send(Message::Front);
    }

    /// The window is shown on a display of this size in pixels, which the preset is picked for.
    pub fn shown_on(&self, width: u32, height: u32) {
        self.send(Message::Display(Size { width, height }));
    }

    fn send(&self, message: Message) {
        deliver(&self.sender, message);
    }
}

impl Drop for Launcher {
    /// Ends the thread and waits for it, so the folders it claims are let go before this returns.
    fn drop(&mut self) {
        self.send(Message::Quit);
        if let Some(worker) = self.worker.take() {
            drop(worker.join());
        }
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
    Event(Event),
    Front,
    Chosen(Choice, Result<Option<PathBuf>, PortalError>),
    Found(u64, Found),
    Slow(u64),
    /// The system check's answer, and the parts of the first Play where the signed list names
    /// them.
    Checked(Report, Option<Vec<Download>>),
    /// The text of a log, by the number of the read; `None` where it could not be read.
    LogRead(u64, Option<LogLines>),
    /// The installed Protons the picker lists after the tested one.
    Protons(Vec<Build>),
    /// By the number of the judgement, a sentence for each extra folder the sandbox would refuse.
    FoldersJudged(u64, Vec<Option<String>>),
    /// What the job of this number tells.
    Job(u64, Told),
    Display(Size),
    /// What the data folder holds of the builds, by the number of the look.
    BuildsSeen(u64, Seen),
    /// By the number of the check, what a build's repository answered: the build's id, the
    /// repository asked, and its newest release or why there is none.
    LookedUp(
        u64,
        String,
        String,
        Result<engine_builds::Release, engine_builds::LookupError>,
    ),
    /// The check of this number has asked every repository.
    BuildsChecked(u64),
    /// What the install or removal of this number tells.
    BuildWorked(u64, Worked),
    Saves(u64, Box<saves::Answer>),
}

/// A part the first Play downloads: its size in bytes, and whether the data folder holds it whole.
#[derive(Clone, Copy)]
struct Download {
    part: setup::Part,
    size: u64,
    complete: bool,
}

/// Every package the first Play downloads for `files`, by the part of the setup it is. An
/// installed Proton is not among them: it is used where it lies; nor is larp's official release in
/// the place of a chosen build.
fn packages(files: &Files) -> Vec<(setup::Part, &fetch::Package)> {
    let Files {
        larp,
        build,
        proton,
        umu,
        sdl3,
        shader_compiler,
        runtime,
    } = files;
    let mut packages = vec![
        (setup::Part::Umu, umu),
        (setup::Part::ControllerSupport, sdl3),
        (setup::Part::ShaderCompiler, shader_compiler),
        (setup::Part::ProtonRuntime, runtime),
    ];
    if build.is_none() {
        packages.insert(0, (setup::Part::Larp, larp));
    }
    if let setup::Proton::Download(package) = proton {
        packages.push((setup::Part::Proton, package));
    }
    packages
}

/// A download's progress as a step of the window shows it.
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

/// An installed Proton the picker lists.
#[derive(Clone)]
struct Build {
    path: PathBuf,
    /// Why it cannot be picked.
    refused: Option<String>,
}

/// What the extra folders are judged on: what the sandbox would be given at the next start.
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
}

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

struct Worker {
    parts: Parts,
    show: Box<dyn Fn(Screen) + Send>,
    sender: mpsc::Sender<Message>,
    state: Option<State>,
    /// Why the settings could not be opened: blocks Play.
    state_problem: Option<Unopened>,
    /// Why the data folder the start found, or the one the person chose last, cannot be used.
    data_folder_problem: Option<String>,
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
    /// Which slots hold a path the person picked themselves.
    picked: [bool; 2],
    search: u64,
    cancel: Option<Cancel>,
    choosing: bool,
    check: CheckRun,
    report: Option<Report>,
    /// What Settings changes, as the person has it. The settings file gets it at each save.
    more: Settings,
    /// The part Settings opens on: the one it showed last, a section or Logs.
    settings_part: Page,
    /// The parts of the first Play as the last check counted them; `None` while the signed list
    /// names none.
    downloads: Option<Vec<Download>>,
    /// The bytes a part holds that a download brought in since the start without finishing it.
    held: Vec<(setup::Part, u64)>,
    /// The version of the Proton build the launcher was tested with.
    tested_proton: String,
    /// The larp releases the signed list names.
    larps: Vec<Larp>,
    /// The run logs on the Logs page, in its order.
    runs: Vec<PathBuf>,
    /// Counts the reads of a log; only the last one's text is shown.
    log_read: u64,
    /// The sandbox switch the last check that started was asked with.
    checked_sandbox_off: Option<bool>,
    /// The Proton build the last check that started was asked with.
    checked_proton: Option<Proton>,
    /// The card maker the last check that started was asked with.
    checked_maker: Option<CardMaker>,
    /// The card the system check last named: a later check that names none keeps it.
    known_card: Option<Card>,
    /// The installed Proton builds the person chose since the start, kept to choose again.
    installed_protons: Vec<PathBuf>,
    /// The installed GE-Protons found, newest first, then those chosen since the start.
    protons: Vec<Build>,
    /// A build the picker shows that cannot be picked, while the person looks at it.
    viewed_proton: Option<PathBuf>,
    /// Counts the judgements of the extra folders; only the last one's answer is taken.
    folders_judged: u64,
    /// What the extra folders were last judged on, and the answer once it came.
    extra_judged: Option<(FolderInputs, Option<Vec<Option<String>>>)>,
    updates: Option<Arc<Updates>>,
    /// The data folder whose game started outside the window, while the updates are held for it
    /// or the start of that game still holds the folders.
    external_game: Option<PathBuf>,
    /// When a game outside the window was first seen ended while its start still held the folders.
    letting_go: Option<Instant>,
    /// The job under way: the game from Play to its end, a reset of the Windows folder or winecfg.
    job: Option<Underway>,
    /// Counts the jobs; only the one under way is listened to.
    jobs: u64,
    /// How the last game ended or why the last Play failed, said until the next Play.
    after: Option<Stage>,
    /// The display the window is shown on.
    display: Option<Size>,
    /// What the last reset of the Windows folder kept.
    reset_done: Option<String>,
    /// Why the last reset or winecfg failed.
    tool_failure: Option<String>,
    /// The data folder's last judgement against the two game paths, with what it was judged on.
    judged: Option<(Judgement, Result<(), String>)>,
    /// The builds beside larp's official release: what is installed, found and under way.
    shelf: Shelf,
    saves: saves::Work,
}

/// What the data folder was judged on: the paths as they were at that moment.
#[derive(Clone, PartialEq, Eq)]
struct Judgement {
    data_folder: PathBuf,
    game_folder: PathBuf,
    game_exe: PathBuf,
}

/// A job under way, as far as the window shows it.
struct Underway {
    number: u64,
    kind: Kind,
    /// The data folder the job was judged on and uses: the launcher's own claim while it runs.
    data: DataFolder,
    /// The Proton the job began with: it goes on with it, whatever Settings hold since.
    proton: Proton,
    cancel: fetch::Cancel,
    getting: Gotten,
    /// The game's processes, once they run.
    started: Option<Started>,
    stopping: bool,
    status: Status,
    /// The largest count of shaders left seen since the start: it counts as 100% while larp names
    /// no total.
    most_shaders: u64,
    /// The game's sound does not reach the desktop, or the desktop's microphone the game.
    lost: BTreeSet<Lost>,
    /// Wine's settings window is open.
    open: bool,
    /// The person closed the window while the game ran: it closes once the game has ended.
    close_after: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Lost {
    Speakers,
    Microphone,
}

/// What the setup brings, step by step, and how fast it downloads.
#[derive(Default)]
struct Gotten {
    /// The name of the build that starts in larp's place, which its step shows.
    build: String,
    steps: Vec<(setup::Part, Step)>,
    /// The bytes of the plan still to download, and of them how many each part has.
    total: u64,
    planned: Vec<(setup::Part, u64)>,
    received: Vec<(setup::Part, u64)>,
    /// When the first byte came in.
    since: Option<Instant>,
}

/// A rate measured over less than this says nothing about the minutes left.
const RATE_AFTER: Duration = Duration::from_secs(2);

impl Gotten {
    fn take(&mut self, event: setup::Event) {
        use setup::Event;
        match event {
            Event::Plan(plan) => {
                self.total = plan.iter().map(|planned| planned.download).sum();
                self.planned = plan
                    .iter()
                    .map(|planned| (planned.part, planned.download))
                    .collect();
                self.steps = plan
                    .into_iter()
                    .map(|planned| {
                        let name = match planned.part {
                            setup::Part::Build => words::build_step(&self.build, &planned.version),
                            part => words::part_name(part, &planned.version),
                        };
                        let step = Step {
                            name,
                            progress: Progress::Waiting,
                        };
                        (planned.part, step)
                    })
                    .collect();
            }
            Event::Fetching { part, progress } => {
                let shown = progress_shown(progress);
                let received = match progress.step {
                    fetch::Step::Downloading | fetch::Step::Waiting => progress.done,
                    fetch::Step::Checking | fetch::Step::Unpacking => self.planned_of(part),
                };
                if received > 0 && self.since.is_none() {
                    self.since = Some(Instant::now());
                }
                self.received.retain(|(other, _)| *other != part);
                self.received
                    .push((part, received.min(self.planned_of(part))));
                self.set(part, shown);
            }
            Event::Preparing { part } => self.set(part, Progress::Preparing),
            Event::Done { part } => {
                self.received.retain(|(other, _)| *other != part);
                self.received.push((part, self.planned_of(part)));
                self.set(part, Progress::Done);
            }
        }
    }

    fn planned_of(&self, part: setup::Part) -> u64 {
        self.planned
            .iter()
            .find_map(|(planned, bytes)| (*planned == part).then_some(*bytes))
            .unwrap_or(0)
    }

    fn set(&mut self, part: setup::Part, progress: Progress) {
        if let Some((_, step)) = self.steps.iter_mut().find(|(planned, _)| *planned == part) {
            step.progress = progress;
        }
    }

    /// G0 above the list while anything is to be downloaded, with the minutes left once the rate
    /// says them.
    fn shown(&self) -> Getting {
        let received: u64 = self.received.iter().map(|(_, bytes)| bytes).sum();
        let left = self
            .since
            .and_then(|since| time_left(self.total, received, since.elapsed()));
        Getting {
            about: (self.total > 0).then(|| words::first_start(self.total, left)),
            steps: self.steps.iter().map(|(_, step)| step.clone()).collect(),
        }
    }
}

/// The time left at the rate `received` of `total` bytes took over `elapsed`, once there is
/// enough of both to say.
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

/// One check runs at a time; a reason to check again while it runs starts the next one after it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CheckRun {
    Idle,
    Running,
    RunningThenAgain,
}

impl Worker {
    fn new(parts: Parts, show: Box<dyn Fn(Screen) + Send>, sender: mpsc::Sender<Message>) -> Self {
        Self {
            updates: parts.updates.clone(),
            external_game: None,
            letting_go: None,
            job: None,
            jobs: 0,
            after: None,
            display: None,
            reset_done: None,
            tool_failure: None,
            judged: None,
            parts,
            show,
            sender,
            state: None,
            state_problem: None,
            data_folder_problem: None,
            recovered: None,
            unsaved: false,
            unsaved_spot: None,
            touched: false,
            screen: Screen::default(),
            shown: None,
            picked: [false; 2],
            search: 0,
            cancel: None,
            choosing: false,
            check: CheckRun::Idle,
            report: None,
            more: Settings::default(),
            settings_part: Page::Settings(Section::Proton),
            downloads: None,
            held: Vec::new(),
            tested_proton: String::new(),
            larps: Vec::new(),
            runs: Vec::new(),
            log_read: 0,
            checked_sandbox_off: None,
            checked_proton: None,
            checked_maker: None,
            known_card: None,
            installed_protons: Vec::new(),
            protons: Vec::new(),
            viewed_proton: None,
            folders_judged: 0,
            extra_judged: None,
            shelf: Shelf::default(),
            saves: saves::Work::default(),
        }
    }

    fn run(mut self, receiver: &mpsc::Receiver<Message>) {
        let current = |lists: &Lists| {
            let list = lists.current();
            (list.proton.version.clone(), list.larp.clone())
        };
        let listed = match (&self.updates, &self.parts.folders) {
            (Some(updates), _) => Some(updates.with_lists(current)),
            (None, Ok(folders)) => Some(current(&Lists::open(&folders.config))),
            (None, Err(_)) => None,
        };
        if let Some((proton, larps)) = listed {
            self.tested_proton = proton;
            self.larps = larps;
        }
        self.open_state();
        self.start_check();
        self.find_protons();
        self.look_at_builds();
        self.show();
        loop {
            let message = if self.external_game.is_some() {
                match receiver.recv_timeout(EXTERNAL_POLL) {
                    Ok(message) => message,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        self.watch_external_game();
                        self.show();
                        continue;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            } else {
                match receiver.recv() {
                    Ok(message) => message,
                    Err(_disconnected) => return,
                }
            };
            match message {
                Message::Quit => {
                    self.quit();
                    return;
                }
                Message::Event(event) => self.event(event),
                // Whatever the person installed, plugged in or fixed meanwhile.
                Message::Front => {
                    self.refresh_saves();
                    if self.state.is_none() {
                        self.open_state();
                    }
                    self.start_check();
                    self.find_protons();
                    self.look_at_builds();
                    self.extra_judged = None;
                    self.judged = None;
                }
                Message::Job(number, told) => self.told(number, told),
                Message::Saves(number, answer) => self.saves_answered(number, *answer),
                Message::BuildsSeen(look, seen) => self.builds_seen(look, seen),
                Message::LookedUp(check, id, repository, answer) => {
                    self.looked_up(check, id, repository, answer);
                }
                Message::BuildsChecked(check) => self.builds_checked(check),
                Message::BuildWorked(number, worked) => self.build_worked(number, worked),
                Message::Display(size) => self.display = Some(size),
                Message::Chosen(choice, answer) => self.chosen(choice, answer),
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
                            if let Slot::Searching { slow, .. } = slot {
                                *slow = true;
                            }
                        }
                    }
                }
                Message::Checked(report, downloads) => {
                    let maker_before = self.known_card.as_ref().and_then(CardMaker::of);
                    if let Some(card) = report.card.clone() {
                        self.known_card = Some(card);
                    }
                    // The maker of the card the game runs on, as last known: a check that names
                    // no card keeps the maker an earlier one named.
                    let maker = self.known_card.as_ref().and_then(CardMaker::of);
                    // The builds offered, and larp's release, follow the card's maker.
                    if maker != maker_before {
                        self.look_at_builds();
                    }
                    if let Some(updates) = &self.updates {
                        updates.set_maker(maker);
                    }
                    self.report = Some(report);
                    self.downloads = downloads;
                    let again = self.check == CheckRun::RunningThenAgain
                        || (self.checked_sandbox_off.is_some() && self.checked_maker != maker);
                    self.check = CheckRun::Idle;
                    if again {
                        self.start_check();
                    }
                }
                Message::LogRead(read, lines) => {
                    if read == self.log_read {
                        self.screen.logs.text = lines.map_or(LogText::Unreadable, LogText::Read);
                    }
                }
                Message::Protons(builds) => {
                    self.protons = builds;
                    if let Some(viewed) = &self.viewed_proton
                        && !self.protons.iter().any(|build| build.path == *viewed)
                    {
                        self.viewed_proton = None;
                    }
                }
                Message::FoldersJudged(judged, verdicts) => {
                    if judged == self.folders_judged
                        && let Some((_, answer)) = &mut self.extra_judged
                    {
                        *answer = Some(verdicts);
                    }
                }
            }
            self.show();
        }
    }

    fn log(&self, what: &str, error: &dyn Display) {
        (self.parts.log)(&format!("{what}: {error}"));
    }

    /// Claims the folders and reads the settings. A start that could not open them still shows
    /// the window, with the reason beside Play.
    fn open_state(&mut self) {
        let folders = match &self.parts.folders {
            Ok(folders) => folders.clone(),
            Err(error) => {
                self.log("the folders", error);
                self.state_problem = Some(Unopened::Other(words::folder_error(error)));
                return;
            }
        };
        // A start from outside the window holds the folders while its game runs: the window says so
        // instead of that another window is open. The window's own game holds that lock too.
        let chosen = Settings::load(&folders.config)
            .settings
            .data_folder
            .unwrap_or_else(|| folders.data.clone());
        let own_game = self
            .job
            .as_ref()
            .is_some_and(|job| job.kind == Kind::Game && job.data.is_at(&chosen));
        if !own_game && chosen.is_absolute() && launch::is_running(&chosen).unwrap_or(false) {
            if let Some(updates) = &self.updates {
                updates.game_started();
            }
            self.external_game = Some(chosen);
            self.letting_go = None;
            self.state_problem = Some(Unopened::Other(words::RUNNING_ELSEWHERE.to_owned()));
            if !self.touched {
                self.load(&Settings::load(&folders.config).settings);
            }
            return;
        }
        let game_job = self.job.as_ref().is_some_and(|job| job.kind == Kind::Game);
        let released = self.external_game.take().is_some();
        // A game outside the window ended: the one it watched, or the one its update check was held
        // for from the start.
        let held = self.updates.as_deref().is_some_and(Updates::is_held);
        let ended_outside = !game_job && (released || held);
        if ended_outside && let Some(updates) = &self.updates {
            updates.game_ended();
        }
        match State::open_holding(folders.clone(), self.held_data(&chosen)) {
            Ok(state) => {
                self.letting_go = None;
                self.state_problem = None;
                self.data_folder_problem = None;
                self.recovered = state
                    .recovered()
                    .map(|recovered| words::recovered(recovered, self.parts.home.as_deref()));
                if self.touched {
                    self.state = Some(state);
                    self.save();
                } else {
                    self.load(state.settings());
                    self.state = Some(state);
                }
            }
            Err(error) => {
                self.log("the settings", &error);
                if ended_outside
                    && matches!(
                        error,
                        StartError::ConfigInUse { .. } | StartError::DataInUse { .. }
                    )
                {
                    // The start of that game lets go of the folders once it has said how it ended.
                    let since = *self.letting_go.get_or_insert_with(Instant::now);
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
                    | StartError::GameNotChosen
                    | StartError::Unrecorded(_) => {
                        self.data_folder_problem = None;
                        Unopened::Other(sentence)
                    }
                });
                if !self.touched {
                    self.load(&Settings::load(&folders.config).settings);
                }
            }
        }
    }

    /// Lets go once the game started outside the window has ended, without waiting for the window
    /// to come back to the front.
    fn watch_external_game(&mut self) {
        let Some(chosen) = self.external_game.as_ref() else {
            return;
        };
        if launch::is_running(chosen).unwrap_or(false) {
            return;
        }
        self.open_state();
        if self.external_game.is_some() {
            return;
        }
        self.start_check();
        self.find_protons();
        self.extra_judged = None;
        self.judged = None;
    }

    /// Shows what the settings keep.
    fn load(&mut self, settings: &Settings) {
        let slot = |path: &Option<PathBuf>| match path {
            Some(path) => Slot::Filled {
                path: path.clone(),
                origin: Origin::Chosen,
            },
            None => Slot::Empty,
        };
        self.screen.folder = slot(&settings.game_folder);
        self.screen.exe = slot(&settings.game_exe);
        self.picked = [settings.game_folder.is_some(), settings.game_exe.is_some()];
        self.screen.allowed = [
            (Access::Sound, settings.sound),
            (Access::Controller, settings.controllers),
            (Access::Network, settings.network),
            (Access::Microphone, settings.microphone),
        ]
        .into_iter()
        .filter_map(|(access, on)| on.then_some(access))
        .collect::<BTreeSet<_>>();
        self.more = settings.clone();
        // Only the first screen of a start maximizes: the person may make the window smaller after.
        if self.shown.is_none() {
            self.screen.maximize = settings.start_maximized;
        }
        if let Proton::Installed { path, .. } = &settings.proton
            && !self.installed_protons.contains(path)
        {
            self.installed_protons.push(path.clone());
        }
    }

    /// Keeps the paths and switches on the screen, when the settings are open. A slot still waiting
    /// on the person or a search keeps the path it had.
    fn save(&mut self) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        let settled = |slot: &Slot| match slot {
            Slot::Typing { .. } | Slot::Searching { .. } | Slot::Several { .. } => None,
            Slot::Empty
            | Slot::NotFound
            | Slot::Refused { .. }
            | Slot::Filled { .. }
            | Slot::Told { .. } => Some(slot.path().map(Path::to_path_buf)),
        };
        let settings = state.settings_mut();
        if let Some(folder) = settled(&self.screen.folder) {
            settings.game_folder = folder;
        }
        if let Some(exe) = settled(&self.screen.exe) {
            settings.game_exe = exe;
        }
        let allowed = |access| self.screen.allowed.contains(&access);
        settings.sound = allowed(Access::Sound);
        settings.controllers = allowed(Access::Controller);
        settings.network = allowed(Access::Network);
        settings.microphone = allowed(Access::Microphone);
        let more = &self.more;
        settings.data_folder.clone_from(&more.data_folder);
        settings.extra_folders.clone_from(&more.extra_folders);
        settings.sandbox_off = more.sandbox_off;
        settings.profile_switches.clone_from(&more.profile_switches);
        settings.proton.clone_from(&more.proton);
        settings
            .wayland_driver_options
            .clone_from(&more.wayland_driver_options);
        settings.hdr = more.hdr;
        settings.ntsync = more.ntsync;
        settings.extra_variables.clone_from(&more.extra_variables);
        settings.daily_update_check = more.daily_update_check;
        settings.interface_size = more.interface_size;
        settings.start_maximized = more.start_maximized;
        settings.build.clone_from(&more.build);
        settings.warned_builds.clone_from(&more.warned_builds);
        // A change of Settings names its control after this.
        self.unsaved_spot = None;
        match state.save() {
            Ok(()) => {
                self.unsaved = false;
                self.recovered = None;
            }
            Err(error) => {
                self.log("saving the settings", &error);
                self.unsaved = true;
            }
        }
    }

    fn sandbox_off(&self) -> bool {
        self.more.sandbox_off
    }

    fn start_check(&mut self) {
        if self.check != CheckRun::Idle {
            self.check = CheckRun::RunningThenAgain;
            return;
        }
        self.check = CheckRun::Running;
        let sandbox_off = self.sandbox_off();
        self.checked_sandbox_off = Some(sandbox_off);
        self.checked_proton = Some(self.more.proton.clone());
        self.checked_maker = self.known_card.as_ref().and_then(CardMaker::of);
        let data_folder = match (&self.state, &self.parts.folders) {
            (Some(state), _) => state.data_folder().to_path_buf(),
            (None, Ok(folders)) => folders.data.clone(),
            (None, Err(_)) => PathBuf::from("/"),
        };
        let (ask, trial) = (Arc::clone(&self.parts.check), Arc::clone(&self.parts.trial));
        let sender = self.sender.clone();
        // The card of the last check picks larp's release, whose size the space is judged on.
        let card = self.known_card.clone();
        let (updates, proton, hdr, build) = (
            self.updates.clone(),
            self.more.proton.clone(),
            self.more.hdr,
            self.more.build.clone(),
        );
        self.spawn("check", move || {
            // What the first Play gets: the chosen build where it is installed, else larp's own.
            let for_start = |updates: &Updates, card: Option<&Card>, data_folder: &Path| {
                let files = Files::for_start(updates, card, &proton).ok()?;
                let official = files.clone();
                Some(
                    files
                        .choose_build(updates, data_folder, build.as_deref())
                        .unwrap_or(official),
                )
            };
            let files = updates
                .as_ref()
                .and_then(|updates| for_start(updates, card.as_ref(), &data_folder));
            let to_download = files
                .as_ref()
                .map_or(0, |files| setup::space_needed(&data_folder, files));
            let needs = Needs {
                sandbox: if sandbox_off { Sandbox::Off } else { trial() },
                data_folder,
                to_download,
                for_shaders: hardware::SHADER_SPACE,
                hdr,
            };
            let report = ask(&needs);
            // The card this check found picks larp's release, so a larp that differs by card
            // maker is counted from the first answer; a check that names no card keeps the one an
            // earlier check named, as Play does.
            let card = report.card.as_ref().or(card.as_ref());
            let downloads = updates
                .as_ref()
                .and_then(|updates| for_start(updates, card, &needs.data_folder))
                .map(|files| {
                    packages(&files)
                        .into_iter()
                        .map(|(part, package)| Download {
                            part,
                            size: package.size,
                            complete: fetch::is_complete(&needs.data_folder, package),
                        })
                        .collect()
                });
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
        match event {
            Event::ChooseFolder => self.choose(Choice::Slot(Which::Folder)),
            Event::ChooseExe => self.choose(Choice::Slot(Which::Exe)),
            Event::ChooseDataFolder => self.choose(Choice::DataFolder),
            Event::AddExtraFolder => self.choose(Choice::ExtraFolder),
            Event::Typed(which, path) => self.pick(which, path),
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
            Event::Back => self.open(Page::Main),
            Event::OpenBuilds => self.open(Page::Builds),
            Event::OpenMods => self.open(Page::Mods),
            Event::OpenSaves => {
                self.current_saves();
                self.open(Page::Saves);
            }
            Event::Saves(request, action) => self.save_action(request, action),
            Event::OpenLogs => self.open(Page::Logs),
            Event::PickLog(index) => self.read_log(index),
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
                    Section::InterfaceSize => {
                        self.more.reset(Part::InterfaceSize);
                        self.changed(spot);
                    }
                    Section::StartMaximized => {
                        self.more.reset(Part::StartMaximized);
                        self.changed(spot);
                    }
                    // Later rows bring these parts, and with them what they recommend.
                    Section::Graphics
                    | Section::Sources
                    | Section::Storage
                    | Section::KeyBindings
                    | Section::ReleaseNotes
                    | Section::AddToSteam => {}
                    Section::Proton => {
                        self.more.reset(Part::Proton);
                        self.viewed_proton = None;
                        self.changed(spot);
                    }
                    Section::Folders => {
                        // The data folder in use stays until the recommended one is judged.
                        let in_use = self.more.data_folder.clone();
                        self.more.reset(Part::Folders);
                        let recommended = std::mem::replace(&mut self.more.data_folder, in_use);
                        self.changed(spot);
                        if recommended != self.more.data_folder {
                            self.change_data_folder(recommended);
                        }
                    }
                    Section::Updates => {
                        self.more.reset(Part::Updates);
                        self.changed(spot);
                    }
                    Section::Advanced => {
                        self.more.reset(Part::Advanced);
                        self.more.profile_switches.clear();
                        self.changed(spot);
                    }
                }
            }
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
            Event::AddVariable(Variable { name, value }) => {
                // The window refuses these first; one that gets here anyway is not kept.
                if Setting::new(&name, &value).is_ok() {
                    self.more.extra_variables.insert(name, value);
                    self.changed(Spot::Variables);
                }
            }
            Event::RemoveVariable(index) => {
                let name = self.more.extra_variables.keys().nth(index).cloned();
                if let Some(name) = name {
                    self.more.extra_variables.remove(&name);
                    self.changed(Spot::Variables);
                }
            }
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
            Event::Play => self.begin(Kind::Game),
            Event::ResetWindowsFolder => self.begin(Kind::Reset),
            Event::OpenWinecfg => self.begin(Kind::Winecfg),
            Event::Stop => self.stop(),
            Event::StopAndClose => match &mut self.job {
                Some(job) if job.started.is_some() => {
                    job.close_after = true;
                    self.stop();
                }
                // The game ended meanwhile, or never started.
                Some(_) | None => self.screen.close = true,
            },
            Event::CancelGetting => {
                if let Some(job) = &self.job {
                    job.cancel.cancel();
                }
            }
            Event::ChooseBuild(index) => self.choose_build(index),
            Event::InstallBuild(index, warned) => self.install_build(index, warned),
            Event::RemoveBuild(index) => self.remove_build(index),
            Event::CheckBuilds => self.check_builds(),
            Event::CancelBuild => self.cancel_build(),
            Event::OpenBuildSheet => self.open_build_sheet(),
            Event::CloseBuildSheet => self.close_build_sheet(),
            // Later rows connect these.
            Event::PickProfile(_)
            | Event::CopyReport
            | Event::OpenFullLog
            | Event::CheckUpdates
            | Event::PickProfileSetting(..) => {}
        }
    }

    /// Brings `page` to the front. Settings remembers the part it shows, Logs lists the starts
    /// anew, a build that cannot be picked is shown only while the person looks at it, and the
    /// build sheet over Play closes.
    fn open(&mut self, page: Page) {
        self.viewed_proton = None;
        self.close_build_sheet();
        if matches!(page, Page::Settings(_) | Page::Logs) {
            self.settings_part = page;
        }
        self.screen.page = page;
        if page == Page::Logs {
            self.list_logs();
        }
    }

    /// What a setup tells about a part of the first Play: the bytes it holds so far, and that it
    /// is there once it is done.
    fn count(&mut self, event: &setup::Event) {
        let (part, bytes) = match event {
            setup::Event::Fetching { part, progress } => match progress.step {
                fetch::Step::Downloading | fetch::Step::Waiting => (*part, progress.done),
                // Every byte is in: only the check and the unpacking are left.
                fetch::Step::Checking | fetch::Step::Unpacking => (*part, u64::MAX),
            },
            setup::Event::Done { part } => {
                let done = self.downloads.iter_mut().flatten();
                for download in done.filter(|download| download.part == *part) {
                    download.complete = true;
                }
                return;
            }
            setup::Event::Plan(_) | setup::Event::Preparing { .. } => return,
        };
        self.held.retain(|(other, _)| *other != part);
        self.held.push((part, bytes));
    }

    /// Whether what `job` tells about a part is about the part the stars count. The job fills the
    /// data folder it began in and runs the Proton it began with: its parts are another folder's
    /// once the person changed the data folder, and its Proton is another one's once they picked
    /// another.
    fn counts(&self, job: &Underway, event: &setup::Event) -> bool {
        let about_proton = matches!(
            event,
            setup::Event::Fetching {
                part: setup::Part::Proton,
                ..
            } | setup::Event::Done {
                part: setup::Part::Proton
            }
        );
        self.data_folder().as_deref() == Some(job.data.path())
            && (!about_proton || same_build(&job.proton, &self.more.proton))
    }

    /// How far the computer is from the first game: the check's verdict, and of every part the
    /// first Play downloads the bytes that are on the computer.
    fn readiness(&self) -> Readiness {
        let checked = self
            .report
            .as_ref()
            .is_some_and(|report| !report.problems.iter().any(Problem::blocks));
        let held = |part: setup::Part| {
            self.held
                .iter()
                .find_map(|(other, bytes)| (*other == part).then_some(*bytes))
                .unwrap_or(0)
        };
        let downloads = self.downloads.iter().flatten();
        let (have, total) = downloads.fold((0_u64, 0_u64), |(have, total), download| {
            let there = if download.complete {
                download.size
            } else {
                held(download.part).min(download.size)
            };
            (
                have.saturating_add(there),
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
    fn begin(&mut self, kind: Kind) {
        if self.job.is_some() || self.ready_to_begin(kind).is_some() {
            return;
        }
        let Some(updates) = self.updates.clone() else {
            return;
        };
        let home = self.parts.home.clone();
        let Some((config, person_home)) = self
            .parts
            .folders
            .as_ref()
            .ok()
            .map(|folders| folders.config.clone())
            .zip(home)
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
                (self.parts.log)(&format!("the data folder: {error}"));
                let sentence = words::start_error(&error, self.parts.home.as_deref());
                self.judged = None;
                self.refused(kind, sentence);
                return;
            }
        };
        if kind == Kind::Game && matches!(launch::is_running(data.path()), Ok(true)) {
            self.refused(kind, words::ALREADY_RUNNING.to_owned());
            return;
        }
        let settings = state.settings().clone();
        let card = self.known_card.as_ref();
        if kind == Kind::Game {
            // No list is taken and no host asked from here until the game has ended, so the files
            // chosen below are the ones the start records.
            updates.game_started();
        }
        let chosen = settings.build.as_deref();
        let files =
            Files::for_start(&updates, card, &settings.proton).and_then(|files| match kind {
                Kind::Game => files.choose_build(&updates, data.path(), chosen),
                // The tools start no build: a chosen one that is gone leaves them larp's own.
                Kind::Reset | Kind::Winecfg => {
                    let official = files.clone();
                    Ok(files
                        .choose_build(&updates, data.path(), chosen)
                        .unwrap_or(official))
                }
            });
        let files = match files {
            Ok(files) => files,
            Err(error) => {
                (self.parts.log)(&format!("the files of the start: {error}"));
                let maker = card.map(|card| card.maker);
                if kind == Kind::Game {
                    updates.game_ended();
                }
                self.refused(kind, words::files_error(&error, maker));
                // The chosen build's files may have gone from the disk: show its card as it is.
                self.look_at_builds();
                return;
            }
        };
        let saves = if kind == Kind::Game {
            self.after = None;
            let saves = match crate::engine::saves::Saves::open(data.clone(), &settings) {
                Ok(saves) => saves,
                Err(error) => {
                    updates.game_ended();
                    self.log("the saves", &error);
                    self.refused(kind, saves::problem(&error).to_owned());
                    self.refresh_saves();
                    return;
                }
            };
            if !self.starting_game(saves.id()) {
                updates.game_ended();
                return;
            }
            // The makers' repositories are asked only while no game runs.
            self.stop_build_check();
            Some(saves)
        } else {
            self.reset_done = None;
            self.tool_failure = None;
            None
        };
        let getting = Gotten {
            build: files
                .build
                .as_ref()
                .map_or_else(String::new, |build| self.build_name(&build.id)),
            ..Gotten::default()
        };
        self.jobs = self.jobs.wrapping_add(1);
        let cancel = fetch::Cancel::default();
        let proton = settings.proton.clone();
        let job = Job {
            number: self.jobs,
            kind,
            data: data.clone(),
            saves,
            files,
            host: Host {
                person_home,
                config,
            },
            cancel: cancel.clone(),
            extra: settings
                .extra_folders
                .iter()
                .map(|folder| folder.path.clone())
                .collect(),
            settings,
            report: self.report.clone().map(|mut report| {
                report.card.clone_from(&self.known_card);
                report
            }),
            display: self.display,
            updates,
            calls: Calls {
                prepare: self.parts.prepare,
                reset: self.parts.reset,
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
            proton,
            cancel,
            getting,
            started: None,
            stopping: false,
            status: Status::default(),
            most_shaders: 0,
            lost: BTreeSet::new(),
            open: false,
            close_after: false,
        });
        let name = match kind {
            Kind::Game => "game",
            Kind::Reset => "reset",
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
            self.refused(kind, words::FAULT.to_owned());
        }
    }

    /// Says why a job did not begin: beside Play for the game, beside RESET for the others.
    fn refused(&mut self, kind: Kind, sentence: String) {
        match kind {
            Kind::Game => self.after = Some(Stage::Failed(sentence)),
            Kind::Reset | Kind::Winecfg => self.tool_failure = Some(sentence),
        }
    }

    /// Why a job of this kind cannot begin now, in the sentence the window shows for it; `None`
    /// once both game paths are there and nothing stands in the way.
    fn ready_to_begin(&self, kind: Kind) -> Option<String> {
        if let Some(missing) = crate::ui::view::missing_file(&self.screen) {
            return Some(missing.to_owned());
        }
        if let Some(job) = &self.job {
            return Some(match (job.kind, job.started.is_some(), job.open) {
                (Kind::Game, true, _) => words::ALREADY_RUNNING.to_owned(),
                (Kind::Winecfg, _, true) => words::WINECFG_OPEN.to_owned(),
                (Kind::Reset, ..) => words::WINDOWS_FOLDER.to_owned(),
                (Kind::Game | Kind::Winecfg, ..) => "Getting ready.".to_owned(),
            });
        }
        match self.stage_before_play() {
            Some(Stage::Blocked(sentence)) => return Some(sentence),
            Some(Stage::Checking) => return Some("Checking your computer.".to_owned()),
            Some(Stage::CheckingSaves) => return Some("Checking your saves.".to_owned()),
            _ => {}
        }
        if kind == Kind::Game {
            return None;
        }
        // The tools write into the data folder only once it was judged against both paths.
        match &self.judged {
            Some((_, Ok(()))) => None,
            Some((_, Err(sentence))) => Some(sentence.clone()),
            None => Some("Checking your computer.".to_owned()),
        }
    }

    /// Stops the game beside the window; the screen says R7 until its processes have ended.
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
    fn told(&mut self, number: u64, told: Told) {
        let Some(job) = self.job.as_ref().filter(|job| job.number == number) else {
            return;
        };
        if let Told::Setup(event) = &told
            && self.counts(job, event)
        {
            self.count(event);
        }
        let Some(job) = self.job.as_mut() else {
            return;
        };
        match told {
            Told::Setup(event) => {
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
            Told::Started(started) => job.started = Some(started),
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
                if let Some(shaders) = status.shaders {
                    job.most_shaders = job.most_shaders.max(shaders.left);
                }
                job.status = status;
            }
            Told::Ended(outcome, notice) => {
                let ending = match outcome.ending.verdict {
                    Verdict::Stopped => match &outcome.breach {
                        Some(breach) => Stage::Advised(words::breach(breach).to_owned()),
                        None => Stage::Stopped,
                    },
                    Verdict::Ended => Stage::Closed,
                    Verdict::Crashed(_) => Stage::Crashed(outcome.ending.last_lines),
                };
                self.ended(ending, notice);
            }
            Told::Failed(sentence) => {
                let kind = job.kind;
                let current = kind != Kind::Game || self.game_failure();
                self.finish();
                if current {
                    self.refused(kind, sentence);
                }
            }
            Told::Reset(kept) => {
                self.reset_done = Some(words::reset_done(&kept));
                self.finish();
            }
            Told::Closed => self.finish(),
        }
    }

    /// The game's job ended: its ending shows unless the title or data folder no longer
    /// matches, while a changed build or exe keeps the ending and resets the saves view.
    fn ended(&mut self, ending: Stage, notice: Option<String>) {
        match self.game_backup(notice) {
            saves::GameEnd::Bound | saves::GameEnd::EndingOnly => self.after = Some(ending),
            saves::GameEnd::Dropped => {}
        }
        self.finish();
    }

    /// The job under way has ended.
    fn finish(&mut self) {
        let Some(job) = self.job.take() else {
            return;
        };
        if job.kind == Kind::Game
            && let Some(updates) = &self.updates
        {
            updates.game_ended();
        }
        if job.close_after {
            self.screen.close = true;
        }
    }

    /// The window is gone: the game it started ends with it, and so does anything getting ready.
    fn quit(&mut self) {
        self.finish_saves();
        if let Some(job) = &self.job {
            job.cancel.cancel();
            if let Some(started) = &job.started
                && let Err(error) = started.stopper.stop()
            {
                self.log("stopping the game", &error);
            }
        }
    }

    /// A change in Settings, made with the control at `spot`: kept like the others.
    fn changed(&mut self, spot: Spot) {
        self.touched = true;
        self.save();
        self.unsaved_spot = self.unsaved.then_some(spot);
        // The sandbox's own conditions, the Proton build's size and what is still to download are
        // asked again when what the check judges changed.
        if Some(self.sandbox_off()) != self.checked_sandbox_off
            || self
                .checked_proton
                .as_ref()
                .is_some_and(|checked| checked != &self.more.proton)
        {
            self.start_check();
        }
    }

    /// Picks the build at `index` of the Proton section's list. One that cannot be picked is shown
    /// with why, and the one in use stays.
    fn pick_proton(&mut self, index: usize) {
        let proton = match index.checked_sub(1) {
            None => Proton::tested(),
            Some(index) => match self.builds().get(index) {
                Some(Build {
                    path,
                    refused: Some(_),
                }) => {
                    self.viewed_proton = Some(path.clone());
                    return;
                }
                Some(Build {
                    path,
                    refused: None,
                }) => Proton::installed(path.clone()),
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
            self.more.proton = proton;
            self.changed(Spot::ProtonVersion);
        }
    }

    /// The installed Protons in the order the Proton section lists them after the tested one: those
    /// found, then those chosen since the start that were not.
    fn builds(&self) -> Vec<Build> {
        let mut builds = self.protons.clone();
        for path in &self.installed_protons {
            if !builds.iter().any(|build| build.path == *path) {
                builds.push(Build {
                    path: path.clone(),
                    refused: None,
                });
            }
        }
        builds
    }

    /// Looks beside the window for the GE-Protons installed for Steam, and judges the ones chosen
    /// since the start as the start would.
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
                        let refused =
                            setup::check_installed_proton(&path)
                                .err()
                                .and_then(|refused| {
                                    words::refused_proton(&refused, &folder_name(&path))
                                });
                        builds.push(Build { path, refused });
                    }
                }
            }
            deliver(&sender, Message::Protons(builds));
        });
    }

    /// Tries `chosen` as the data folder, `None` for the recommended one: the settings name it, and
    /// `engine/state` judges it as at a start. A refused folder leaves the one in use, with why
    /// beside the data folder's row.
    fn change_data_folder(&mut self, chosen: Option<PathBuf>) {
        let Ok(folders) = self.parts.folders.as_ref().map(Folders::clone) else {
            return;
        };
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
        let in_use = self.more.data_folder.clone();
        // Written while this launcher holds the settings, or while nobody does after a start that
        // was refused for its data folder alone; dropping the state lets the choice be claimed. A
        // file that cannot be read is moved aside by the save, never written over.
        let written = match self.state.take() {
            Some(mut state) => {
                state.settings_mut().data_folder.clone_from(&chosen);
                match state.save() {
                    Ok(()) => Some(state.settings().clone()),
                    Err(error) => {
                        self.log("saving the settings", &error);
                        state.settings_mut().data_folder.clone_from(&in_use);
                        self.state = Some(state);
                        self.data_folder_problem = Some(words::DATA_FOLDER_NOT_SAVED.to_owned());
                        None
                    }
                }
            }
            None if matches!(self.state_problem, Some(Unopened::DataFolder(_))) => {
                let mut settings = Settings::load(&folders.config).settings;
                settings.data_folder.clone_from(&chosen);
                match settings.save(&folders.config) {
                    Ok(()) => Some(settings),
                    Err(error) => {
                        self.log("saving the settings", &error);
                        self.data_folder_problem = Some(words::DATA_FOLDER_NOT_SAVED.to_owned());
                        None
                    }
                }
            }
            None => None,
        };
        let Some(mut settings) = written else {
            return;
        };
        let path = chosen.as_deref().unwrap_or(&folders.data);
        match State::open_holding(folders.clone(), self.held_data(path)) {
            Ok(state) => {
                self.state = Some(state);
                self.state_problem = None;
                self.data_folder_problem = None;
                // Bytes a download held and what the last check counted belong to the old folder.
                self.held.clear();
                self.downloads = None;
                self.more.data_folder = chosen;
                // Saves the choice; State::judge records the folder as used and claims it once both
                // game paths are set.
                self.save();
            }
            Err(error) => {
                self.log("the data folder chosen", &error);
                let refused = words::start_error(&error, self.parts.home.as_deref());
                settings.data_folder = in_use;
                if let Err(error) = settings.save(&folders.config) {
                    self.log("saving the settings", &error);
                }
                self.open_state();
                self.data_folder_problem = Some(refused);
            }
        }
        // The space, the folders and the builds of the data folder in use are looked at again.
        self.start_check();
        self.look_at_builds();
    }

    /// Lists the run logs and reads the newest.
    fn list_logs(&mut self) {
        // Without a home folder there is no data folder to look in.
        let runs = match self.data_folder().map(|folder| state::past_runs(&folder)) {
            None => Vec::new(),
            Some(Ok(runs)) => runs,
            Some(Err(error)) => {
                self.log("the run logs", &error);
                Vec::new()
            }
        };
        self.screen.logs.runs = runs
            .iter()
            .map(|run| Run {
                started: run.started,
                // Nothing records how a run ended yet.
                ending: None,
            })
            .collect();
        self.runs = runs.into_iter().map(|run| run.path).collect();
        self.read_log(0);
    }

    /// Reads the log at `index` of the list beside the window, and shows it once it is read.
    fn read_log(&mut self, index: usize) {
        self.log_read = self.log_read.wrapping_add(1);
        let Some(path) = self.runs.get(index).cloned() else {
            self.screen.logs.chosen = 0;
            self.screen.logs.text = LogText::None;
            return;
        };
        self.screen.logs.chosen = index;
        self.screen.logs.text = LogText::Reading;
        let (read, sender, log) = (
            self.log_read,
            self.sender.clone(),
            Arc::clone(&self.parts.log),
        );
        self.spawn("log reader", move || {
            let lines = match log_end(&path) {
                Ok(text) => Some(LogLines::new(text)),
                Err(error) => {
                    log(&format!("reading {}: {error}", path.display()));
                    None
                }
            };
            deliver(&sender, Message::LogRead(read, lines));
        });
    }

    fn data_folder(&self) -> Option<PathBuf> {
        match (&self.state, &self.parts.folders) {
            (Some(state), _) => Some(state.data_folder().to_path_buf()),
            (None, Ok(folders)) => Some(folders.data.clone()),
            (None, Err(_)) => None,
        }
    }

    /// Settings as `more` holds them.
    fn more_shown(&self) -> More {
        let settings = &self.more;
        let recommended = |part: Part| {
            let mut recommended = settings.clone();
            recommended.reset(part);
            if part == Part::Advanced {
                recommended.profile_switches.clear();
            }
            recommended == *settings
        };
        let option = |name: &str| {
            settings
                .wayland_driver_options
                .get(name)
                .map(String::as_str)
        };
        let listed = self.builds();
        let installed = listed.iter().map(|build| ProtonBuild {
            name: folder_name(&build.path),
            refused: build.refused.clone(),
        });
        let builds: Vec<ProtonBuild> = [ProtonBuild {
            name: self.tested_proton.clone(),
            refused: None,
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
        // The versions the signed list names for this computer's card, and the Proton in use.
        let proton_version = builds.get(in_use).map(|build| build.name.clone());
        let card_maker = self
            .report
            .as_ref()
            .and_then(|report| report.card.as_ref())
            .and_then(|card| match card.maker {
                Maker::Amd => Some(CardMaker::Amd),
                Maker::Nvidia => Some(CardMaker::Nvidia),
                Maker::Intel => Some(CardMaker::Intel),
                Maker::Other => None,
            });
        let larp_version =
            Larp::for_card(&self.larps, System::Linux, card_maker).map(|larp| larp.version.clone());
        let verdicts = self.extra_verdicts();
        More {
            proton: shown::ProtonSettings {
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
                variables: settings
                    .extra_variables
                    .iter()
                    .map(|(name, value)| Variable {
                        name: name.clone(),
                        value: value.clone(),
                    })
                    .collect(),
                changed: !recommended(Part::Proton),
                unavailable: self.ready_to_begin(Kind::Reset),
                reset_done: self.reset_done.clone(),
                failure: self.tool_failure.clone(),
            },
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
            },
            updates: shown::UpdateSettings {
                larp: larp_version,
                proton: proton_version,
                daily: settings.daily_update_check,
                changed: !recommended(Part::Updates),
                ..shown::UpdateSettings::default()
            },
            advanced: shown::AdvancedSettings {
                sandbox_off: settings.sandbox_off,
                // The picture profile's settings come with the presets.
                profile: Vec::new(),
                changed: !recommended(Part::Advanced),
            },
            window: shown::WindowSettings {
                interface_size: shown::interface_size_near(settings.interface_size),
                start_maximized: settings.start_maximized,
                size_changed: !recommended(Part::InterfaceSize),
                maximized_changed: !recommended(Part::StartMaximized),
            },
            unsaved: self.unsaved_spot,
        }
    }

    /// The data folder the Folders page names: the one in use, or the one chosen while none is.
    fn shown_data_folder(&self) -> Option<PathBuf> {
        match (&self.state, &self.more.data_folder) {
            (None, Some(chosen)) => Some(chosen.clone()),
            _ => self.data_folder(),
        }
    }

    /// What the extra folders are judged on now; `None` where nothing would show them to a game.
    fn folder_inputs(&self) -> Option<FolderInputs> {
        let settings = &self.more;
        if settings.sandbox_off || settings.extra_folders.is_empty() {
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
            game: [self.screen.folder.path(), self.screen.exe.path()]
                .into_iter()
                .flatten()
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
        })
    }

    /// Judges the extra folders beside the window, as the sandbox would at the start, whenever
    /// what it would be given differs from what they were judged on.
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
        self.extra_judged = Some((inputs.clone(), None));
        let (judged, sender, log) = (
            self.folders_judged,
            self.sender.clone(),
            Arc::clone(&self.parts.log),
        );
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

    fn person_picked(&mut self, which: Which) -> &mut bool {
        match which {
            Which::Folder => &mut self.picked[0],
            Which::Exe => &mut self.picked[1],
        }
    }

    /// Opens the desktop's window to choose in, beside the launcher's, in the folder the path it
    /// chooses lies in now.
    fn choose(&mut self, choice: Choice) {
        if self.choosing {
            return;
        }
        self.choosing = true;
        let now = match choice {
            Choice::Slot(which) => self.slot(which).path().map(Path::to_path_buf),
            Choice::DataFolder => self.shown_data_folder(),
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
        self.spawn("chooser", move || {
            let answer = portal.choose(choice, start_in.as_deref());
            deliver(&sender, Message::Chosen(choice, answer));
        });
    }

    fn chosen(&mut self, choice: Choice, answer: Result<Option<PathBuf>, PortalError>) {
        self.choosing = false;
        match (choice, answer) {
            (_, Ok(None)) => {}
            (Choice::Slot(which), Ok(Some(path))) => self.pick(which, path),
            (Choice::DataFolder, Ok(Some(path))) => self.change_data_folder(Some(path)),
            (Choice::ExtraFolder, Ok(Some(path))) => {
                if !self
                    .more
                    .extra_folders
                    .iter()
                    .any(|folder| folder.path == path)
                {
                    self.more.extra_folders.push(ExtraFolder::new(path, false));
                    self.changed(Spot::ExtraFolders);
                }
            }
            (Choice::Slot(which), Err(error)) => {
                self.log("the desktop's window to choose in", &error);
                let package = self.report.as_ref().and_then(|report| {
                    report.problems.iter().find_map(|problem| match problem {
                        Problem::NoDesktopPortal { package } => *package,
                        _ => None,
                    })
                });
                *self.slot(which) = Slot::Typing {
                    sentence: words::no_portal(package),
                };
            }
            // The Folders page has no box to type a path in; the system check names the portal
            // that is missing beside Play.
            (Choice::DataFolder | Choice::ExtraFolder, Err(error)) => {
                self.log("the desktop's window to choose in", &error);
            }
        }
    }

    /// Starts the search from a path the person picked; one still under way is dropped.
    fn pick(&mut self, which: Which, path: PathBuf) {
        self.touched = true;
        *self.person_picked(which) = true;
        self.search(which, path, false);
    }

    fn search(&mut self, which: Which, path: PathBuf, from_list: bool) {
        if let Some(cancel) = self.cancel.take() {
            cancel.stop();
            // The dropped search's answer is not taken: it carries an older number. A path the
            // person picked stays theirs, unsearched; one picked from a list goes with its search.
            for (slot, picked) in [
                (&mut self.screen.folder, self.picked[0]),
                (&mut self.screen.exe, self.picked[1]),
            ] {
                if let Slot::Searching { path, .. } = slot {
                    *slot = if picked {
                        Slot::Filled {
                            path: std::mem::take(path),
                            origin: Origin::Chosen,
                        }
                    } else {
                        Slot::Empty
                    };
                }
            }
        }
        self.search += 1;
        let search = self.search;
        let cancel = Cancel::new();
        self.cancel = Some(cancel.clone());
        *self.slot(which) = Slot::Searching {
            path: path.clone(),
            slow: false,
        };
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
        self.touched = true;
        *self.person_picked(which) = false;
        match origin {
            Some(origin) => {
                *self.slot(which) = Slot::Filled { path, origin };
                self.save();
            }
            // A game folder from those below the pick: its exe is still to be found.
            None => self.search(which, path, true),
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
                let origin = match how {
                    GameFolderHow::Picked if !from_list => Origin::Chosen,
                    GameFolderHow::Picked | GameFolderHow::Below => Origin::FoundBelow,
                };
                self.screen.folder = if stopped && how == GameFolderHow::Below {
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
                    }
                } else if !exe.problems.is_empty() {
                    Slot::Refused {
                        path: None,
                        sentence: words::UNREADABLE_NEARBY.to_owned(),
                    }
                } else {
                    Slot::NotFound
                };
                self.fill_other(Which::Exe, found, stopped, words::SEVERAL_EXES, nothing);
            }
            FolderOutcome::Several(folders) => {
                self.screen.folder = Slot::Several {
                    path: Some(picked),
                    sentence: words::SEVERAL_FOLDERS.to_owned(),
                    matches: folders
                        .into_iter()
                        .map(|path| Match { path, origin: None })
                        .collect(),
                };
                self.forget_found(Which::Exe);
            }
            FolderOutcome::NotAGameFolder => {
                self.screen.folder = Slot::Refused {
                    path: Some(picked),
                    sentence: if stopped {
                        words::stopped_without_match(Which::Folder)
                    } else {
                        words::NO_GAME_FOLDER.to_owned()
                    },
                };
                self.forget_found(Which::Exe);
            }
            FolderOutcome::Config(problem) => {
                self.log("the game folder's config", &problem);
                self.screen.folder = Slot::Told {
                    path: picked,
                    sentence: words::UNREADABLE_CONFIG.to_owned(),
                };
                self.forget_found(Which::Exe);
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
        self.screen.exe = Slot::Filled {
            path: picked,
            origin: Origin::Chosen,
        };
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
            }
        } else if !answer.problems.is_empty() {
            Slot::Refused {
                path: None,
                sentence: words::UNREADABLE_NEARBY.to_owned(),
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
    }

    /// Puts what a search found into the slot it did not start from. A path the person picked
    /// there stays when nothing was found: two picks by hand make a pair as well.
    fn fill_other(
        &mut self,
        which: Which,
        found: Vec<Match>,
        stopped: bool,
        several: &str,
        nothing: Slot,
    ) {
        // A list or a box to type in is a choice the person is still making there.
        let kept = (*self.person_picked(which) && self.slot(which).path().is_some())
            || matches!(self.slot(which), Slot::Several { .. } | Slot::Typing { .. });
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
                if kept {
                    return;
                }
                nothing
            }
            Err(matches) => Slot::Several {
                path: None,
                sentence: several.to_owned(),
                matches,
            },
        };
        *self.person_picked(which) = false;
        *self.slot(which) = next;
    }

    fn refuse(&mut self, which: Which, picked: PathBuf, stop: &Stop) {
        self.log("the search", stop);
        if let Some(sentence) = words::stop(stop, which) {
            *self.slot(which) = Slot::Refused {
                path: Some(picked),
                sentence,
            };
            *self.person_picked(which) = false;
            self.forget_found(other(which));
        }
    }

    /// A path found from an earlier pick, whose how-found line names a file no longer shown.
    fn forget_found(&mut self, which: Which) {
        if !*self.person_picked(which) && !matches!(self.slot(which), Slot::Typing { .. }) {
            *self.slot(which) = Slot::Empty;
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
    fn stage(&self) -> Stage {
        if let Some(job) = &self.job {
            return job_stage(job);
        }
        if self.screen.close
            && let Some(after) = &self.after
        {
            return after.clone();
        }
        let before = self.stage_before_play();
        if matches!(before, Some(Stage::CheckingSaves)) {
            return self.after.clone().unwrap_or(Stage::CheckingSaves);
        }
        if let Some(stage) = before {
            return stage;
        }
        if let Some(after) = &self.after {
            return after.clone();
        }
        if self.unsaved {
            return Stage::Advised(words::NOT_SAVED.to_owned());
        }
        if let Some(recovered) = &self.recovered {
            return Stage::Advised(recovered.clone());
        }
        match self
            .report
            .as_ref()
            .and_then(|report| report.problems.first())
        {
            Some(problem) => Stage::Advised(words::problem(problem)),
            None => Stage::Ready,
        }
    }

    /// What keeps Play from starting anything: the settings, the system check, the data folder's
    /// judgement and the extra folders, the check of which still running counts as not ready.
    fn stage_before_play(&self) -> Option<Stage> {
        if let Some(Unopened::DataFolder(sentence) | Unopened::Other(sentence)) =
            &self.state_problem
        {
            return Some(Stage::Blocked(sentence.clone()));
        }
        let Some(report) = &self.report else {
            return Some(Stage::Checking);
        };
        if let Some(problem) = report.problems.iter().find(|problem| problem.blocks()) {
            return Some(Stage::Blocked(words::problem(problem)));
        }
        if let Some((_, Err(sentence))) = &self.judged {
            return Some(Stage::Blocked(sentence.clone()));
        }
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
        // An install or removal may replace or delete the folder a start would run from.
        self.build_work_underway()
            .map(Stage::Blocked)
            .or_else(|| self.save_stage())
    }

    /// Judges the data folder against both game paths once the screen holds both and they differ
    /// from what it was judged on, and claims it the first time it passes. A start whose settings
    /// name both paths claims it at once.
    fn judge_data_folder(&mut self) {
        let (Some(game_folder), Some(game_exe), Some(state)) = (
            self.screen.folder.path(),
            self.screen.exe.path(),
            self.state.as_ref(),
        ) else {
            self.judged = None;
            return;
        };
        let judgement = Judgement {
            data_folder: state.data_folder().to_owned(),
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
            (self.parts.log)(&format!("the data folder: {error}"));
            words::start_error(&error, self.parts.home.as_deref())
        });
        self.judged = Some((judgement, verdict));
    }

    fn show(&mut self) {
        self.judge_data_folder();
        self.judge_extra_folders();
        self.show_saves();
        self.screen.saves.reading = self.saves.reading;
        self.screen.stage = self.stage();
        self.screen.more = self.more_shown();
        self.screen.builds = self.builds_shown();
        self.screen.ready = self.readiness();
        if self.shown.as_ref() != Some(&self.screen) {
            self.shown = Some(self.screen.clone());
            (self.show)(self.screen.clone());
        }
        self.screen.maximize = false;
    }
}

/// What a job under way shows beside Play.
fn job_stage(job: &Underway) -> Stage {
    match (job.kind, &job.started) {
        (Kind::Game, Some(started)) => {
            let phase = if job.stopping {
                Phase::Stopping
            } else if let Some(shaders) = job.status.shaders {
                Phase::Shaders(shader_phase(shaders.left, shaders.all, job.most_shaders))
            } else if job.status.pictures {
                Phase::Playing
            } else {
                Phase::Starting
            };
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
            if started.fenced_controllers {
                lines.push(words::PLUG_IN_FIRST.to_owned());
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
            Stage::Running(Running { phase, lines })
        }
        (Kind::Winecfg, _) if job.open => Stage::Blocked(words::WINECFG_OPEN.to_owned()),
        (Kind::Game | Kind::Reset | Kind::Winecfg, _) => Stage::Getting(job.getting.shown()),
    }
}

/// How far a shader batch is: against the total larp named, or else the largest count seen since
/// this start counting as all.
fn shader_phase(left: u64, all: Option<u64>, most: u64) -> u8 {
    let all = all.unwrap_or(most);
    words::share_percent(all.saturating_sub(left), all)
}

/// The last part of a path, as a build is named by its folder.
fn folder_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// Both name the same build, whatever a newer launcher kept beside it.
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

/// The text of a log, or its last part where it is longer than the window holds: from the first
/// line that starts in that part, or all of it where no line starts there.
fn log_end(path: &Path) -> io::Result<String> {
    use std::io::{Read, Seek, SeekFrom};

    let mut file = std::fs::File::open(path)?;
    let length = file.metadata()?.len();
    let skipped = length.saturating_sub(LOG_SHOWN);
    // With the byte before the part shown, which says whether a line starts right at that part.
    let from = skipped.saturating_sub(1);
    file.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::new();
    file.take(LOG_SHOWN + (skipped - from))
        .read_to_end(&mut bytes)?;
    // Up to the first line end, a line cut off, unless nothing follows that end: then the part
    // shown, without the byte before it.
    if skipped > 0 {
        let first_line = bytes
            .iter()
            .position(|&byte| byte == b'\n')
            .filter(|&at| at + 1 < bytes.len())
            .map_or(1, |at| at + 1);
        bytes.drain(..first_line);
    }
    Ok(String::from_utf8(bytes)
        .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()))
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
        // The exe's own line for it is "Found next to your game folder.".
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

#[cfg(test)]
mod tests {
    use super::*;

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
            look_up: no_look_up(),
            install_build: no_install(),
        };
        let (sender, _receiver) = mpsc::channel();
        let mut worker = Worker::new(parts, Box::new(|_| {}), sender);
        worker.open_state();
        worker.report = Some(Report {
            cards: Vec::new(),
            card: None,
            wayland: None,
            memory: None,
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

    /// C3-a, G0: the minutes left follow the rate seen once enough of it is there.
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

        let mut gotten = Gotten::default();
        assert_eq!(gotten.shown().about, None);
        gotten.take(setup::Event::Plan(vec![setup::Planned {
            part: setup::Part::Larp,
            version: "v1.3.1".to_owned(),
            download: 1_000_000,
        }]));
        assert_eq!(
            gotten.shown().about.as_deref(),
            Some(
                "The first start downloads 1\u{a0}MB and then prepares the game's shaders for 10 \
                 to 30 minutes."
            )
        );
    }

    /// C3-d: a shader batch's share is against the total larp named, else the most seen.
    #[test]
    fn the_shader_share_follows_the_total_or_the_most_seen() {
        assert_eq!(shader_phase(118, Some(200), 300), 41);
        assert_eq!(shader_phase(100, Some(200), 400), 50);
        assert_eq!(shader_phase(100, None, 200), 50);
        assert_eq!(shader_phase(200, None, 200), 0);
    }

    /// C3-c: the preset's facts come from the report's card and memory, the display and threads.
    #[test]
    fn the_preset_is_picked_for_the_report_and_the_display() {
        let report = Report {
            cards: Vec::new(),
            card: None,
            wayland: None,
            memory: Some(8 << 30),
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

    fn home_folders(root: &Path) -> (Folders, Settings) {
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

    fn save_answer(receiver: &mpsc::Receiver<Message>) -> (u64, saves::Answer) {
        loop {
            if let Message::Saves(number, result) =
                receiver.recv_timeout(Duration::from_secs(10)).unwrap()
            {
                return (number, *result);
            }
        }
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

    fn apply_save_answer(worker: &mut Worker, receiver: &mpsc::Receiver<Message>) {
        let (number, answer) = save_answer(receiver);
        worker.saves_answered(number, answer);
        worker.show();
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
            let action = if restoring { restore.clone() } else { action };
            worker.event(Event::Saves(request, action));
            worker.show();
            let (late, result) = save_answer(&receiver);
            assert_eq!(worker.screen.saves.request, late);
            if restoring {
                assert_eq!(fs::read(&old).unwrap(), b"first");
            }
            let settings = Settings::load(&folders.config).settings;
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
                wayland: None,
                problems: Vec::new(),
            });
            let fired = if damaged {
                fs::write(&slot, b"damaged").unwrap();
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
                fs::write(&slot, b"first").unwrap();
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
                wayland: None,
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
                SaveAction::Private(false) | SaveAction::Automatic(_) => unreachable!(),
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
            let kept = Settings::load(&folders.config).settings;
            assert_eq!(before.state, SaveState::Ready);
            assert!(!before.private);
            assert_eq!(kept.data_folder.as_ref(), Some(&second));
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
            problems: Vec::new(),
        });
        worker.after = Some(Stage::Closed);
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
            problems: Vec::new(),
        });
        let lock = launch::lock::GameLock::take(&folders.data)
            .unwrap()
            .unwrap();
        worker.refresh_saves();
        worker.show();
        apply_save_answer(&mut worker, &receiver);
        assert_eq!(worker.screen.saves.state, SaveState::Failed);
        assert_eq!(worker.screen.stage, Stage::Ready);
        worker.event(Event::Play);
        assert_eq!(
            worker.after,
            Some(Stage::Failed(words::ALREADY_RUNNING.to_owned()))
        );
        assert!(worker.job.is_none());
        drop(lock);
        assert_eq!(worker.ready_to_begin(Kind::Game), None);
        worker.quit();
    }

    #[test]
    fn a_job_before_the_game_runs_does_not_say_the_game_is_closed() {
        use crate::ui::SaveState;

        for kind in [Kind::Reset, Kind::Winecfg, Kind::Game] {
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
                started: None,
                stopping: false,
                status: Status::default(),
                most_shaders: 0,
                lost: BTreeSet::new(),
                open: false,
                close_after: false,
            });
            worker.show();
            assert_eq!(worker.screen.saves.state, SaveState::Busy, "{kind:?}");
            assert_eq!(
                worker.screen.saves.notice, None,
                "{kind:?}: the busy sentence shows in place of an old notice"
            );
            assert_eq!(worker.saves.notice.as_deref(), Some("kept for later"));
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
        assert!(worker.starting_game(0));
        worker.job = Some(Underway {
            number: 1,
            kind: Kind::Game,
            data,
            proton: Proton::tested(),
            cancel: fetch::Cancel::default(),
            getting: Gotten::default(),
            started: None,
            stopping: false,
            status: Status::default(),
            most_shaders: 0,
            lost: BTreeSet::new(),
            open: false,
            close_after: false,
        });
        worker.more.build = Some("fast".into());
        worker.ended(Stage::Stopped, Some("Saves backed up!".into()));
        assert_eq!(worker.after, Some(Stage::Stopped));
        assert_eq!(worker.screen.saves.notice, None);
        assert_eq!(worker.screen.saves.rows, Vec::new());
        worker.quit();

        let folder = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        let (mut worker, _receiver, _folders) = save_worker(&root);
        let data = worker.state.as_mut().unwrap().judge().unwrap();
        assert!(worker.starting_game(0));
        worker.job = Some(Underway {
            number: 1,
            kind: Kind::Game,
            data,
            proton: Proton::tested(),
            cancel: fetch::Cancel::default(),
            getting: Gotten::default(),
            started: None,
            stopping: false,
            status: Status::default(),
            most_shaders: 0,
            lost: BTreeSet::new(),
            open: false,
            close_after: false,
        });
        fs::write(
            root.join("game").join(find::CONFIG_FILE),
            b"<Game><TitleId>2a</TitleId></Game>",
        )
        .unwrap();
        worker.ended(Stage::Closed, Some("Saves backed up!".into()));
        assert_eq!(worker.after, None);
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

    fn parts_on(root: &Path, folders: Folders, updates: Arc<Updates>) -> Parts {
        Parts {
            folders: Ok(folders),
            home: Some(root.to_owned()),
            portal: Portal::at("unix:path=/nonexistent/sixstar-test-bus".to_owned()),
            exe_from_folder: find::exe_from_folder,
            folder_from_exe: find::folder_from_exe,
            check: Arc::new(|_: &Needs| Report {
                cards: Vec::new(),
                card: None,
                wayland: None,
                memory: None,
                problems: Vec::new(),
            }),
            trial: Arc::new(|| Sandbox::Works),
            log: Arc::new(|_: &str| {}),
            prepare: |_, _, _, _, _| Err(SetupError::Cancelled),
            reset: |_, _, _, _, _| Err(SetupError::Cancelled),
            winecfg: |_, _, _, _, _, _| Err(SetupError::Cancelled),
            start: |_, _, _| Err(launch::StartError::AlreadyRunning),
            updates: Some(updates),
            look_up: no_look_up(),
            install_build: no_install(),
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
            problems: Vec::new(),
        });
        worker.event(Event::Play);
        assert!(!updates.is_held(), "the update check stayed held");
        assert!(matches!(worker.after, Some(Stage::Failed(_))));
        assert!(worker.job.is_none());
    }

    /// D8, as the window says it while another launcher holds the folders.
    const ALREADY_OPEN: &str =
        "Sixstar is already open. Switch to that window, or close it and open Sixstar again.";

    /// The folders as `sixstar --play` holds them until it has said how its game ended.
    fn held_as_a_start_does(folders: &Folders) -> State {
        let mut state = State::open(folders.clone()).unwrap();
        drop(state.judge().unwrap());
        state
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
