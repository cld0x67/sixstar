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
use super::saved::{self, LeftOut};
use crate::engine::builds;
use crate::engine::find;
use crate::engine::list::{CardMaker, Engine, LetThrough, Overrides, Place, Rules, Setting};
use crate::engine::setup::Ready;
use crate::engine::state::Settings;
use crate::engine::state::history;
use crate::engine::update::Updates;
use crate::engine::victory::{self, Folders};
use crate::engine::watch::{self, Ended, Ending, Status, Summary, Watch};
use crate::windows::{Command, Job, Message, Process};

/// The folders larp looks for beside its own program, each named to larp by its variable.
const BESIDE_LARP: [(&str, &str); 3] = [
    ("LARP_SHADER_REPLACE", "shader-replace"),
    ("LARP_DLSS_PATH", "dlss"),
    ("LARP_FSR_PATH", "fsr"),
];
/// Where larp's `startup-report` and `zip-logs` look for the last run's log, below the larp folder.
pub(crate) const LARP_LOGS: &str = "logs";
pub(crate) const LARP_LOG: &str = "play.log";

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
    /// The installed build that starts in larp's place, with the rows and swaps its list entry
    /// or record names.
    pub build: Option<&'a builds::Installed>,
}

/// Everything larp is started with: one value, built without starting anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    /// `<larp>\bin\larp.exe` for the official package, or the chosen build's executable where
    /// its release holds it.
    pub program: PathBuf,
    /// Each argument as larp gets it.
    pub arguments: Vec<OsString>,
    /// The larp folder the game starts in: the release's root.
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
    /// Saved entries the lists refuse: left out of the start and named.
    pub left_out: Vec<LeftOut>,
    /// The folders that hold what the setup found in the place of the build's program, of its
    /// `SDL3.dll` or of its Direct3D files.
    pub set_aside: BTreeSet<PathBuf>,
    /// The files of the build the setup put back, by their places in its folder.
    pub put_back: BTreeSet<PathBuf>,
    /// The installed build this start runs, whose record takes the list's rules at the start.
    pub build: Option<builds::Installed>,
}

/// Why the start cannot be made.
#[derive(Debug, thiserror::Error)]
pub enum PlanError {
    #[error("larp needs the game's exe as a full path, not {}", path.display())]
    NotAbsolute { path: PathBuf },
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
    /// The larp folder, whose own tools look for a copy of the log; none for VIctory.
    larp: Option<PathBuf>,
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
/// A [`PlanError`] when the exe is no full path.
pub fn plan(inputs: &Inputs<'_>) -> Result<Start, PlanError> {
    let Inputs {
        settings,
        preset,
        ready,
        exe,
        data_folder,
        log,
        build,
    } = *inputs;
    if !exe.is_absolute() {
        return Err(PlanError::NotAbsolute {
            path: exe.to_owned(),
        });
    }
    if let Some(build) = build.filter(|build| build.is_victorys()) {
        return Ok(victorys_plan(inputs, build));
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
    let beside = ready.larp_exe.parent().unwrap_or(&ready.larp_exe);
    for (name, folder) in BESIDE_LARP {
        let folder = beside.join(folder);
        if folder.is_dir() {
            set(name, folder.as_os_str());
        }
    }
    set("LARP_TRAINER", OsStr::new("1"));
    // A previous run ended by Stop leaves larp's safe-mode marker; an explicit off skips its
    // recovery prompt.
    set("LARP_SAFE_MODE", OsStr::new("0"));
    // The Intel Arc package's own launcher asks the driver for its crash reports.
    if ready.official && ready.maker == Some(CardMaker::Intel) {
        set("LARP_D3D12_DRED", OsStr::new("1"));
    }
    let own_names: BTreeSet<OsString> = variables.keys().cloned().collect();
    let accepted = saved::given(settings, preset);
    let own = graphics::own_defaults(None, &ready.larp_exe);
    let empty = Rules::default();
    let rules = build.map_or(&empty, |build| &build.rules);
    let prepared = graphics::prepare(
        data_folder,
        &ready.saves,
        title_id,
        settings,
        &accepted,
        &own,
        rules,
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
            if let Some((place, value)) = prepared.routes.get(allowed.name) {
                take_setting(
                    setting.name(),
                    value,
                    *place,
                    &mut variables,
                    &mut larp_arguments,
                );
            }
            continue;
        }
        take_setting(
            setting.name(),
            setting.value(),
            allowed.place,
            &mut variables,
            &mut larp_arguments,
        );
    }
    let saved::Typed {
        rows,
        variables: typed_variables,
        mut let_through,
        left_out: typed_left_out,
    } = saved::typed(settings, &own_names);
    for setting in &rows {
        take_setting(
            setting.name(),
            setting.value(),
            setting.place(),
            &mut variables,
            &mut larp_arguments,
        );
    }
    for (name, value) in typed_variables {
        variables.retain(|known, _| !known.eq_ignore_ascii_case(&name));
        variables.insert(name.into(), value.into());
    }
    let_through.settings = saved::beyond_the_table(&accepted);
    let mut left_out = saved::left_out_changes(settings);
    left_out.extend(typed_left_out);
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
        set_aside: ready.set_aside.clone(),
        put_back: ready.put_back.clone(),
        build: build.cloned(),
    })
}

