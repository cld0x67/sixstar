//! The start on Windows: `larp.exe` itself, as larp documents its direct start, with the variables
//! the launcher of larp's Windows package sets, in a job that ends with the launcher. There is no
//! sandbox on Windows. Untested on Windows.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::windows::io::AsHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::graphics;
use super::lock::GameLock;
use crate::engine::find;
use crate::engine::list::{
    CardMaker, Fault, LetThrough, Overrides, Place, Setting, Variable, excerpt, row_named,
};
use crate::engine::setup::Ready;
use crate::engine::state::Settings;
use crate::engine::state::history;
use crate::engine::update::Updates;
use crate::engine::watch::{self, Ended, Ending, Status, Summary, Watch};
use crate::windows::{Command, Job, Message, Process};

/// What larp's package holds in `bin\` besides `larp.exe`, each named to larp by its variable.
const BIN: &str = "bin";
const BESIDE_LARP: [(&str, &str); 3] = [
    ("LARP_SHADER_REPLACE", "shader-replace"),
    ("LARP_DLSS_PATH", "dlss"),
    ("LARP_FSR_PATH", "fsr"),
];
/// larp's own launcher removes every variable of the launcher's with this beginning first.
const LARP_PREFIX: &[u8] = b"LARP_";
/// Where larp's `startup-report` and `zip-logs` look for the last run's log, below the larp folder.
const LARP_LOGS: &str = "logs";
const LARP_LOG: &str = "play.log";

/// What the start is made from.
#[derive(Debug, Clone, Copy)]
pub struct Inputs<'a> {
    pub settings: &'a Settings,
    /// The preset's settings and the person's single changes, as plain values: of two with one
    /// name, the later one counts.
    pub preset: &'a [Setting],
    pub ready: &'a Ready,
    /// The game's exe as larp gets it, a full path.
    pub exe: &'a Path,
    /// The data folder, whose lock keeps a second game of it from starting.
    pub data_folder: &'a Path,
    /// The run log, which larp's output goes into.
    pub log: &'a Path,
}

/// Everything larp is started with: one value, built without starting anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    /// `<larp>\bin\larp.exe`.
    pub program: PathBuf,
    /// Each argument as larp gets it.
    pub arguments: Vec<OsString>,
    /// The larp folder, which holds `bin\`.
    pub folder: PathBuf,
    /// What the start sets over the launcher's own environment, from which every `LARP_*` is
    /// removed first.
    pub variables: BTreeMap<OsString, OsString>,
    pub log: PathBuf,
    pub data_folder: PathBuf,
    /// What the start writes into larp's own files before larp runs, and what it refuses.
    pub graphics: graphics::Planned,
    /// Whether the lists are off for this start.
    pub overrides: Overrides,
    /// What the lists let through, for the run log and the report.
    pub let_through: LetThrough,
    /// Saved entries a list refuses with the switch off: left out of the start and named.
    pub left_out: Vec<LeftOut>,
}

/// A saved entry left out of a start with the switch off, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftOut {
    pub name: String,
    pub why: String,
}

/// Why the start cannot be made.
#[derive(Debug, thiserror::Error)]
pub enum PlanError {
    #[error("larp needs the game's exe as a full path, not {}", path.display())]
    NotAbsolute { path: PathBuf },
    /// A variable of the person's that the table of settings does not allow.
    #[error("the setting is refused: {0}")]
    Setting(Fault),
}

/// Why the game was not started. Nothing of it runs after any of these.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("a game of this data folder runs already")]
    AlreadyRunning,
    #[error("cannot use {}: {source}", path.display())]
    File { path: PathBuf, source: io::Error },
    #[error("larp could not be started: {0}")]
    Start(io::Error),
}

/// A game that was started. It runs until it ends by itself or [`Self::stop`] ends it, and ends
/// with the launcher.
#[derive(Debug)]
pub struct Game {
    inner: Arc<Inner>,
    watch: Watch,
    log: PathBuf,
    /// The run's entry in the data folder's history, when this game is recorded.
    history: Option<history::Running>,
    larp: PathBuf,
    _lock: GameLock,
}

