//! The work that Play, RESET and OPEN WINECFG start: one job at a time, each on a thread of its own
//! beside the launcher's, which it tells what happens. Every job writes into the data folder only
//! through the [`DataFolder`] the launcher's thread judged before it began. Windows has Play alone:
//! its start needs neither a Windows folder nor Wine.

#[cfg(windows)]
use std::fs;
use std::path::Path;
#[cfg(windows)]
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::thread;

#[cfg(target_os = "linux")]
use crate::engine::audio::{self, Reach};
use crate::engine::fetch::{self, Cancel};
use crate::engine::find::join::{self, Originals};
use crate::engine::find::{Gone, Stop};
#[cfg(target_os = "linux")]
use crate::engine::hardware::Problem;
use crate::engine::hardware::Report;
#[cfg(target_os = "linux")]
use crate::engine::host_environment;
use crate::engine::launch::{self, Game, Inputs, Outcome, Stopper};
#[cfg(target_os = "linux")]
use crate::engine::launch::{Desktop, Switch};
use crate::engine::list::{Setting, Size};
use crate::engine::mods;
use crate::engine::preset::{self, Launch};
#[cfg(target_os = "linux")]
use crate::engine::sandbox::{self, WindowConnection};
use crate::engine::saves::{Error as SavesError, Saves};
use crate::engine::setup::{self, Files};
#[cfg(target_os = "linux")]
use crate::engine::setup::{Host, Kept, SetupError};
#[cfg(target_os = "linux")]
use crate::engine::state::Proton;
use crate::engine::state::{DataFolder, RunLog, Settings, history};
use crate::engine::update::Updates;
use crate::engine::victory;
use crate::engine::watch::{self, Status};
use crate::ui::words::{self, Known};

use super::{Cause, Log, Message, Prepare, StartGame, deliver};
#[cfg(target_os = "linux")]
use super::{ResetWindowsFolder, Winecfg};

/// A start refused because another program is changing the saves.
// PLACEHOLDER(copy)
const CHANGING_START: &str =
    "Another program is changing your saves. Wait a moment, then press Play again.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// Gets everything ready, starts the game and watches it until it ends.
    Game,
    /// Makes the game's Windows folder anew.
    #[cfg(target_os = "linux")]
    Reset,
    /// Opens Wine's settings window on the game's Windows folder.
    #[cfg(target_os = "linux")]
    Winecfg,
}

impl Kind {
    pub(super) fn is_game(self) -> bool {
        match self {
            Self::Game => true,
            #[cfg(target_os = "linux")]
            Self::Reset | Self::Winecfg => false,
        }
    }
}

/// What a job tells the launcher's thread, which takes it by the job's number.
pub(super) enum Told {
    Setup(setup::Event),
    /// The setup did not bring everything, so a version the person said yes to is taken back;
    /// [`Told::Failed`] follows with the sentence.
    Unready,
    /// The bytes of each download on the disk as the job ends without doing its work;
    /// [`Told::Failed`] follows.
    OnDisk(Vec<(setup::Part, u64)>),
    /// The job ended without doing its work.
    Failed(Refusal),
    /// The game's processes run.
    Started(Started),
    #[cfg(target_os = "linux")]
    Reach(Reach),
    Status(Status),
    /// The game ended, with what Saves says of the backup after it, or why there is none.
    Ended(Outcome, Result<Option<String>, String>),
    /// The Windows folder is new, and these were kept.
    #[cfg(target_os = "linux")]
    Reset(Vec<Kept>),
    /// Wine's settings window was closed.
    #[cfg(target_os = "linux")]
    Closed,
}

/// Why a job did not do its work: the sentence the window shows, and what tells that it no longer
/// holds.
pub(super) struct Refusal {
    pub(super) sentence: String,
    pub(super) cause: Cause,
}

impl From<String> for Refusal {
    fn from(sentence: String) -> Self {
        Self {
            sentence,
            cause: Cause::Start,
        }
    }
}

#[cfg(target_os = "linux")]
impl Cause {
    fn of_setup(error: SetupError, proton: &Proton) -> Self {
        match error {
            SetupError::Mods(error) => Self::of_mods(error),
            SetupError::Sandbox(error) => Self::of_sandbox(&error),
            SetupError::ProtonGone { .. }
            | SetupError::OtherRuntime { .. }
            | SetupError::Colon { .. }
            | SetupError::ProtonFailed { .. } => Self::Proton(proton.clone()),
            SetupError::Cancelled
            | SetupError::NoPython { .. }
            | SetupError::Offline { .. }
            | SetupError::Fetch { .. }
            | SetupError::Incomplete { .. }
            | SetupError::NotUnicode { .. }
            | SetupError::DiskFull { .. }
            | SetupError::File { .. } => Self::Start,
        }
    }

