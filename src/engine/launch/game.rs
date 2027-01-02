//! Carries out a [`Start`]: one game at a time, watched until it ends.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use command_fds::CommandFdExt;
use rustix::io::Errno;
use rustix::process::{Pid, PidfdFlags, Signal, kill_process_group, pidfd_open, pidfd_send_signal};

use super::awake::{Awake, KeptAwake};
use super::graphics;
use super::lock::GameLock;
use super::plan::{Fence, Isolation, Start};
use super::processes;
use crate::engine::audio::{self, Audio, Reach};
use crate::engine::host_environment;
use crate::engine::mods;
use crate::engine::sandbox::{
    self, Breach, Devices, ExtraFolder, InputNode, PadWatch, RawNodes, Running, Sandbox,
    SteamLists, WatchError, WindowConnection,
};
use crate::engine::setup::Host;
use crate::engine::state::history;
use crate::engine::update::Updates;
use crate::engine::victory;
use crate::engine::watch::{About, Ended, Ending, Person, Status, Summary, Watch};

/// Names the processes of a game started without the sandbox, which can leave the process group
/// it was started in. Only the launcher's start sets it.
const MARKER: &str = "SIXSTAR_RUN";
/// How long the processes of a stopped game have to end, from the moment Stop was asked.
const STOP_PATIENCE: Duration = Duration::from_secs(5);
const SWEEP_EVERY: Duration = Duration::from_millis(50);

/// What of the person's session a start uses besides the [`Start`] itself.
#[derive(Debug, Clone)]
pub struct Desktop {
    /// What the sandbox never shows the game.
    pub host: Host,
    /// The launcher's own environment, from which a start without the sandbox takes the desktop's
    /// variables; the variables of the [`Start`] come over them.
    pub environment: BTreeMap<OsString, OsString>,
    /// The address of the session bus, where the desktop is asked to stay awake.
    pub session_bus: Option<String>,
}