/// Stops a game from another thread.
#[derive(Debug, Clone)]
pub struct Stopper(Arc<Inner>);

/// How a game ended.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub ending: Ending,
    /// What larp counted in the world, when the game reached it.
    pub ran: Option<Summary>,
    /// The run log, which holds all larp wrote.
    pub log: PathBuf,
    /// The copy of the run log where larp's own tools look for it, when it could be made.
    pub larp_log: Option<PathBuf>,
}

#[derive(Debug)]
struct Inner {
    job: Job,
    stopped: AtomicBool,
    run: Mutex<Run>,
    changed: Condvar,
    /// When [`Inner::stop`] was first accepted, in Windows' ticks since 1601.
    stopped_at: Mutex<Option<u64>>,
    /// How long after that the last larp process it followed ended, from Windows' own exit times.
    stopped_after: Mutex<Option<Duration>>,
}

/// Whether the job still holds a process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Run {
    Running,
    /// The job is empty; `code` is its last process's exit code, where Windows said it.
    Empty {
        code: Option<i32>,
    },
}

impl Settings {
    pub(crate) fn launch_overrides(&self) -> impl Iterator<Item = (&String, &String)> {
        self.extra_variables.iter()
    }
}

/// Builds what larp is started with. Looks at the larp folder, and writes nothing.
///
/// # Errors
///
/// A [`PlanError`] when the exe is no full path or a setting of the person is refused.
pub fn plan(inputs: &Inputs<'_>) -> Result<Start, PlanError> {
    let Inputs {
        settings,
        preset,
        ready,
        exe,
        data_folder,
        log,
    } = *inputs;
    if !exe.is_absolute() {
        return Err(PlanError::NotAbsolute {
            path: exe.to_owned(),
        });
    }
    let overrides = Overrides::of(settings);
    let mut variables = BTreeMap::new();
    let mut set = |name: &str, value: &OsStr| {
        variables.insert(OsString::from(name), value.to_owned());
    };
    set("LARP_CACHE_DIR", ready.caches.as_os_str());
    set("LARP_DATA_DIR", ready.saves.as_os_str());
    let title_id = settings
        .game_folder
        .as_deref()
        .and_then(|folder| find::title_id(folder).ok())
        .unwrap_or(0);
    let title_folder = ready.saves.join(format!("{title_id:08X}"));
    set(
        "LARP_CONTROLS_INI",
        title_folder.join("controls.ini").as_os_str(),
    );
    let bin = ready.larp.join(BIN);
    for (name, folder) in BESIDE_LARP {
        let folder = bin.join(folder);
        if folder.is_dir() {
            set(name, folder.as_os_str());
        }
    }
    set("LARP_TRAINER", OsStr::new("1"));
    // The Intel Arc package's own launcher asks the driver for its crash reports.
    if ready.maker == CardMaker::Intel {
        set("LARP_D3D12_DRED", OsStr::new("1"));
    }
    let own_names: BTreeSet<OsString> = variables.keys().cloned().collect();
    // A typed entry that names a table row by any name keeps that row's place when the switch is
    // on; a row saved in larp's files goes to them through the preset, validated like a table
    // setting.
    let mut typed_file_settings: Vec<Setting> = Vec::new();
    if overrides.lists_off() {
        for (name, value) in settings.launch_overrides() {
            let Some(allowed) = row_named(name) else {
                continue;
            };
            if allowed.place != Place::File {
                continue;
            }
            let setting = overrides
                .setting(allowed.name, value, None)
                .map_err(PlanError::Setting)?;
            if setting.is_default() {
                continue;
            }
            typed_file_settings.push(setting);
        }
    }
    let accepted: Vec<Setting> = preset
        .iter()
        .filter_map(|setting| {
            let checked = match setting.custom() {
                Some((section, key)) => overrides.setting(key, setting.value(), Some(section)),
                None => overrides.setting(setting.name(), setting.value(), None),
            };
            checked.ok()
        })
        .chain(typed_file_settings)
        .collect();
    let own = graphics::own_defaults(None, &ready.larp_exe);
    let prepared = graphics::prepare(
        data_folder,
        &ready.saves,
        title_id,
        settings,
        &accepted,
        &own,
    );
    let mut larp_arguments: Vec<(String, String)> = Vec::new();
    for setting in &accepted {
        // A key the table lacks goes to larp's files alone.
        let Some(allowed) = setting.allowed() else {
            continue;
        };
        // The Proton page's switches decide these names on Linux; Windows has no such page.
        if setting.switch_decided() {
            continue;
        }
        if allowed.f10.is_some() {
            if let Some(place) = prepared.routes.get(allowed.name) {
                take_setting(setting, *place, &mut variables, &mut larp_arguments);
            }
            continue;
        }
        take_setting(setting, allowed.place, &mut variables, &mut larp_arguments);
    }
    let mut let_through = LetThrough::default();
    let mut left_out: Vec<LeftOut> = Vec::new();
    let mut typed_variables: Vec<(String, String)> = Vec::new();
    let mut typed_report: Vec<String> = Vec::new();
    for (name, value) in settings.launch_overrides() {
        if !overrides.lists_off() {
            match Setting::new(name, value) {
                Ok(setting) => {
                    if setting.is_default() {
                        continue;
                    }
                    take_setting(
                        &setting,
                        setting.place(),
                        &mut variables,
                        &mut larp_arguments,
                    );
                }
                Err(why) => left_out.push(LeftOut {
                    name: name.clone(),
                    why: why.to_string(),
                }),
            }
            continue;
        }
        if let Some(allowed) = row_named(name) {
            let setting = overrides
                .setting(allowed.name, value, None)
                .map_err(PlanError::Setting)?;
            if setting.is_default() {
                continue;
            }
            let taken = overrides.taken_by_sixstar(OsStr::new(name))
                || overrides.taken_by_sixstar(OsStr::new(allowed.name))
                || own_names.iter().any(|own| {
                    same_env_name(own.as_os_str(), OsStr::new(name))
                        || same_env_name(own.as_os_str(), OsStr::new(allowed.name))
                });
            if taken {
                let_through.taken.push(name.clone());
                continue;
            }
            let refused_strict = Overrides::strict()
                .setting(allowed.name, value, None)
                .is_err();
            match allowed.place {
                Place::Variable => {
                    typed_variables.push((allowed.name.to_owned(), value.clone()));
                    if refused_strict {
                        typed_report.push(allowed.name.to_owned());
                    }
                }
                Place::Argument => {
                    match larp_arguments
                        .iter_mut()
                        .find(|(known, _)| known == allowed.name)
                    {
                        Some((_, old)) => value.clone_into(old),
                        None => {
                            larp_arguments.push((allowed.name.to_owned(), value.clone()));
                        }
                    }
                    if refused_strict {
                        typed_report.push(allowed.name.to_owned());
                    }
                }
                Place::File => {}
            }
            continue;
        }
        // With the lists off, the person's typed entries cross as variables: any name and value
        // the system can store, except the names SixStar itself gives the game.
        if let Some(fault) = Overrides::variable_name_fault(OsStr::new(name)) {
            return Err(PlanError::Setting(fault));
        }
        let taken = overrides.taken_by_sixstar(OsStr::new(name))
            || own_names
                .iter()
                .any(|own| same_env_name(own.as_os_str(), OsStr::new(name)));
        match (overrides.variable(OsStr::new(name)), taken) {
            (Variable::Refused, _) => {
                return Err(PlanError::Setting(Fault::UnknownSetting(excerpt(name))));
            }
            (Variable::Taken, _) | (Variable::Allowed, true) => {
                let_through.taken.push(name.clone());
            }
            (Variable::Allowed, false) => {
                if let Some(fault) = Overrides::variable_value_fault(value) {
                    return Err(PlanError::Setting(fault));
                }
                typed_variables.push((name.clone(), value.clone()));
                typed_report.push(name.clone());
            }
        }
    }
    for (name, value) in typed_variables {
        variables.retain(|known, _| !same_env_name(known, OsStr::new(&name)));
        variables.insert(name.into(), value.into());
    }
    let_through.variables.extend(typed_report);
    if overrides.lists_off() {
        for setting in &accepted {
            let checked = match setting.custom() {
                Some((section, key)) => {
                    Overrides::strict().setting(key, setting.value(), Some(section))
                }
                None => Overrides::strict().setting(setting.name(), setting.value(), None),
            };
            if checked.is_err() && !let_through.settings.contains(&setting.name().to_owned()) {
                let_through.settings.push(setting.name().to_owned());
            }
        }
    }
    let mut arguments: Vec<OsString> = vec!["run".into(), exe.into(), "--execute".into()];
    arguments.extend(
        larp_arguments
            .into_iter()
            .flat_map(<[String; 2]>::from)
            .map(OsString::from),
    );
    Ok(Start {
        program: ready.larp_exe.clone(),
        arguments,
        folder: ready.larp.clone(),
        variables,
        log: log.to_owned(),
        data_folder: data_folder.to_owned(),
        graphics: prepared.planned,
        overrides,
        let_through,
        left_out,
    })
}