    fn of_mods(error: mods::Error) -> Self {
        match error {
            mods::Error::Busy => Self::Running,
            mods::Error::Prepared(path) => Self::InTheWay(vec![path]),
            error => Self::Mods(Box::new(error)),
        }
    }

    fn of_sandbox(error: &sandbox::Error) -> Self {
        match error {
            sandbox::Error::BubblewrapMissing | sandbox::Error::NamespacesForbidden { .. } => {
                Self::System
            }
            _ => Self::Start,
        }
    }

    fn of_plan(error: &launch::PlanError) -> Self {
        match error {
            launch::PlanError::NoWaylandSession => Self::System,
            _ => Self::Start,
        }
    }

    fn of_start(error: launch::StartError) -> Self {
        match error {
            launch::StartError::AlreadyRunning => Self::Running,
            launch::StartError::Sandbox(error) => Self::of_sandbox(&error),
            launch::StartError::Sound(audio::Error::Missing(_)) => Self::System,
            launch::StartError::Tools(error) => Self::of_mods(error),
            launch::StartError::Sound(_)
            | launch::StartError::File { .. }
            | launch::StartError::Start(_) => Self::Start,
        }
    }
}

impl Cause {
    fn of_join(error: join::JoinError) -> Self {
        match error {
            join::JoinError::NotAFolder(path) | join::JoinError::Record(path) => {
                Self::InTheWay(vec![path])
            }
            join::JoinError::InTheWay(paths) => Self::InTheWay(paths),
            join::JoinError::Original(Stop::Missing(path)) => Self::Absent(path),
            _ => Self::Start,
        }
    }

    /// Why a Windows start's setup did not finish, as [`Self::of_setup`] on Linux.
    #[cfg(windows)]
    fn of_setup(error: setup::SetupError) -> Self {
        match error {
            setup::SetupError::Mods(error) => Self::Mods(Box::new(error)),
            setup::SetupError::TooLong(error) => Self::TooLong(error),
            setup::SetupError::Cancelled
            | setup::SetupError::Busy
            | setup::SetupError::Offline { .. }
            | setup::SetupError::Fetch { .. }
            | setup::SetupError::Incomplete { .. }
            | setup::SetupError::DiskFull { .. }
            | setup::SetupError::InUse { .. }
            | setup::SetupError::File { .. } => Self::Start,
        }
    }
}

pub(super) struct Started {
    pub(super) stopper: Stopper,
    /// The names of the saved entries the start left out.
    pub(super) left_out: Vec<String>,
    /// The lists switch and what the start let through, as the copied report names them, when
    /// the switch was on.
    pub(super) lists: Option<String>,
    /// The desktop gave the game's window the plain connection.
    #[cfg(target_os = "linux")]
    pub(super) plain_window: bool,
    #[cfg(target_os = "linux")]
    pub(super) withheld: Vec<Switch>,
    /// The game went without controllers because they could not be watched.
    #[cfg(target_os = "linux")]
    pub(super) pads_unwatched: bool,
}

/// The engine's calls a job makes, as the launcher's [`super::Parts`] name them.
#[derive(Clone, Copy)]
pub(super) struct Calls {
    pub(super) prepare: Prepare,
    #[cfg(target_os = "linux")]
    pub(super) reset: ResetWindowsFolder,
    #[cfg(target_os = "linux")]
    pub(super) winecfg: Winecfg,
    pub(super) start: StartGame,
}

/// Everything a job needs, taken on the launcher's thread at the moment the person asked.
pub(super) struct Job {
    pub(super) number: u64,
    pub(super) kind: Kind,
    pub(super) data: DataFolder,
    /// The saves Play starts with, or why they do not open.
    pub(super) saves: Option<Result<Saves, SavesError>>,
    pub(super) files: Files,
    #[cfg(target_os = "linux")]
    pub(super) host: Host,
    /// The person's home, shown as `~` in the sentences.
    #[cfg(windows)]
    pub(super) home: Option<PathBuf>,
    pub(super) cancel: Cancel,
    pub(super) settings: Settings,
    /// The extra folders, whose refusal the Folders page explains.
    #[cfg(target_os = "linux")]
    pub(super) extra: Vec<std::path::PathBuf>,
    #[cfg(target_os = "linux")]
    pub(super) report: Option<Report>,
    /// What the preset the window shows gives larp, with the person's changes; empty for the tools.
    pub(super) preset: Vec<Setting>,
    /// The preset the window picked when it planned the start, for the run history.
    pub(super) preset_info: Option<history::PresetInfo>,
    pub(super) updates: Arc<Updates>,
    pub(super) calls: Calls,
    pub(super) log: Arc<Log>,
    pub(super) sender: mpsc::Sender<Message>,
}