/// Why the game was not started. Nothing of it runs after any of these.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("a game of this data folder runs already")]
    AlreadyRunning,
    #[error("cannot use {}: {source}", path.display())]
    File { path: PathBuf, source: io::Error },
    /// Another `tools` folder than the one the start was checked in.
    #[error(transparent)]
    Tools(mods::Error),
    #[error(transparent)]
    Sandbox(#[from] sandbox::Error),
    #[error(transparent)]
    Sound(#[from] audio::Error),
    #[error("umu could not be started: {0}")]
    Start(io::Error),
}

/// A game that was started. It runs until it ends by itself or [`Self::stop`] ends it; dropping
/// this ends a sandboxed one at once.
#[derive(Debug)]
pub struct Game {
    inner: Arc<Inner>,
    watch: Watch,
    log: PathBuf,
    /// The run's entry in the data folder's history, when this game is recorded.
    history: Option<history::Running>,
    awake: Awake,
    pads_withheld: Option<WatchError>,
    /// The game's sound; it ends with the sandbox.
    _audio: Option<Audio>,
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
    /// Who kept the desktop awake; the log says it, the window does not.
    pub kept_awake: KeptAwake,
    /// Why the launcher stopped a sandboxed game on its own: a device took the place of a pad the
    /// game was given. The verdict is then [`crate::engine::watch::Verdict::Stopped`].
    pub breach: Option<Breach>,
}

impl Outcome {
    /// The versions, the card, the verdict and the last lines for the report a person copies,
    /// naming the controller watch where it stopped the game.
    #[must_use]
    pub fn report(&self, about: &About<'_>, person: &Person) -> String {
        self.ending.report(about, person, self.breach.is_some())
    }
}

#[derive(Debug)]
struct Inner {
    process: Process,
    stopped: AtomicBool,
}

#[derive(Debug)]
enum Process {
    Sandboxed(Running),
    Plain {
        child: Mutex<Child>,
        /// The marker as the processes' environment holds it, `NAME=value`.
        marker: Vec<u8>,
    },
}

/// Starts the game as `start` says, and asks the desktop to stay awake while it runs.
///
/// Blocks until the game's sound stands in the sandbox, about half a second. `told` learns, for a
/// sandboxed game, each change of whether its sound and microphone reach the desktop, as
/// [`Audio::start`] tells it: it must return at once.
///
/// # Errors
///
/// A [`StartError`]; the game has not started then, and nothing of it runs.
pub fn start(
    start: &Start,
    desktop: &Desktop,
    told: impl FnMut(Reach) + Send + 'static,
) -> Result<Game, StartError> {
    let lock = GameLock::take_for_game(&start.data_folder)
        .map_err(|source| StartError::File {
            path: start.data_folder.clone(),
            source,
        })?
        .ok_or(StartError::AlreadyRunning)?;
    start.tools.check().map_err(StartError::Tools)?;
    graphics::commit(&start.graphics, &start.data_folder).map_err(|failure| StartError::File {
        path: failure.path,
        source: io::Error::other(failure.reason),
    })?;
    if let Some(build) = &start.build {
        crate::engine::builds::keep_rules(&start.data_folder, build).map_err(|error| {
            StartError::File {
                path: start.data_folder.clone(),
                source: io::Error::other(error.to_string()),
            }
        })?;
    }
    if let Some(build) = start.build.as_ref().filter(|build| build.is_victorys()) {
        victory::prepare(&start.data_folder, build)
            .map_err(|(path, source)| StartError::File { path, source })?;
    }
    write_whole(&start.batch, &start.batch_text)?;
    if let Some(route) = &start.route {
        write_whole(&route.path, &route.text)?;
    }
    if let Some(cache) = start
        .variables
        .get(OsStr::new("__GL_SHADER_DISK_CACHE_PATH"))
    {
        let cache = Path::new(cache);
        crate::engine::saves::prepare_folder(&start.data_folder, cache).map_err(|source| {
            StartError::File {
                path: cache.to_owned(),
                source,
            }
        })?;
    }
    let mut log = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(&start.log)
        .map_err(|source| StartError::File {
            path: start.log.clone(),
            source,
        })?;
    if let Some(line) = &start.larp_log {
        let text = format!("{line}\n");
        io::Write::write_all(&mut log, text.as_bytes()).map_err(|source| StartError::File {
            path: start.log.clone(),
            source,
        })?;
    }
    if start.overrides.lists_off() {
        let text = format!("sixstar: lists off, let through: {}\n", start.let_through);
        io::Write::write_all(&mut log, text.as_bytes()).map_err(|source| StartError::File {
            path: start.log.clone(),
            source,
        })?;
    }
    for left_out in &start.left_out {
        let text = format!("sixstar: left out: {left_out}\n");
        io::Write::write_all(&mut log, text.as_bytes()).map_err(|source| StartError::File {
            path: start.log.clone(),
            source,
        })?;
    }
    let started = Instant::now();
    let mut pads = Pads::default();
    let (process, audio) = match &start.isolation {
        Isolation::Sandbox(fence) => {
            let (mut audio, inside) = Audio::start(
                audio::Settings {
                    sound: fence.sound,
                    microphone: fence.microphone,
                },
                start.program.clone(),
                start.arguments.iter().cloned(),
                told,
            )?;
            let audio::Inside {
                program,
                arguments,
                descriptors,
            } = inside;
            let sandbox = sandbox(
                fence,
                desktop,
                start,
                program,
                arguments,
                |devices, steam| pads.choose(devices, steam, fence.raw_nodes),
            );
            let running = match pads.watch.take() {
                Some(watch) => sandbox.start_watched(log, descriptors, watch)?,
                None => sandbox.start_with(log, descriptors)?,
            };
            if let Err(error) = audio.wait() {
                drop(running.stop());
                drop(running.wait());
                return Err(error.into());
            }
            (Process::Sandboxed(running), Some(audio))
        }
        Isolation::None => {
            let marker = marker();
            let (name, value) = split_marker(&marker);
            let errors = log.try_clone().map_err(|source| StartError::File {
                path: start.log.clone(),
                source,
            })?;
            // umu holds the lock too until the game's process ends: a launcher that is killed
            // leaves this game running, and a second start beside it must be refused.
            let held = lock.share().map_err(|source| StartError::File {
                path: start.data_folder.clone(),
                source,
            })?;
            let environment = host_environment::without_sandbox(
                &desktop.environment,
                &start.variables,
                start.overrides,
            )
            .map_err(sandbox::Error::Variable)?;
            let child = Command::new(&start.program)
                .args(&start.arguments)
                .env_clear()
                .envs(&environment)
                .env(name, value)
                .current_dir(start.batch.parent().unwrap_or(&start.data_folder))
                .stdin(Stdio::null())
                .stdout(log)
                .stderr(errors)
                .process_group(0)
                .preserved_fds(held)
                .spawn()
                .map_err(StartError::Start)?;
            (
                Process::Plain {
                    child: Mutex::new(child),
                    marker,
                },
                None,
            )
        }
    };
    Ok(Game {
        inner: Arc::new(Inner {
            process,
            stopped: AtomicBool::new(false),
        }),
        watch: Watch::new(start.log.clone(), started),
        log: start.log.clone(),
        history: None,
        awake: Awake::ask(desktop.session_bus.clone()),
        pads_withheld: pads.withheld,
        _audio: audio,
        _lock: lock,
    })
}

impl Start {
    /// Starts the game as [`start`] does, and once it runs keeps the versions `updates` gave as
    /// the ones the person has: the versions last played. With `build`, a build from its maker's
    /// release started in place of larp's official release, whose version stays as it was.
    ///
    /// # Errors
    ///
    /// As [`start`].
    pub fn start_for_person(
        &self,
        desktop: &Desktop,
        told: impl FnMut(Reach) + Send + 'static,
        updates: &Updates,
        build: bool,
    ) -> Result<Game, StartError> {
        let game = start(self, desktop, told)?;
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

    /// What the log said so far. Asked every [`crate::engine::watch::INTERVAL`], it knows what
    /// larp writes within a second.
    pub fn status(&mut self) -> Status {
        if let Some(run) = &mut self.history
            && let Err(error) = run.keep()
        {
            history_failed(&self.log, "keeping the run", &error);
        }
        let processor_time = processes::processor_time(&self.inner.members());
        self.watch.poll(Instant::now(), processor_time)
    }

    /// Whether the game had reached its world at the last [`Self::status`].
    pub(super) fn in_the_world(&self) -> bool {
        self.watch.in_the_world()
    }

    /// What the game's processes use now: their processor time and the memory they hold, for a run
    /// nobody plays.
    pub(super) fn usage(&self) -> processes::Usage {
        processes::usage(&self.inner.members())
    }

    /// Whether the game's process has ended. [`Self::wait`] then returns at once, or after it has
    /// ended what the game left behind.
    #[must_use]
    pub fn has_ended(&self) -> bool {
        match &self.inner.process {
            Process::Sandboxed(running) => running.try_wait().is_some(),
            Process::Plain { child, .. } => {
                lock(child).try_wait().map_or(true, |ended| ended.is_some())
            }
        }
    }

    /// How the game's window reaches the desktop, for a sandboxed game.
    #[must_use]
    pub fn window(&self) -> Option<&WindowConnection> {
        match &self.inner.process {
            Process::Sandboxed(running) => Some(running.window()),
            Process::Plain { .. } => None,
        }
    }

    /// Why a sandboxed game with Controllers on got no pad although pads were plugged in: the watch
    /// that stops the game when a keyboard or mouse takes a pad's place could not begin.
    #[must_use]
    pub fn pads_withheld(&self) -> Option<&WatchError> {
        self.pads_withheld.as_ref()
    }

    /// Ends the game and everything it started.
    ///
    /// # Errors
    ///
    /// When the system refuses to end it.
    pub fn stop(&self) -> io::Result<()> {
        self.inner.stop()
    }

    /// Stops the game from another thread.
    #[must_use]
    pub fn stopper(&self) -> Stopper {
        Stopper(Arc::clone(&self.inner))
    }

    /// Waits until the game and everything it started have ended, and judges the run.
    #[must_use]
    pub fn wait(mut self) -> Outcome {
        let code = self.inner.wait();
        let breach = self.inner.breach();
        let ended = if breach.is_some() || self.inner.stopped.load(Ordering::SeqCst) {
            Ended::Stopped
        } else {
            Ended::ByItself { code }
        };
        let kept_awake = self.awake.answer();
        let (ending, ran) = self.watch.end_measured(ended);
        if let Some(run) = self.history.take()
            && let Err(error) = run.end(&ending.verdict, ran.as_ref())
        {
            history_failed(&self.log, "ending the run", &error);
        }
        Outcome {
            ending,
            ran,
            log: self.log,
            kept_awake,
            breach,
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
    /// The mark goes first: a game that ends of the kill must already count as stopped. A kill the
    /// system refuses takes the mark back.
    fn stop(&self) -> io::Result<()> {
        self.stopped.store(true, Ordering::SeqCst);
        let stopped = self.kill();
        if stopped.is_err() {
            self.stopped.store(false, Ordering::SeqCst);
        }
        stopped
    }

    fn kill(&self) -> io::Result<()> {
        match &self.process {
            Process::Sandboxed(running) => running.stop(),
            Process::Plain { child, marker } => {
                {
                    let mut child = lock(child);
                    // Until it is waited for, its number stays its own, and so does its group's.
                    if child.try_wait()?.is_none() {
                        let group = Pid::from_child(&child);
                        match kill_process_group(group, Signal::KILL) {
                            Ok(()) | Err(Errno::SRCH) => {}
                            Err(error) => return Err(error.into()),
                        }
                    }
                }
                sweep(marker);
                Ok(())
            }
        }
    }

    /// The exit code of the game's process, once it and everything it started have ended.
    fn wait(&self) -> Option<i32> {
        match &self.process {
            Process::Sandboxed(running) => {
                let status = running.wait().ok()?;
                status.code()
            }
            Process::Plain { child, marker } => {
                let status = wait_child(child);
                // What the game left running ends with it: Wine's server, a crash handler.
                let deadline = Instant::now() + STOP_PATIENCE;
                while sweep(marker) && Instant::now() < deadline {
                    thread::sleep(SWEEP_EVERY);
                }
                let status = status?;
                status.code()
            }
        }
    }

    fn members(&self) -> Vec<u32> {
        match &self.process {
            Process::Sandboxed(running) => processes::game(running.process_id()),
            Process::Plain { marker, .. } => processes::marked(marker),
        }
    }

    fn breach(&self) -> Option<Breach> {
        match &self.process {
            Process::Sandboxed(running) => running.breach().cloned(),
            Process::Plain { .. } => None,
        }
    }
}

fn wait_child(child: &Mutex<Child>) -> Option<ExitStatus> {
    loop {
        let ended = lock(child).try_wait();
        match ended {
            Ok(Some(status)) => return Some(status),
            Ok(None) => {}
            Err(_) => return None,
        }
        thread::sleep(SWEEP_EVERY);
    }
}

/// Ends each process that carries the game's marker. Whether there was one.
fn sweep(marker: &[u8]) -> bool {
    let found = processes::marked(marker);
    for &process in &found {
        let Some(pid) = i32::try_from(process).ok().and_then(Pid::from_raw) else {
            continue;
        };
        // Held, the number cannot pass to another process; the check after it makes sure the
        // process held is still one of the game's.
        let Ok(handle) = pidfd_open(pid, PidfdFlags::empty()) else {
            continue;
        };
        if processes::holds(process, marker) {
            // One that ended meanwhile is no matter; the next sweep finds any other.
            let _ = pidfd_send_signal(&handle, Signal::KILL);
        }
    }
    !found.is_empty()
}

fn lock(child: &Mutex<Child>) -> std::sync::MutexGuard<'_, Child> {
    child.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `SIXSTAR_RUN=<launcher's number>-<time>`, which no other start of this computer has.
fn marker() -> Vec<u8> {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    format!("{MARKER}={}-{time}", std::process::id()).into_bytes()
}

fn split_marker(marker: &[u8]) -> (&OsStr, &OsStr) {
    let (name, value) = marker.split_at(MARKER.len());
    (
        OsStr::from_bytes(name),
        OsStr::from_bytes(value.strip_prefix(b"=").unwrap_or(value)),
    )
}

/// Writes a file of the start into the game's folder whole or not at all: a start never reads half
/// of one, and never writes through a link the game left in its place.
fn write_whole(path: &Path, text: &str) -> Result<(), StartError> {
    let error = |source| StartError::File {
        path: path.to_owned(),
        source,
    };
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    clear(&temporary).map_err(error)?;
    // `rename` replaces a file or a link, never a folder.
    if fs::symlink_metadata(path).is_ok_and(|found| found.is_dir()) {
        clear(path).map_err(error)?;
    }
    let mut file: File = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)
        .map_err(error)?;
    io::Write::write_all(&mut file, text.as_bytes()).map_err(error)?;
    file.sync_all().map_err(error)?;
    drop(file);
    fs::rename(&temporary, path).map_err(error)
}

/// Removes what lies at `path` in the game's folder, which only the game can have put there under
/// the launcher's name. A link goes, never what it leads to.
fn clear(path: &Path) -> io::Result<()> {
    let removed = match fs::symlink_metadata(path) {
        Ok(found) if found.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) => Err(error),
    };
    match removed {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

/// The pads of a sandboxed start, and the watch they come with.
#[derive(Debug, Default)]
struct Pads {
    watch: Option<PadWatch>,
    /// Why the pads plugged in were left out.
    withheld: Option<WatchError>,
}

impl Pads {
    /// Begins the watch, then chooses the pads under it. When the watch cannot begin, the game gets
    /// no pad, and `withheld` says why if one was plugged in.
    fn choose(&mut self, devices: &Devices, steam: SteamLists, raw: RawNodes) -> Vec<InputNode> {
        match PadWatch::begin(devices) {
            Ok(mut watch) => {
                let chosen = watch.select(steam, raw);
                if !chosen.is_empty() {
                    self.watch = Some(watch);
                }
                chosen
            }
            Err(error) => {
                if !sandbox::select_controllers(devices, steam, raw).is_empty() {
                    self.withheld = Some(error);
                }
                Vec::new()
            }
        }
    }
}

/// The sandbox of a sandboxed start, with the gamepad nodes selected once when Controllers is on,
/// told whether a Steam list from the launcher's environment reaches the game.
fn sandbox(
    fence: &Fence,
    desktop: &Desktop,
    start: &Start,
    program: PathBuf,
    arguments: Vec<OsString>,
    select: impl FnOnce(&Devices, SteamLists) -> Vec<InputNode>,
) -> Sandbox {
    let steam = if host_environment::steam_list_crosses(&desktop.environment) {
        SteamLists::Crossing
    } else {
        SteamLists::Absent
    };
    let controllers = fence
        .controllers
        .as_ref()
        .map_or_default(|devices| select(devices, steam));
    Sandbox {
        person_home: desktop.host.person_home.clone(),
        config: desktop.host.config.clone(),
        game: fence.game.clone(),
        saves: (*fence.saves).clone(),
        read_only: fence.read_only.clone(),
        extra: fence
            .extra
            .iter()
            .map(|folder| ExtraFolder {
                path: folder.path.clone(),
                writable: folder.writable,
            })
            .collect(),
        controllers,
        wayland: Some(fence.wayland.clone()),
        environment: start
            .variables
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect(),
        overrides: start.overrides,
        program,
        arguments,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::list::{LetThrough, Overrides};

    #[test]
    fn the_sandbox_gets_the_selected_nodes_only_when_controllers_are_on() {
        let node = InputNode {
            host: PathBuf::from("/dev/input/event7"),
            inside: PathBuf::from("/dev/input/event7"),
            sysfs: None,
        };
        let desktop = Desktop {
            host: Host {
                person_home: PathBuf::from("/home/person"),
                config: PathBuf::from("/home/person/.config/sixstar"),
            },
            environment: BTreeMap::new(),
            session_bus: None,
        };
        let start = Start {
            program: PathBuf::from("/data/tools/umu/umu-run"),
            arguments: vec![OsString::from("cmd")],
            variables: BTreeMap::new(),
            batch: PathBuf::from("/data/game/sixstar-start.cmd"),
            batch_text: String::new(),
            route: None,
            larp_arguments: Vec::new(),
            log: PathBuf::from("/data/logs/run.log"),
            larp_log: None,
            data_folder: PathBuf::from("/data"),
            tools: mods::Tools::find(Path::new("/nonexistent")).expect("nothing is there"),
            isolation: Isolation::None,
            withheld: Vec::new(),
            graphics: crate::engine::launch::graphics::Planned::default(),
            overrides: Overrides::strict(),
            let_through: LetThrough::default(),
            left_out: Vec::new(),
            build: None,
        };
        let mut fence = Fence {
            sound: false,
            microphone: false,
            controllers: Some(Devices::host()),
            raw_nodes: RawNodes::Withheld,
            wayland: PathBuf::from("/run/user/1000/wayland-0"),
            game: PathBuf::from("/data/game"),
            saves: Box::default(),
            read_only: vec![PathBuf::from("/data/tools")],
            extra: vec![ExtraFolder {
                path: PathBuf::from("/data/logs"),
                writable: true,
            }],
        };

        let mut selections = Vec::new();
        let program = PathBuf::from("/data/tools/umu/umu-run");
        let arguments = vec![OsString::from("cmd")];
        let on = sandbox(
            &fence,
            &desktop,
            &start,
            program.clone(),
            arguments.clone(),
            |_, steam| {
                selections.push(steam);
                vec![node.clone()]
            },
        );
        assert_eq!(on.controllers, [node]);
        assert_eq!(selections, [SteamLists::Absent]);
        assert_eq!(on.program, PathBuf::from("/data/tools/umu/umu-run"));
        assert_eq!(on.extra, fence.extra);

        fence.controllers = None;
        let off = sandbox(
            &fence,
            &desktop,
            &start,
            program,
            arguments,
            |_, _| -> Vec<InputNode> { panic!("selection ran with Controllers off") },
        );
        assert_eq!(off.controllers, Vec::new());
    }

    /// The selection hears that a Steam list reaches the game only from Steam's flag set to on
    /// beside a list with something in it, as the lists cross into the game; Steam's other
    /// variable says nothing.
    #[test]
    fn the_selection_hears_whether_a_steam_list_reaches_the_game() {
        const FLAG: &str = "SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD";
        const IGNORE: &str = "SDL_GAMECONTROLLER_IGNORE_DEVICES";
        const EXCEPT: &str = "SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT";
        const INFO: &str = "SteamVirtualGamepadInfo";
        let start = Start {
            program: PathBuf::from("/data/tools/umu/umu-run"),
            arguments: vec![OsString::from("cmd")],
            variables: BTreeMap::new(),
            batch: PathBuf::from("/data/game/sixstar-start.cmd"),
            batch_text: String::new(),
            route: None,
            larp_arguments: Vec::new(),
            log: PathBuf::from("/data/logs/run.log"),
            larp_log: None,
            data_folder: PathBuf::from("/data"),
            tools: mods::Tools::find(Path::new("/nonexistent")).expect("nothing is there"),
            isolation: Isolation::None,
            withheld: Vec::new(),
            graphics: crate::engine::launch::graphics::Planned::default(),
            overrides: Overrides::strict(),
            let_through: LetThrough::default(),
            left_out: Vec::new(),
            build: None,
        };
        let fence = Fence {
            sound: false,
            microphone: false,
            controllers: Some(Devices::host()),
            raw_nodes: RawNodes::Withheld,
            wayland: PathBuf::from("/run/user/1000/wayland-0"),
            game: PathBuf::from("/data/game"),
            saves: Box::default(),
            read_only: Vec::new(),
            extra: Vec::new(),
        };
        let program = PathBuf::from("/data/tools/umu/umu-run");
        let arguments = vec![OsString::from("cmd")];
        let mut desktop = Desktop {
            host: Host {
                person_home: PathBuf::from("/home/person"),
                config: PathBuf::from("/home/person/.config/sixstar"),
            },
            environment: BTreeMap::new(),
            session_bus: None,
        };
        for (environment, expected) in [
            (vec![], SteamLists::Absent),
            (
                vec![(FLAG, "1"), (IGNORE, "0x28de/0x11ff")],
                SteamLists::Crossing,
            ),
            (
                vec![(FLAG, "1"), (EXCEPT, "0x045e/0x02ea")],
                SteamLists::Crossing,
            ),
            (vec![(IGNORE, "0x28de/0x11ff")], SteamLists::Absent),
            (
                vec![(FLAG, "0"), (IGNORE, "0x28de/0x11ff")],
                SteamLists::Absent,
            ),
            (
                vec![(FLAG, ""), (EXCEPT, "0x045e/0x02ea")],
                SteamLists::Absent,
            ),
            (vec![(FLAG, "1")], SteamLists::Absent),
            (
                vec![(FLAG, "1"), (IGNORE, ""), (EXCEPT, "")],
                SteamLists::Absent,
            ),
            (
                vec![(FLAG, "1"), (INFO, "/tmp/steam-pads")],
                SteamLists::Absent,
            ),
            (vec![(INFO, "/tmp/steam-pads")], SteamLists::Absent),
        ] {
            desktop.environment = environment
                .iter()
                .map(|(name, value)| (OsString::from(name), OsString::from(value)))
                .collect();
            let mut heard = Vec::new();
            sandbox(
                &fence,
                &desktop,
                &start,
                program.clone(),
                arguments.clone(),
                |_, steam| {
                    heard.push(steam);
                    Vec::new()
                },
            );
            assert_eq!(heard, [expected], "{environment:?}");
        }
    }
}