/// Whether two variable names are the same on Windows: environment names ignore letter case.
fn same_env_name(one: &OsStr, other: &OsStr) -> bool {
    match (one.to_str(), other.to_str()) {
        (Some(one), Some(other)) => one.eq_ignore_ascii_case(other),
        _ => one == other,
    }
}

/// A setting the start gives larp by variable or argument, unless it is larp's default sentinel.
fn take_setting(
    setting: &Setting,
    place: Place,
    variables: &mut BTreeMap<OsString, OsString>,
    larp_arguments: &mut Vec<(String, String)>,
) {
    if setting.is_default() {
        return;
    }
    match place {
        Place::Variable => {
            variables.insert(setting.name().into(), setting.value().into());
        }
        Place::Argument => {
            match larp_arguments
                .iter_mut()
                .find(|(known, _)| known == setting.name())
            {
                Some((_, old)) => setting.value().clone_into(old),
                None => {
                    larp_arguments.push((setting.name().to_owned(), setting.value().to_owned()))
                }
            }
        }
        Place::File => {}
    }
}

/// Starts the game as `start` says: `larp.exe` directly, without a console window, in a job that
/// holds every process it starts from its first instruction on. Its output and errors go into the
/// run log; it inherits no handle of the launcher's but those three.
///
/// # Errors
///
/// A [`StartError`]; the game has not started then, and nothing of it runs.
pub fn start(start: &Start) -> Result<Game, StartError> {
    let file = |path: &Path| {
        let path = path.to_owned();
        move |source| StartError::File { path, source }
    };
    let lock = GameLock::take_for_game(&start.data_folder)
        .map_err(file(&start.data_folder))?
        .ok_or(StartError::AlreadyRunning)?;
    for name in ["LARP_CACHE_DIR", "LARP_DATA_DIR"] {
        if let Some(folder) = start.variables.get(OsStr::new(name)) {
            let folder = Path::new(folder);
            if folder.starts_with(start.data_folder.join("save-store")) {
                crate::engine::saves::require_folder(&start.data_folder, folder)
                    .map_err(file(folder))?;
            } else {
                crate::engine::saves::prepare_folder(&start.data_folder, folder)
                    .map_err(file(folder))?;
            }
        }
    }
    graphics::commit(&start.graphics, &start.data_folder).map_err(|failure| StartError::File {
        path: failure.path,
        source: io::Error::other(failure.reason),
    })?;
    let mut log = OpenOptions::new()
        .append(true)
        .create(true)
        .open(&start.log)
        .map_err(file(&start.log))?;
    if start.overrides.lists_off() {
        let text = format!("sixstar: lists off, let through: {}\n", start.let_through);
        io::Write::write_all(&mut log, text.as_bytes()).map_err(file(&start.log))?;
    }
    let errors = log.try_clone().map_err(file(&start.log))?;
    let input = File::open("NUL").map_err(StartError::Start)?;
    let environment = environment(env::vars_os(), &start.variables);
    let job = Job::new().map_err(StartError::Start)?;
    let started = Instant::now();
    let root = job
        .start(&Command {
            program: &start.program,
            arguments: &start.arguments,
            environment: Some(&environment),
            folder: Some(&start.folder),
            input: input.as_handle(),
            output: log.as_handle(),
            errors: errors.as_handle(),
        })
        .map_err(StartError::Start)?;
    let inner = Arc::new(Inner {
        job,
        stopped: AtomicBool::new(false),
        run: Mutex::new(Run::Running),
        changed: Condvar::new(),
        stopped_at: Mutex::new(None),
        stopped_after: Mutex::new(None),
    });
    let program = start.program.file_name().map(OsStr::to_owned);
    let follower = Arc::clone(&inner);
    let followed = thread::Builder::new()
        .name("game".to_owned())
        .spawn(move || follow(&follower, root, program));
    if let Err(error) = followed {
        // Nobody would learn of its end.
        if let Err(_ending_anyway) = inner.job.terminate() {}
        return Err(StartError::Start(error));
    }
    Ok(Game {
        inner,
        watch: Watch::new(start.log.clone(), started),
        log: start.log.clone(),
        history: None,
        larp: start.folder.clone(),
        _lock: lock,
    })
}