impl Job {
    pub(super) fn run(self) {
        let told = match self.kind {
            Kind::Game => self.play(),
            #[cfg(target_os = "linux")]
            Kind::Reset => self.reset().map_err(Refusal::from),
            #[cfg(target_os = "linux")]
            Kind::Winecfg => self.winecfg().map_err(Refusal::from),
        };
        if told.is_err() {
            // The setup's events miss what came in after the last one and what was cleared since.
            let on_disk = setup::downloads(&self.files)
                .into_iter()
                .map(|(part, package)| (part, fetch::have(self.data.path(), package)))
                .collect();
            self.tell(Told::OnDisk(on_disk));
        }
        // Let go of this job's copy of the data folder's claim before the launcher hears it ended;
        // the launcher's own copy goes when it finishes the job.
        drop((self.data, self.saves));
        deliver(
            &self.sender,
            Message::Job(self.number, told.unwrap_or_else(Told::Failed)),
        );
    }

    fn tell(&self, told: Told) {
        deliver(&self.sender, Message::Job(self.number, told));
    }

    /// Engine text goes to the terminal, the sentence to the window.
    fn failed(&self, what: &str, error: &dyn std::fmt::Display, sentence: String) -> String {
        (self.log)(&format!("{what}: {error}"));
        sentence
    }

