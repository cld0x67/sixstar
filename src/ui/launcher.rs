//! Connects the window to the engine: the two searches, the settings with the folders and Protons
//! of More settings, and the system check. All of it runs beside the window, so a drive that
//! sleeps or a driver that hangs never freezes it.

use std::collections::BTreeSet;
use std::fmt::Display;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use crate::engine::find::{
    self, Cancel, ExeAnswer, ExePlace, FolderAnswer, FolderOutcome, FolderPlace, GameFolderHow,
    ProblemKind, Stop,
};
use crate::engine::hardware::{self, Computer, Maker, Needs, Problem, Report, Sandbox};
use crate::engine::list::{CardMaker, Larp, Lists, Setting, System};
use crate::engine::sandbox;
use crate::engine::setup;
use crate::engine::state::{
    self, ExtraFolder, FolderError, Folders, Proton, Section as Part, Settings, StartError, State,
};
use crate::ui::portal::{Choice, Portal, PortalError};
use crate::ui::screen::{
    self as shown, Access, Event, LogLines, LogText, Match, More, Origin, Page, ProtonBuild,
    ProtonSwitch, Run, Screen, Section, Slot, Spot, Stage, Variable, Which,
};
use crate::ui::words;

/// The Wayland driver options the Proton section switches, by the variable each sets to 1.
const RAW_INPUT: &str = "WAYLANDDRV_RAWINPUT";
const NO_FRAME: &str = "PROTON_NO_WM_DECORATION";
/// The most of a log the window holds: the end of a longer one.
const LOG_SHOWN: u64 = 64 << 20;

/// A search that has not answered by then says so in its slot.
const PATIENCE: Duration = Duration::from_secs(1);

/// Asks the system check; blocks for as long as the drivers take.
pub type Check = dyn Fn(&Needs) -> Report + Send + Sync;
/// Tries the sandbox, for the check.
pub type Trial = dyn Fn() -> Sandbox + Send + Sync;
/// Takes one line of engine text for the terminal.
pub type Log = dyn Fn(&str) + Send + Sync;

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
        Self {
            folders: Folders::from_environment(),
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
        }
    }
}

/// The running connection. Dropping it ends its thread once the work under way is done.
#[derive(Debug)]
pub struct Launcher {
    sender: mpsc::Sender<Message>,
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
        thread::Builder::new()
            .name("launcher".into())
            .spawn(move || worker.run(&receiver))?;
        Ok(Self { sender })
    }

    /// Hands over what the person did; returns at once.
    pub fn handle(&self, event: Event) {
        self.send(Message::Event(event));
    }

    /// The window came back to the front: whatever the person fixed meanwhile is looked at again.
    pub fn came_to_front(&self) {
        self.send(Message::Front);
    }

    fn send(&self, message: Message) {
        deliver(&self.sender, message);
    }
}