impl Start {
    /// Starts the game as [`start`] does, and once it runs keeps the versions `updates` gave as the
    /// ones the person has: the versions last played.
    ///
    /// # Errors
    ///
    /// As [`start`].
    pub fn start_for_person(&self, updates: &Updates) -> Result<Game, StartError> {
        let game = start(self)?;
        // When the folder cannot keep it, nothing is recorded and the list in use names the next
        // start, as when the time of a check cannot be saved.
        if let Err(_unsaved) = updates.started() {}
        Ok(game)
    }
}

impl Game {
    /// Keeps this game's run in the data folder's history: its entry is brought up to date while
    /// it runs and ended with how it ended when [`Self::wait`] returns.
    pub fn record(&mut self, run: history::Running) {
        self.history = Some(run);
    }

    /// What the log said so far. Asked every [`watch::INTERVAL`], it knows what larp writes within
    /// a second.
    pub fn status(&mut self) -> Status {
        if let Some(run) = &mut self.history
            && let Err(error) = run.keep()
        {
            history_failed(&self.log, "keeping the run", &error);
        }
        let processor_time = self.inner.job.processor_time().unwrap_or_default();
        self.watch.poll(Instant::now(), processor_time)
    }

    /// Whether the job is empty: the game, a `larp.exe` it started in its place, and what they
    /// left behind have all ended. [`Self::wait`] then returns at once.
    #[must_use]
    pub fn has_ended(&self) -> bool {
        *lock(&self.inner.run) != Run::Running
    }