    #[cfg(target_os = "linux")]
    fn known(&self) -> Known<'_> {
        Known {
            home: Some(&self.host.person_home),
            data_folder: self.data.path(),
            extra: &self.extra,
            report: self.report.as_ref(),
        }
    }

    #[cfg(windows)]
    fn known(&self) -> Known<'_> {
        Known {
            home: self.home.as_deref(),
            data_folder: self.data.path(),
        }
    }

    /// Turns off what the list calls malware before the setup looks at the mods.
    fn switch_off_blocked(&self) -> Result<(), setup::SetupError> {
        Ok(mods::switch_off_blocked(&self.data, &self.updates)?)
    }

    #[cfg(target_os = "linux")]
    fn prepare(&self) -> Result<setup::Ready, Refusal> {
        let ready = self.switch_off_blocked().and_then(|()| {
            (self.calls.prepare)(
                &self.data,
                &self.files,
                &self.host,
                &self.cancel,
                &mut |event| {
                    self.tell(Told::Setup(event));
                },
            )
        });
        ready.map_err(|error| {
            // Mods stop a start whatever version it is of: the person mends them, not the version.
            if !matches!(error, SetupError::Mods(_)) {
                self.tell(Told::Unready);
            }
            let sentence = self.failed(
                "the setup",
                &error,
                words::setup_error(&error, &self.known()),
            );
            Refusal {
                sentence,
                cause: Cause::of_setup(error, &self.settings.proton),
            }
        })
    }

    #[cfg(windows)]
    fn prepare(&self) -> Result<setup::Ready, Refusal> {
        let ready = self.switch_off_blocked().and_then(|()| {
            (self.calls.prepare)(&self.data, &self.files, &self.cancel, &mut |event| {
                self.tell(Told::Setup(event));
            })
        });
        ready.map_err(|error| {
            // Mods stop a start whatever version it is of: the person mends them, not the version.
            if !matches!(
                error,
                setup::SetupError::Mods(_) | setup::SetupError::TooLong(_)
            ) {
                self.tell(Told::Unready);
            }
            let sentence = self.failed("the setup", &error, words::setup_error(&error));
            Refusal {
                sentence,
                cause: Cause::of_setup(error),
            }
        })
    }

    /// Gets the start ready, starts the game as `--play` does and watches it until it ends.
    #[cfg(target_os = "linux")]
    fn play(&self) -> Result<Told, Refusal> {
        let saves = self.game_saves()?;
        let mut ready = self.prepare()?;
        ready.saves = saves.root();
        let (Some(game_folder), Some(exe)) = (&self.settings.game_folder, &self.settings.game_exe)
        else {
            return Err(words::FAULT.to_owned().into());
        };
        let joined = join_game(game_folder, exe, &join::joined_folder(self.data.path()))
            .map_err(|error| self.unjoined(error, game_folder))?;
        let log = RunLog::create(&self.data)
            .map_err(|error| self.failed("the run log", &error, words::log_error(&error)))?;
        if let Some(error) = log.cleanup_error() {
            (self.log)(&format!("the run logs: {error}"));
        }
        let card = self.report.as_ref().and_then(|report| report.card.as_ref());
        let start = launch::plan(&Inputs {
            settings: &self.settings,
            card,
            preset: &self.preset,
            ready: &ready,
            game: &joined,
            data_folder: self.data.path(),
            log: log.path(),
            wayland: self
                .report
                .as_ref()
                .and_then(|report| report.wayland.as_deref()),
            processors: thread::available_parallelism().map_or(4, usize::from),
            build: self.files.build.as_ref(),
        })
        .map_err(|error| Refusal {
            sentence: self.failed(
                "the start",
                &error,
                words::plan_error(&error, &self.known()),
            ),
            cause: Cause::of_plan(&error),
        })?;
        if self.cancel.is_cancelled() {
            return Err(words::setup_error(&SetupError::Cancelled, &self.known()).into());
        }
        let desktop = Desktop {
            host: self.host.clone(),
            environment: host_environment::current(),
            session_bus: std::env::var("DBUS_SESSION_BUS_ADDRESS").ok(),
        };
        let (sender, number) = (self.sender.clone(), self.number);
        let told =
            Box::new(move |reach| deliver(&sender, Message::Job(number, Told::Reach(reach))));
        let build = crate::engine::saves::Build::chosen(&self.files, &self.updates);
        let session = saves
            .before(&build, self.settings.automatic_backups)
            .map_err(|error| self.start_error(&error))?;
        if self.cancel.is_cancelled() {
            return Err(words::setup_error(&SetupError::Cancelled, &self.known()).into());
        }
        let mut game = (self.calls.start)(&start, &desktop, told).map_err(|error| Refusal {
            sentence: self.failed(
                "the start",
                &error,
                words::game_error(&error, &self.known()),
            ),
            cause: Cause::of_start(error),
        })?;
        let played = history::Played {
            build: history::BuildInfo::of(session.build()),
            preset: self.preset_info.clone(),
            log: log
                .path()
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_owned),
        };
        let (run, error) =
            history::begin(&self.data, played, Box::new(history::SystemClock::new()));
        if let Some(error) = error {
            (self.log)(&error.to_string());
        }
        game.record(run);
        if let Err(error) = session.started() {
            (self.log)(&format!("keeping the version played: {error}"));
        }
        // As `--play` does: what started is what the person keeps. When the folder cannot keep it,
        // the list in use names the next start, as when the time of a check cannot be saved.
        let kept = if self.files.build.is_some() {
            self.updates.started_build()
        } else {
            self.updates.started()
        };
        if let Err(unsaved) = kept {
            (self.log)(&format!("keeping the versions that started: {unsaved}"));
        }
        self.tell(Told::Started(Started {
            stopper: game.stopper(),
            left_out: left_out_names(&start),
            lists: start
                .overrides
                .lists_off()
                .then(|| crate::ui::words::report_lists(&start.let_through)),
            plain_window: matches!(game.window(), Some(WindowConnection::Plain(_))),
            withheld: start.withheld.clone(),
            pads_unwatched: game.pads_withheld().is_some(),
        }));
        Ok(self.watch(game, session))
    }

    /// Gets larp ready, starts the game as `--play` does on Windows and watches it until it ends.
    #[cfg(windows)]
    fn play(&self) -> Result<Told, Refusal> {
        let saves = self.game_saves()?;
        let mut ready = self.prepare()?;
        ready.saves = saves.root();
        let (Some(game_folder), Some(exe)) = (&self.settings.game_folder, &self.settings.game_exe)
        else {
            return Err(words::FAULT.to_owned().into());
        };
        let exe = larp_exe(game_folder, exe, self.data.path())
            .map_err(|error| self.unjoined(error, game_folder))?;
        let log = RunLog::create(&self.data)
            .map_err(|error| self.failed("the run log", &error, words::log_error(&error)))?;
        if let Some(error) = log.cleanup_error() {
            (self.log)(&format!("the run logs: {error}"));
        }
        let start = launch::plan(&Inputs {
            settings: &self.settings,
            preset: &self.preset,
            ready: &ready,
            exe: &exe,
            data_folder: self.data.path(),
            log: log.path(),
            build: self.files.build.as_ref(),
        })
        .map_err(|error| self.failed("the start", &error, words::plan_error(&error)))?;
        if self.cancel.is_cancelled() {
            return Err(words::setup_error(&setup::SetupError::Cancelled).into());
        }
        let build = crate::engine::saves::Build::chosen(&self.files, &self.updates);
        let session = saves
            .before(&build, self.settings.automatic_backups)
            .map_err(|error| self.start_error(&error))?;
        if self.cancel.is_cancelled() {
            return Err(words::setup_error(&setup::SetupError::Cancelled).into());
        }
        let mut game = (self.calls.start)(&start).map_err(|error| Refusal {
            sentence: self.failed("the start", &error, words::game_error(&error)),
            cause: match error {
                launch::StartError::AlreadyRunning => Cause::Running,
                launch::StartError::File { .. } | launch::StartError::Start(_) => Cause::Start,
            },
        })?;
        let played = history::Played {
            build: history::BuildInfo::of(session.build()),
            preset: self.preset_info.clone(),
            log: log
                .path()
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_owned),
        };
        let (run, error) =
            history::begin(&self.data, played, Box::new(history::SystemClock::new()));
        if let Some(error) = error {
            (self.log)(&error.to_string());
        }
        game.record(run);
        if let Err(error) = session.started() {
            (self.log)(&format!("keeping the version played: {error}"));
        }
        self.keep_started();
        self.tell(Told::Started(Started {
            stopper: game.stopper(),
            left_out: left_out_names(&start),
            lists: start
                .overrides
                .lists_off()
                .then(|| crate::ui::words::report_lists(&start.let_through)),
        }));
        Ok(self.watch(game, session))
    }

    /// As `--play` does: what started is what the person keeps. When the folder cannot keep it,
    /// the list in use names the next start, as when the time of a check cannot be saved.
    #[cfg(windows)]
    fn keep_started(&self) {
        let kept = if self.files.build.is_some() {
            self.updates.started_build()
        } else {
            self.updates.started()
        };
        if let Err(unsaved) = kept {
            (self.log)(&format!("keeping the versions that started: {unsaved}"));
        }
    }

    /// Tells what the game's log says until the game has ended, then how it ended and what became
    /// of the backup after it.
    fn watch(&self, mut game: Game, session: crate::engine::saves::Session) -> Told {
        let mut said = Status::default();
        while !game.has_ended() {
            let status = game.status();
            if status != said {
                self.tell(Told::Status(status.clone()));
                said = status;
            }
            thread::sleep(watch::INTERVAL);
        }
        let outcome = game.wait();
        let backup = match session.ended() {
            Ok(Some(_)) => Ok(Some(super::saves::BACKED_UP.to_owned())),
            Ok(None) => Ok(None),
            Err(error) => Err(self.save_error(&error).sentence),
        };
        Told::Ended(outcome, backup)
    }

    /// The saves of this start, once its game is there and they are in order.
    fn game_saves(&self) -> Result<&Saves, Refusal> {
        victory::playable(&self.files).map_err(|why| Refusal::from(why.to_owned()))?;
        if let Some(gone) = Gone::of(&self.settings) {
            let sentence = words::game_gone(&gone, self.known().home);
            let sentence = self.failed("the game", &gone, sentence);
            let (Gone::Folder(path) | Gone::Exe(path)) = gone;
            return Err(Refusal {
                sentence,
                cause: Cause::Absent(path),
            });
        }
        let saves = self.saves.as_ref().expect("Play holds the chosen saves");
        let saves = saves.as_ref().map_err(|error| self.start_error(error))?;
        saves.check().map_err(|error| self.start_error(&error))?;
        Ok(saves)
    }

    /// As [`Self::save_error`], before the game runs.
    fn start_error(&self, error: &SavesError) -> Refusal {
        let mut refusal = self.save_error(error);
        if matches!(error, SavesError::Changed) {
            CHANGING_START.clone_into(&mut refusal.sentence);
        }
        refusal
    }

    fn save_error(&self, error: &SavesError) -> Refusal {
        let full = matches!(
            error,
            SavesError::File(source)
                if matches!(
                    source.kind(),
                    std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded
                )
        );
        let backup = (!full).then(|| error.backup_folder()).flatten();
        let (message, cause) = if matches!(error, SavesError::Busy) {
            (words::ALREADY_RUNNING.to_owned(), Cause::Running)
        } else if let Some(folder) = backup {
            (
                words::backup_failed(folder, self.known().home),
                Cause::Saves,
            )
        } else {
            (super::saves::problem_in_use(error).to_owned(), Cause::Saves)
        };
        Refusal {
            sentence: self.failed("the saves", error, message),
            cause,
        }
    }

    fn unjoined(&self, error: join::JoinError, game_folder: &Path) -> Refusal {
        Refusal {
            sentence: self.failed(
                "joining the game's files",
                &error,
                words::join_error(&error, game_folder, &self.known()),
            ),
            cause: Cause::of_join(error),
        }
    }

    #[cfg(target_os = "linux")]
    fn reset(&self) -> Result<Told, String> {
        let reset = self.switch_off_blocked().and_then(|()| {
            (self.calls.reset)(
                &self.data,
                &self.files,
                &self.host,
                &self.cancel,
                &mut |event| {
                    self.tell(Told::Setup(event));
                },
            )
        });
        reset
            .map(|reset| Told::Reset(reset.kept.into_iter().map(|(kept, _)| kept).collect()))
            .map_err(|error| {
                self.failed(
                    "the reset of the Windows folder",
                    &error,
                    words::setup_error(&error, &self.known()),
                )
            })
    }

    #[cfg(target_os = "linux")]
    fn winecfg(&self) -> Result<Told, String> {
        // C12: with the sandbox on, the window needs the session the game's sandbox shows its
        // window on; with the sandbox off it runs without one, as the game does.
        let wayland = if self.settings.sandbox_off {
            None
        } else {
            let Some(wayland) = self
                .report
                .as_ref()
                .and_then(|report| report.wayland.clone())
            else {
                return Err(words::problem(&Problem::NoWaylandSession));
            };
            Some(wayland)
        };
        let closed = self.switch_off_blocked().and_then(|()| {
            (self.calls.winecfg)(
                &self.data,
                &self.files,
                &self.host,
                wayland.as_deref(),
                &self.cancel,
                &mut |event| self.tell(Told::Setup(event)),
            )
        });
        closed.map(|()| Told::Closed).map_err(|error| {
            self.failed("winecfg", &error, words::setup_error(&error, &self.known()))
        })
    }
}