/// What VIctory is started with: its own folders and the variables typed on the Proton page that
/// larp does not read alone.
fn victorys_plan(inputs: &Inputs<'_>, build: &builds::Installed) -> Start {
    let Inputs { settings, exe, .. } = *inputs;
    let folders = Folders::of(inputs.data_folder, &build.id);
    let paths = victory::paths(&folders, build, exe)
        .into_iter()
        .map(|(name, path)| (name.into(), path.into()));
    let switches = victory::switches(settings.hdr).map(|(name, value)| (name.into(), value.into()));
    let mut variables: BTreeMap<OsString, OsString> = paths.chain(switches).collect();
    let own_names: BTreeSet<OsString> = variables.keys().cloned().collect();
    let saved::Typed {
        rows,
        variables: typed_variables,
        let_through,
        left_out,
    } = saved::typed(settings, &own_names).without_larps();
    let typed_rows = rows
        .iter()
        .map(|row| (row.name().to_owned(), row.value().to_owned()));
    for (name, value) in typed_rows.chain(typed_variables) {
        variables.retain(|known, _| !known.eq_ignore_ascii_case(&name));
        variables.insert(name.into(), value.into());
    }
    Start {
        program: inputs.ready.larp_exe.clone(),
        arguments: vec!["run".into(), exe.into(), "--execute".into()],
        folder: inputs.ready.larp.clone(),
        variables,
        log: inputs.log.to_owned(),
        data_folder: inputs.data_folder.to_owned(),
        graphics: graphics::Planned::default(),
        overrides: Overrides::of(settings).with_engine(Engine::Victory),
        let_through,
        left_out,
        set_aside: BTreeSet::new(),
        put_back: BTreeSet::new(),
        build: Some(build.clone()),
    }
}

/// The paths in one line, which stays readable when a whole folder of files was gone.
fn listed(paths: &BTreeSet<PathBuf>) -> String {
    const NAMED: usize = 5;
    let named: Vec<String> = paths
        .iter()
        .take(NAMED)
        .map(|path| path.display().to_string())
        .collect();
    let named = named.join(", ");
    match paths.len().saturating_sub(NAMED) {
        0 => named,
        more => format!("{named} and {more} more"),
    }
}

/// A setting the start gives larp by variable or argument.
fn take_setting(
    name: &str,
    value: &str,
    place: Place,
    variables: &mut BTreeMap<OsString, OsString>,
    larp_arguments: &mut Vec<(String, String)>,
) {
    match place {
        Place::Variable => {
            variables.insert(name.into(), value.into());
        }
        Place::Argument => match larp_arguments.iter_mut().find(|(known, _)| known == name) {
            Some((_, old)) => value.clone_into(old),
            None => larp_arguments.push((name.to_owned(), value.to_owned())),
        },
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
    if let Some(build) = &start.build {
        builds::keep_rules(&start.data_folder, build).map_err(|error| StartError::File {
            path: start.data_folder.clone(),
            source: io::Error::other(error.to_string()),
        })?;
    }
    if let Some(build) = start.build.as_ref().filter(|build| build.is_victorys()) {
        victory::prepare(&start.data_folder, build)
            .map_err(|(path, source)| StartError::File { path, source })?;
    }
    let mut log = OpenOptions::new()
        .append(true)
        .create(true)
        .open(&start.log)
        .map_err(file(&start.log))?;
    if start.overrides.lists_off() {
        let text = format!("sixstar: lists off, let through: {}\n", start.let_through);
        io::Write::write_all(&mut log, text.as_bytes()).map_err(file(&start.log))?;
    }
    for left_out in &start.left_out {
        let text = format!("sixstar: left out: {left_out}\n");
        io::Write::write_all(&mut log, text.as_bytes()).map_err(file(&start.log))?;
    }
    if !start.set_aside.is_empty() {
        let text = format!(
            "sixstar: the build's program or its SDL3.dll had been changed: the installed file is \
             back, the changed one is in {}\n",
            listed(&start.set_aside)
        );
        io::Write::write_all(&mut log, text.as_bytes()).map_err(file(&start.log))?;
    }
    if !start.put_back.is_empty() {
        let text = format!(
            "sixstar: files of the build were missing and are back: {}\n",
            listed(&start.put_back)
        );
        io::Write::write_all(&mut log, text.as_bytes()).map_err(file(&start.log))?;
    }
    let errors = log.try_clone().map_err(file(&start.log))?;
    let input = File::open("NUL").map_err(StartError::Start)?;
    let environment = environment(env::vars_os(), &start.variables, start.removed());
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
        larp: (!start.is_victorys()).then(|| start.folder.clone()),
        _lock: lock,
    })
}