    /// Ends the game and everything in its job.
    ///
    /// # Errors
    ///
    /// When Windows refuses to end it.
    pub fn stop(&self) -> io::Result<()> {
        self.inner.stop()
    }

    /// How long after [`Self::stop`] Windows ended the last larp process of the game it followed
    /// (the started larp and any process running the same program it replaced itself with), from
    /// the kernel's own exit times, or until its job was seen empty when none of them ended after
    /// the Stop; `None` while the game has not ended and when it ended without a Stop.
    #[must_use]
    pub fn stopped_after(&self) -> Option<Duration> {
        *lock(&self.inner.stopped_after)
    }

    /// Stops the game from another thread.
    #[must_use]
    pub fn stopper(&self) -> Stopper {
        Stopper(Arc::clone(&self.inner))
    }

    /// Waits until the job is empty, judges the run, and copies its log to where larp's own tools
    /// look for it.
    #[must_use]
    pub fn wait(mut self) -> Outcome {
        let code = self.inner.wait();
        let ended = if self.inner.stopped.load(Ordering::SeqCst) {
            Ended::Stopped
        } else {
            Ended::ByItself { code }
        };
        let (ending, ran) = self.watch.end_measured(ended);
        if let Some(run) = self.history.take()
            && let Err(error) = run.end(&ending.verdict, ran.as_ref())
        {
            history_failed(&self.log, "ending the run", &error);
        }
        let larp_log = mirror(&self.log, &self.larp);
        Outcome {
            ending,
            ran,
            log: self.log,
            larp_log,
        }
    }
}