impl Drop for Launcher {
    /// Searches and checks still under way keep a way to answer, so the thread is told to end.
    fn drop(&mut self) {
        self.send(Message::Quit);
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
    Checked(Report),
    /// The text of a log, by the number of the read; `None` where it could not be read.
    LogRead(u64, Option<LogLines>),
    /// The installed Protons the picker lists after the tested one.
    Protons(Vec<Build>),
    /// By the number of the judgement, a sentence for each extra folder the sandbox would refuse.
    FoldersJudged(u64, Vec<Option<String>>),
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
    /// The control of More settings that last change was made with.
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
    /// What More settings changes, as the person has it. The settings file gets it at each save.
    more: Settings,
    /// The section More settings opens on.
    section: Section,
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
            section: Section::Proton,
            tested_proton: String::new(),
            larps: Vec::new(),
            runs: Vec::new(),
            log_read: 0,
            checked_sandbox_off: None,
            installed_protons: Vec::new(),
            protons: Vec::new(),
            viewed_proton: None,
            folders_judged: 0,
            extra_judged: None,
        }
    }

    fn run(mut self, receiver: &mpsc::Receiver<Message>) {
        if let Ok(folders) = &self.parts.folders {
            let lists = Lists::open(&folders.config);
            self.tested_proton
                .clone_from(&lists.current().proton.version);
            self.larps.clone_from(&lists.current().larp);
        }
        self.open_state();
        self.start_check();
        self.find_protons();
        self.show();
        while let Ok(message) = receiver.recv() {
            match message {
                Message::Quit => return,
                Message::Event(event) => self.event(event),
                // Whatever the person installed, plugged in or fixed meanwhile.
                Message::Front => {
                    if self.state.is_none() {
                        self.open_state();
                    }
                    self.start_check();
                    self.find_protons();
                    self.extra_judged = None;
                }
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
                Message::Checked(report) => {
                    self.report = Some(report);
                    let again = self.check == CheckRun::RunningThenAgain;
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
        match State::open(folders.clone()) {
            Ok(state) => {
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
                    // A chosen data folder counts as used from its first start on: a later start
                    // that finds it gone does not make it anew, even when nothing was changed.
                    if state.settings().data_folder.is_some()
                        && let Err(error) = state.save()
                    {
                        self.log("saving the settings", &error);
                    }
                    self.state = Some(state);
                }
            }
            Err(error) => {
                self.log("the settings", &error);
                let sentence = words::start_error(&error, self.parts.home.as_deref());
                self.state_problem = Some(match error {
                    StartError::DataFolder(_) => {
                        self.data_folder_problem = Some(sentence.clone());
                        Unopened::DataFolder(sentence)
                    }
                    StartError::ConfigFolder { .. }
                    | StartError::ConfigInUse { .. }
                    | StartError::DataInUse { .. } => {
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
        // A change of More settings names its control after this.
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
        let data_folder = match (&self.state, &self.parts.folders) {
            (Some(state), _) => state.data_folder().to_path_buf(),
            (None, Ok(folders)) => folders.data.clone(),
            (None, Err(_)) => PathBuf::from("/"),
        };
        let (ask, trial) = (Arc::clone(&self.parts.check), Arc::clone(&self.parts.trial));
        let sender = self.sender.clone();
        self.spawn("check", move || {
            let needs = Needs {
                sandbox: if sandbox_off { Sandbox::Off } else { trial() },
                data_folder,
                // What is still to be downloaded is known once the downloads are connected.
                to_download: 0,
                for_shaders: hardware::SHADER_SPACE,
            };
            deliver(&sender, Message::Checked(ask(&needs)));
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
            // A build that cannot be picked is shown only while the person looks at it.
            Event::OpenSettings => {
                self.viewed_proton = None;
                self.screen.page = Page::Settings(self.section);
            }
            Event::ShowSection(section) => {
                self.viewed_proton = None;
                self.section = section;
                self.screen.page = Page::Settings(section);
            }
            Event::Back => {
                self.viewed_proton = None;
                self.screen.page = Page::Main;
            }
            Event::OpenLogs => {
                self.viewed_proton = None;
                self.screen.page = Page::Logs;
                self.list_logs();
            }
            Event::PickLog(index) => self.read_log(index),
            Event::Recommended(section) => {
                let spot = Spot::Recommended(section);
                match section {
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
            // Later rows connect these.
            Event::Play
            | Event::Stop
            | Event::CancelGetting
            | Event::PickProfile(_)
            | Event::CopyReport
            | Event::OpenFullLog
            | Event::OpenWinecfg
            | Event::ResetWindowsFolder
            | Event::CheckUpdates
            | Event::PickProfileSetting(..) => {}
        }
    }

    /// A change in More settings, made with the control at `spot`: kept like the others.
    fn changed(&mut self, spot: Spot) {
        self.touched = true;
        self.save();
        self.unsaved_spot = self.unsaved.then_some(spot);
        // The sandbox's own conditions are asked again, or no longer.
        if Some(self.sandbox_off()) != self.checked_sandbox_off {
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
        let chosen = chosen.filter(|chosen| *chosen != folders.data);
        if self.state.is_some() && chosen == self.more.data_folder {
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
        match State::open(folders.clone()) {
            Ok(state) => {
                self.state = Some(state);
                self.state_problem = None;
                self.data_folder_problem = None;
                self.more.data_folder = chosen;
                // Also names the folder as used, so that a later start does not make it anew.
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
        // The space and the folders of the data folder in use are looked at again.
        self.start_check();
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

    /// More settings as `more` holds them.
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
            },
            folders: shown::FolderSettings {
                data_folder: self.shown_data_folder(),
                data_folder_problem: self.data_folder_problem.clone(),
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
        Some(FolderInputs {
            home: self.parts.home.clone()?,
            config: self.parts.folders.as_ref().ok()?.config.clone(),
            data_folder: self.data_folder()?,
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

    /// What stands beside Play: the first thing that stops the game, else advice.
    fn stage(&self) -> Stage {
        if let Some(Unopened::DataFolder(sentence) | Unopened::Other(sentence)) =
            &self.state_problem
        {
            return Stage::Blocked(sentence.clone());
        }
        let Some(report) = &self.report else {
            return Stage::Checking;
        };
        if let Some(problem) = report.problems.iter().find(|problem| problem.blocks()) {
            return Stage::Blocked(words::problem(problem));
        }
        // The start would refuse such a folder; the Folders page says which and why.
        if self
            .extra_verdicts()
            .is_some_and(|verdicts| verdicts.iter().any(Option::is_some))
        {
            return Stage::Blocked(words::EXTRA_FOLDER_TO_FIX.to_owned());
        }
        if self.unsaved {
            return Stage::Advised(words::NOT_SAVED.to_owned());
        }
        if let Some(recovered) = &self.recovered {
            return Stage::Advised(recovered.clone());
        }
        match report.problems.first() {
            Some(problem) => Stage::Advised(words::problem(problem)),
            None => Stage::Ready,
        }
    }

    fn show(&mut self) {
        self.judge_extra_folders();
        self.screen.stage = self.stage();
        self.screen.more = self.more_shown();
        if self.shown.as_ref() != Some(&self.screen) {
            self.shown = Some(self.screen.clone());
            (self.show)(self.screen.clone());
        }
    }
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
}