fn left_out_names(start: &launch::Start) -> Vec<String> {
    start
        .left_out
        .iter()
        .map(|left_out| left_out.name.clone())
        .collect()
}

/// What the preset is picked for: the computer the report describes, with the window's display
/// and threads for each fact the report lacks. The check's largest detected display and online
/// threads count whenever it reported them, so the window, Play, `--play` and `print-start` use
/// the same values.
pub(super) fn preset_computer(
    report: Option<&Report>,
    display: Option<Size>,
    threads: Option<u32>,
) -> preset::Computer {
    let mut computer = report.map_or_else(preset::Computer::default, preset::Computer::of);
    computer.display = computer.display.or(display);
    computer.threads = computer.threads.or(threads);
    computer
}

/// The threads this window runs with, where it can count them.
pub(super) fn window_threads() -> Option<u32> {
    let threads = thread::available_parallelism().ok()?;
    u32::try_from(threads.get()).ok()
}

/// `launch` with the entries typed on the Proton page over it, as the start takes them.
pub(super) fn with_page_settings(mut launch: Launch, settings: &Settings) -> Launch {
    for setting in launch::typed_rows(settings) {
        let applied = preset::Applied {
            setting,
            by: preset::By::Person,
        };
        match launch
            .settings
            .iter_mut()
            .find(|set| set.setting.name() == applied.setting.name())
        {
            Some(set) => *set = applied,
            None => launch.settings.push(applied),
        }
    }
    launch
}