/// Writes a failure of the run history into the run log; neither the start nor the end of a game
/// stops for it. A folder that is no longer the claimed one gets no line either.
fn history_failed(log: &Path, step: &str, error: &history::HistoryError) {
    if matches!(error, history::HistoryError::Changed { .. }) {
        return;
    }
    if let Ok(mut file) = OpenOptions::new().append(true).create(true).open(log) {
        let line = format!("sixstar: run history, {step}: {error}\n");
        drop(io::Write::write_all(&mut file, line.as_bytes()));
    }
}

impl Stopper {
    /// As [`Game::stop`].
    ///
    /// # Errors
    ///
    /// As [`Game::stop`].
    pub fn stop(&self) -> io::Result<()> {
        self.0.stop()
    }
}

impl Inner {
    /// The mark goes first: a game that ends of the stop must already count as stopped. A stop
    /// Windows refuses takes the mark back.
    fn stop(&self) -> io::Result<()> {
        self.stopped.store(true, Ordering::SeqCst);
        let first = {
            let mut asked = lock(&self.stopped_at);
            let first = asked.is_none();
            if first {
                *asked = now_in_ticks();
            }
            first
        };
        let stopped = self.job.terminate();
        if stopped.is_err() {
            self.stopped.store(false, Ordering::SeqCst);
            if first {
                *lock(&self.stopped_at) = None;
            }
        }
        stopped
    }