impl Start {
    fn is_victorys(&self) -> bool {
        self.build.iter().any(builds::Installed::is_victorys)
    }

    /// The beginnings of the launcher's own variables that the game does not get: larp's as larp's
    /// own launcher has it, VIctory's own two besides as its maker's `PLAY_AMD.ps1` has them.
    fn removed(&self) -> &'static [&'static str] {
        if self.is_victorys() {
            &["LARP_", "BOGDY_", "VICTORY_"]
        } else {
            &["LARP_"]
        }
    }

    /// Starts the game as [`start`] does, and once it runs keeps the versions `updates` gave as the
    /// ones the person has: the versions last played. With `build`, a build from its maker's
    /// release started in place of larp's official release, whose version stays as it was.
    ///
    /// # Errors
    ///
    /// As [`start`].
    pub fn start_for_person(&self, updates: &Updates, build: bool) -> Result<Game, StartError> {
        let game = start(self)?;
        // When the folder cannot keep it, nothing is recorded and the list in use names the next
        // start, as when the time of a check cannot be saved.
        let kept = if build {
            updates.started_build()
        } else {
            updates.started()
        };
        if let Err(_unsaved) = kept {}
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
        let larp_log = self
            .larp
            .as_deref()
            .and_then(|larp| mirror(&self.log, larp));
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

/// The launcher's own environment without the names that begin as `removed` says and without what
/// the start sets, then what the start sets. Windows takes names without regard to case.
fn environment(
    own: impl IntoIterator<Item = (OsString, OsString)>,
    variables: &BTreeMap<OsString, OsString>,
    removed: &[&str],
) -> Vec<(OsString, OsString)> {
    let same = |a: &OsStr, b: &OsStr| {
        a.as_encoded_bytes()
            .eq_ignore_ascii_case(b.as_encoded_bytes())
    };
    let mut all: Vec<(OsString, OsString)> = own
        .into_iter()
        .filter(|(name, _)| {
            let begins = |beginning: &&str| {
                name.as_encoded_bytes()
                    .get(..beginning.len())
                    .is_some_and(|start| start.eq_ignore_ascii_case(beginning.as_bytes()))
            };
            !removed.iter().any(begins) && !variables.keys().any(|set| same(set, name))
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
/// release. A link in the place of `logs` leads to a folder of the person's, which gets no copy.
fn mirror(log: &Path, larp: &Path) -> Option<PathBuf> {
    if !larp.is_dir() {
        return None;
    }
    let logs = larp.join(LARP_LOGS);
    fs::create_dir_all(&logs).ok()?;
    if !fs::symlink_metadata(&logs).ok()?.is_dir() {
        return None;
    }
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
        writeln!(
            f,
            "variables, over the launcher's own without its {}*:",
            self.removed().join("*, ")
        )?;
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
            writeln!(f, "left out: {left_out}")?;
        }
        if !self.set_aside.is_empty() {
            writeln!(
                f,
                "changed program or SDL3.dll of the build, moved to: {}",
                listed(&self.set_aside)
            )?;
        }
        if !self.put_back.is_empty() {
            writeln!(
                f,
                "missing files of the build, put back: {}",
                listed(&self.put_back)
            )?;
        }
        if self.is_victorys() {
            return Ok(());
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