/// The exe larp gets on Windows, as `--play` gives it: larp takes the exe's own folder as the
/// game's folder, so an exe that lies in the game's folder goes as it is, and any other is joined
/// with the game's folder below the data folder's.
#[cfg(windows)]
fn larp_exe(
    game_folder: &Path,
    exe: &Path,
    data_folder: &Path,
) -> Result<PathBuf, join::JoinError> {
    let resolved = |path: &Path| fs::canonicalize(path).ok();
    if exe.parent().is_some_and(|folder| {
        resolved(folder).is_some_and(|folder| Some(folder) == resolved(game_folder))
    }) {
        return Ok(exe.to_owned());
    }
    join_game(game_folder, exe, &join::joined_folder(data_folder)).map(|joined| joined.exe)
}

/// The game's folder and exe as the person picked them, joined for larp in `joined`.
fn join_game(
    game_folder: &Path,
    exe: &Path,
    joined: &Path,
) -> Result<join::Joined, join::JoinError> {
    // A name that is no text is no name larp's start can pass on.
    let exe_name = exe
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| join::JoinError::ExeName(exe.to_string_lossy().into_owned()))?;
    join::join(
        &Originals {
            game_folder,
            exe,
            exe_name,
        },
        joined,
    )
}

/// The window's Play on Windows prepares the start folder through the same `setup::prepare` as
/// `--play` does: with a mod on the junction beside the program shows the mod's bytes, and a
/// start refused for a mod keeps a yes to a new larp waiting.
#[cfg(all(test, windows))]
mod tests {
    use std::sync::{Arc, mpsc};