    fn wait(&self) -> Option<i32> {
        let mut run = lock(&self.run);
        loop {
            if let Run::Empty { code } = *run {
                return code;
            }
            run = self
                .changed
                .wait(run)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// Follows the job until it is empty, and keeps the exit code of the larp process that ended last:
/// a larp that started a new `larp.exe` and ended, as its restart does, leaves the new one's code.
fn follow(inner: &Inner, root: Process, program: Option<OsString>) {
    let program = program.map(OsString::into_encoded_bytes);
    let mut processes = vec![root];
    loop {
        match inner.job.next(watch::INTERVAL) {
            Ok(Some(Message::Started(id))) => {
                // One that ended at once is gone already; the job counts it all the same.
                if !processes.iter().any(|process| process.id() == id)
                    && let Ok(process) = Process::open(id)
                    && runs_larp(&process, program.as_deref())
                {
                    processes.push(process);
                }
                continue;
            }
            Ok(Some(Message::Other)) => continue,
            Ok(Some(Message::Empty) | None) => {}
            Err(_) => thread::sleep(watch::INTERVAL),
        }
        // Windows may drop a message of the port; the count of the job's processes decides.
        if inner.job.active_processes().is_ok_and(|active| active == 0) {
            break;
        }
    }
    // A job can count no process while Windows still takes the last one down, and only one that is
    // gone has its code and its end.
    for process in &processes {
        process.wait(TAKEN_DOWN);
    }
    let code = last_exit_code(&processes);
    // A larp the stop ended before it was opened here gave no time: the empty job's stands in.
    let stopped_after = lock(&inner.stopped_at).map(|asked| {
        let ended = last_exit_time(&processes)
            .filter(|ended| *ended >= asked)
            .or_else(now_in_ticks)
            .unwrap_or(asked);
        Duration::from_nanos(ended.saturating_sub(asked).saturating_mul(100))
    });
    *lock(&inner.stopped_after) = stopped_after;
    *lock(&inner.run) = Run::Empty { code };
    inner.changed.notify_all();
}

/// Whether `process` runs the larp program the game was started with. Windows' console host and
/// helpers larp leaves in the job end with codes of their own, which are not the game's.
fn runs_larp(process: &Process, program: Option<&[u8]>) -> bool {
    let Some(program) = program else {
        return false;
    };
    process.image().is_ok_and(|image| {
        image
            .file_name()
            .is_some_and(|name| name.as_encoded_bytes().eq_ignore_ascii_case(program))
    })
}

/// The exit code of the larp process that ended last, as larp documents its codes: signed.
fn last_exit_code(processes: &[Process]) -> Option<i32> {
    processes
        .iter()
        .enumerate()
        .filter_map(|(order, process)| {
            let ended = process.exit_time().ok()?;
            let code = process.exit_code().ok()?;
            Some(((ended, order), code))
        })
        .max_by_key(|(when, _)| *when)
        .map(|(_, code)| i32::from_ne_bytes(code.to_ne_bytes()))
}

/// When the larp process that ended last ended, in Windows' ticks since 1601, where Windows said.
fn last_exit_time(processes: &[Process]) -> Option<u64> {
    processes
        .iter()
        .filter_map(|process| process.exit_time().ok())
        .max()
}

/// How long Windows may take to finish a process its job counts no more.
const TAKEN_DOWN: Duration = Duration::from_secs(10);

/// Windows counts time in 100 ns ticks since 1601; Unix counts seconds from 1970.
const EPOCH_TICKS: u64 = 11_644_473_600 * 10_000_000;

/// The time now, as Windows gives the end of a process.
fn now_in_ticks() -> Option<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(windows_ticks)
}

/// A time since the Unix epoch in Windows' 100 ns ticks since 1601, as process exit times are given.
fn windows_ticks(since: Duration) -> u64 {
    since
        .as_secs()
        .saturating_mul(10_000_000)
        .saturating_add(u64::from(since.subsec_nanos() / 100))
        .saturating_add(EPOCH_TICKS)
}

/// The launcher's own environment without its `LARP_*` and without what the start sets, then what
/// the start sets. Windows takes names without regard to case.
fn environment(
    own: impl IntoIterator<Item = (OsString, OsString)>,
    variables: &BTreeMap<OsString, OsString>,
) -> Vec<(OsString, OsString)> {
    let same = |a: &OsStr, b: &OsStr| {
        a.as_encoded_bytes()
            .eq_ignore_ascii_case(b.as_encoded_bytes())
    };
    let mut all: Vec<(OsString, OsString)> = own
        .into_iter()
        .filter(|(name, _)| {
            let larps = name
                .as_encoded_bytes()
                .get(..LARP_PREFIX.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(LARP_PREFIX));
            !larps && !variables.keys().any(|set| same(set, name))
        })
        .collect();
    all.extend(
        variables
            .iter()
            .map(|(name, value)| (name.clone(), value.clone())),
    );
    all
}

/// Copies the run log to `<larp>\logs\play.log`, where larp's `startup-report` and `zip-logs`
/// look. The copy is a file of its own: a link to the release's file would write into the
/// release.
fn mirror(log: &Path, larp: &Path) -> Option<PathBuf> {
    if !larp.is_dir() {
        return None;
    }
    let logs = larp.join(LARP_LOGS);
    fs::create_dir_all(&logs).ok()?;
    let copy = logs.join(LARP_LOG);
    match fs::remove_file(&copy) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return None,
        Ok(()) | Err(_) => {}
    }
    fs::copy(log, &copy).ok()?;
    Some(copy)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl fmt::Display for Start {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "program: {}", self.program.display())?;
        writeln!(f, "arguments:")?;
        for argument in &self.arguments {
            writeln!(f, "  {}", argument.to_string_lossy())?;
        }
        writeln!(f, "folder: {}", self.folder.display())?;
        writeln!(f, "variables, over the launcher's own without its LARP_*:")?;
        for (name, value) in &self.variables {
            writeln!(
                f,
                "  {}={}",
                name.to_string_lossy(),
                value.to_string_lossy()
            )?;
        }
        writeln!(f, "log: {}", self.log.display())?;
        writeln!(f, "sandbox: none on Windows")?;
        if self.overrides.lists_off() {
            writeln!(f, "lists: off, let through: {}", self.let_through)?;
        }
        for left_out in &self.left_out {
            // PLACEHOLDER(copy)
            writeln!(f, "left out: {}: {}", left_out.name, left_out.why)?;
        }
        writeln!(f, "graphics files:")?;
        if let Some(refusal) = &self.graphics.refuse {
            writeln!(
                f,
                "  refused: cannot use {}: {}",
                refusal.path.display(),
                refusal.reason
            )?;
            return Ok(());
        }
        for file in &self.graphics.files {
            if file.values.is_empty() {
                writeln!(f, "  {}: (none)", file.name)?;
                continue;
            }
            let listed: Vec<String> = file
                .values
                .iter()
                .map(|(key, value)| format!("{key} = {value}"))
                .collect();
            writeln!(f, "  {}: {}", file.name, listed.join(", "))?;
        }
        Ok(())
    }
}
