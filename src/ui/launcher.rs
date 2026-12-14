//! Connects the window to the engine: the two searches, the settings and the system check. All of
//! it runs beside the window, so a drive that sleeps or a driver that hangs never freezes it.

use std::collections::BTreeSet;
use std::fmt::Display;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use crate::engine::find::{
    self, Cancel, ExeAnswer, ExePlace, FolderAnswer, FolderOutcome, FolderPlace, GameFolderHow,
    ProblemKind, Stop,
};
use crate::engine::hardware::{self, Computer, Needs, Problem, Report, Sandbox};
use crate::engine::sandbox;
use crate::engine::state::{FolderError, Folders, Settings, State};
use crate::ui::portal::{Portal, PortalError};
use crate::ui::screen::{Access, Event, Match, Origin, Screen, Slot, Stage, Which};
use crate::ui::words;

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
    /// Shown as `~` in the window's sentences.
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
    Chosen(Which, Result<Option<PathBuf>, PortalError>),
    Found(u64, Found),
    Slow(u64),
    Checked(Report),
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

struct Worker {
    parts: Parts,
    show: Box<dyn Fn(Screen) + Send>,
    sender: mpsc::Sender<Message>,
    state: Option<State>,
    /// Why the settings could not be opened: blocks Play.
    state_problem: Option<String>,
    /// The settings file could not be read: said until the first saved change.
    recovered: Option<String>,
    /// The last change could not be saved.
    unsaved: bool,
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
            recovered: None,
            unsaved: false,
            touched: false,
            screen: Screen::default(),
            shown: None,
            picked: [false; 2],
            search: 0,
            cancel: None,
            choosing: false,
            check: CheckRun::Idle,
            report: None,
        }
    }

    fn run(mut self, receiver: &mpsc::Receiver<Message>) {
        self.open_state();
        self.start_check();
        self.show();
        while let Ok(message) = receiver.recv() {
            match message {
                Message::Quit => return,
                Message::Event(event) => self.event(event),
                Message::Front => {
                    if self.state.is_none() {
                        self.open_state();
                    }
                    self.start_check();
                }
                Message::Chosen(which, answer) => self.chosen(which, answer),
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
                self.state_problem = Some(words::folder_error(error));
                return;
            }
        };
        match State::open(folders.clone()) {
            Ok(state) => {
                self.state_problem = None;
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
                self.state_problem = Some(words::start_error(&error, self.parts.home.as_deref()));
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
        self.state
            .as_ref()
            .is_some_and(|state| state.settings().sandbox_off)
    }

    fn start_check(&mut self) {
        if self.check != CheckRun::Idle {
            self.check = CheckRun::RunningThenAgain;
            return;
        }
        self.check = CheckRun::Running;
        let sandbox_off = self.sandbox_off();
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
            Event::ChooseFolder => self.choose(Which::Folder),
            Event::ChooseExe => self.choose(Which::Exe),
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
            // Later rows connect these.
            Event::Play
            | Event::Stop
            | Event::CancelGetting
            | Event::PickProfile(_)
            | Event::CopyReport
            | Event::OpenFullLog
            | Event::OpenLogs
            | Event::OpenSettings => {}
        }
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

    /// Opens the desktop's window to choose in, beside the launcher's, in the folder the slot's
    /// path lies in.
    fn choose(&mut self, which: Which) {
        if self.choosing {
            return;
        }
        self.choosing = true;
        let start_in = self
            .slot(which)
            .path()
            .and_then(Path::parent)
            .map(Path::to_path_buf);
        let portal = self.parts.portal.clone();
        let sender = self.sender.clone();
        self.spawn("chooser", move || {
            let answer = portal.choose(which, start_in.as_deref());
            deliver(&sender, Message::Chosen(which, answer));
        });
    }

    fn chosen(&mut self, which: Which, answer: Result<Option<PathBuf>, PortalError>) {
        self.choosing = false;
        match answer {
            Ok(Some(path)) => self.pick(which, path),
            Ok(None) => {}
            Err(error) => {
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
        if let Some(problem) = &self.state_problem {
            return Stage::Blocked(problem.clone());
        }
        let Some(report) = &self.report else {
            return Stage::Checking;
        };
        if let Some(problem) = report.problems.iter().find(|problem| problem.blocks()) {
            return Stage::Blocked(words::problem(problem));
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
        self.screen.stage = self.stage();
        if self.shown.as_ref() != Some(&self.screen) {
            self.shown = Some(self.screen.clone());
            (self.show)(self.screen.clone());
        }
    }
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