    use crate::engine::fetch::{self, Cancel};
    use crate::engine::find::CONFIG_FILE;
    use crate::engine::list::{CardMaker, Lists};
    use crate::engine::mods;
    use crate::engine::setup::SetupError;
    use crate::engine::state::{Folders, Settings, State};
    use crate::engine::update::Updates;
    use crate::ui::words;

    use super::*;

    /// The files of a start of the official larp, whose package and `SDL3.dll` lie complete in
    /// `data`.
    fn official_files(data: &Path) -> Files {
        let place = |name: &str, version: &str, sha: fetch::Sha256, files: &[(&str, &[u8])]| {
            let folder = data.join("tools").join(name).join(version);
            let contents = folder.join("files");
            fs::create_dir_all(&contents).expect("the version's files");
            for (path, bytes) in files {
                let path = contents.join(*path);
                fs::create_dir_all(path.parent().expect("a folder")).expect("make the folder");
                fs::write(path, *bytes).expect("write a file");
            }
            let record = serde_json::json!({"sha256": sha, "kind": "Zip", "entries": []});
            fs::write(folder.join("record.json"), record.to_string()).expect("the record");
        };
        let larp = fetch::Sha256::from([0x11; 32]);
        let sdl3 = fetch::Sha256::from([0x22; 32]);
        let larp_files: &[(&str, &[u8])] = &[
            ("bin/larp.exe", b"official"),
            ("bin/shader-replace/a.bin", b"shader"),
            ("bin/D3D12/D3D12Core.dll", b"core"),
            ("bin/dlss/x.bin", b"dlss"),
            ("bin/fsr/x.bin", b"fsr"),
            ("bin/msvcp140.dll", b"lib"),
            ("bin/vcruntime140.dll", b"lib"),
            ("bin/vcruntime140_1.dll", b"lib"),
        ];
        place("larp-windows", "v1", larp, larp_files);
        place("sdl3-windows", "3", sdl3, &[("SDL3.dll", b"controller")]);
        Files {
            larp: Some(fetch::Package {
                name: "larp-windows".to_owned(),
                version: "v1".to_owned(),
                addresses: vec!["https://files.example/larp.zip".to_owned()],
                size: 1,
                sha256: larp,
                kind: fetch::Kind::Zip,
                unpacked_size: 1 << 20,
            }),
            build: None,
            maker: Some(CardMaker::Nvidia),
            sdl3: fetch::Package {
                name: "sdl3-windows".to_owned(),
                version: "3".to_owned(),
                addresses: vec!["https://files.example/sdl3.zip".to_owned()],
                size: 1,
                sha256: sdl3,
                kind: fetch::Kind::Zip,
                unpacked_size: 1 << 20,
            },
            direct3d: None,
        }
    }

    /// A Play job of the window with its data folder judged and claimed, and what it tells.
    fn play_job(root: &Path) -> (Job, mpsc::Receiver<Message>) {
        let folders = Folders {
            config: root.join("config"),
            data: root.join("data"),
        };
        fs::create_dir_all(&folders.config).expect("the config folder");
        fs::create_dir_all(&folders.data).expect("the data folder");
        let game = root.join("game");
        fs::create_dir_all(&game).expect("the game's folder");
        fs::write(game.join("game.exe"), b"MZ").expect("the game's exe");
        fs::write(game.join(CONFIG_FILE), b"<Game/>").expect("the game's config");
        let mut settings = Settings::default();
        settings.game_folder = Some(game.clone());
        settings.game_exe = Some(game.join("game.exe"));
        settings.save(&folders.config).expect("save the settings");
        let data = {
            let mut state = State::open(folders.clone()).expect("open the state");
            state.settings_mut().game_folder = Some(game.clone());
            state.settings_mut().game_exe = Some(game.join("game.exe"));
            state.judge().expect("judge the data folder")
        };
        let lists = Lists::open(&folders.config);
        let updates =
            Updates::start(lists, &folders.config, None, false, |_| {}).expect("the update thread");
        let files = official_files(data.path());
        let (sender, receiver) = mpsc::channel();
        let log: Arc<Log> = Arc::new(|_line: &str| {});
        let job = Job {
            number: 1,
            kind: Kind::Game,
            data,
            saves: None,
            files,
            home: None,
            cancel: Cancel::default(),
            settings,
            preset: Vec::new(),
            preset_info: None,
            updates: Arc::new(updates),
            calls: Calls {
                prepare: setup::prepare,
                start: launch::start,
            },
            log,
            sender,
        };
        (job, receiver)
    }

    /// Imports an enabled local mod called `name` with `m.asi` into the job's data folder.
    fn add_mod(root: &Path, job: &Job, name: &str) {
        let source = root.join("mod-sources").join(name);
        fs::create_dir_all(&source).expect("the mod's source");
        fs::write(source.join("m.asi"), b"code").expect("the mod's file");
        mods::inspect(&source)
            .expect("inspect the mod")
            .import(&job.data, &Cancel::default())
            .expect("import the mod");
    }

    /// MW-4 and ML-8: the window's Play prepares the start folder as `--play` does, and a start
    /// refused for a mod keeps a yes to a new larp waiting.
    #[test]
    fn the_windows_play_start_prepares_the_mod_junction_and_keeps_a_yes_on_a_mod_refusal() {
        let root = tempfile::tempdir().expect("a folder");
        let (job, receiver) = play_job(root.path());
        add_mod(root.path(), &job, "Mod");
        let game_mods = job.data.path().join("game/mods-windows");
        fs::create_dir_all(&game_mods).expect("the game's mods folder");
        fs::write(game_mods.join("m.asi"), b"code").expect("what the game loads");

        let ready = match job.prepare() {
            Ok(ready) => ready,
            Err(refused) => panic!("the start failed: {}", refused.sentence),
        };
        let start = ready.larp.clone();
        assert_eq!(ready.larp_exe, start.join("bin/larp.exe"));
        let link = start.join("bin/mods");
        assert!(
            fs::symlink_metadata(&link)
                .expect("the junction")
                .is_symlink()
        );
        assert_eq!(
            junction::get_target(&link).expect("the junction's target"),
            game_mods
        );
        assert_eq!(
            fs::read(link.join("m.asi")).expect("the mod's file"),
            b"code"
        );
        fs::symlink_metadata(start.join("mods")).unwrap_err();
        while receiver.try_recv().is_ok() {}

        // A person's `mods` folder at the top refuses Play by its path, and sends no Unready.
        let top = start.join("mods");
        fs::create_dir_all(&top).expect("the person's top mods");
        fs::write(top.join("own.asi"), b"mine").expect("the person's mod");
        let Err(refused) = job.prepare() else {
            panic!("the person's top mods were not refused");
        };
        assert_eq!(
            refused.sentence,
            words::setup_error(&SetupError::Mods(mods::Error::OwnFolder(top.clone())))
        );
        assert!(
            matches!(&refused.cause, Cause::Mods(error) if error.still_holds(job.data.path())),
            "{:?}",
            refused.sentence
        );
        let mut told_unready = false;
        while let Ok(message) = receiver.try_recv() {
            if let Message::Job(_, Told::Unready) = message {
                told_unready = true;
            }
        }
        assert!(!told_unready, "a mod refusal took a yes back");
        assert_eq!(
            fs::read(top.join("own.asi")).expect("the person's mod"),
            b"mine"
        );
    }

    /// MW-9: a too-long mod path stays in the Play refusal's cause while the mod is on, and lets
    /// the sentence go once it is turned off.
    #[test]
    fn a_too_long_refusal_is_a_cause_until_the_mod_is_turned_off() {
        let root = tempfile::tempdir().expect("a folder");
        let (job, _receiver) = play_job(root.path());
        add_mod(root.path(), &job, "Mod");
        let cause = Cause::of_setup(SetupError::TooLong(setup::TooLong {
            name: "Mod".to_owned(),
            path: job.data.path().join("long"),
        }));
        assert!(cause.holds(job.data.path()));
        let store = mods::Store::read(job.data.path()).expect("the store");
        let item = store
            .installed()
            .iter()
            .find(|item| item.name() == "Mod")
            .expect("the mod");
        mods::set_enabled(&job.data, item, false).expect("turn the mod off");
        assert!(!cause.holds(job.data.path()));
    }
}
