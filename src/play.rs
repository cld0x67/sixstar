//! `sixstar --play`: starts the game without a window, as Lutris, Steam or a terminal call it, and
//! the hidden `print-start`, which prints what larp would be started with and starts nothing. Both
//! print the engine's own words; neither downloads anything. The hidden bench starts the game
//! through the same steps.

#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use std::env;
#[cfg(any(target_os = "linux", windows))]
use std::fmt::Write as _;
use std::io::{self, Write};
#[cfg(target_os = "linux")]
use std::path::{Path, PathBuf};
use std::process::ExitCode;
#[cfg(any(target_os = "linux", windows))]
use std::thread;

#[cfg(target_os = "linux")]
use sixstar::engine::audio::{Reach, Way};
#[cfg(target_os = "linux")]
use sixstar::engine::fetch::Cancel;
#[cfg(target_os = "linux")]
use sixstar::engine::find::join::{self, Originals};
#[cfg(target_os = "linux")]
use sixstar::engine::hardware::{self, Card, Computer, Needs, Report, Sandbox};
#[cfg(target_os = "linux")]
use sixstar::engine::host_environment;
#[cfg(target_os = "linux")]
use sixstar::engine::launch::{self, Desktop, Inputs, Signals, Start};
#[cfg(any(target_os = "linux", windows))]
use sixstar::engine::launch::{Game, Outcome};
#[cfg(target_os = "linux")]
use sixstar::engine::list::CardMaker;
#[cfg(target_os = "linux")]
use sixstar::engine::list::Lists;
#[cfg(any(target_os = "linux", windows))]
use sixstar::engine::list::{List, Setting};
#[cfg(any(target_os = "linux", windows))]
use sixstar::engine::preset::{self, Launch};
#[cfg(target_os = "linux")]
use sixstar::engine::sandbox::{self, Breach};
#[cfg(target_os = "linux")]
use sixstar::engine::setup::{self, Event, Files, Host, Ready};
#[cfg(target_os = "linux")]
use sixstar::engine::state::{DataFolder, Folders, RunLog, StartError, State};
#[cfg(any(target_os = "linux", windows))]
use sixstar::engine::state::{Profile, Settings};
#[cfg(target_os = "linux")]
use sixstar::engine::update::{Event as UpdateEvent, Updates};
#[cfg(any(target_os = "linux", windows))]
use sixstar::engine::watch::{self, Status, Verdict};

/// The joined folder of a start without the window, below the game's folder.
#[cfg(target_os = "linux")]
const JOINED: &str = "joined";
/// The exit code of a start that did not happen.
const REFUSED: u8 = 2;

/// What the bench changes of the person's settings for its own start, in memory alone.
#[cfg(target_os = "linux")]
#[derive(Debug, Default)]
pub(crate) struct Changes {
    /// The id of a preset of the signed list, in place of the one the settings name.
    pub(crate) preset: Option<String>,
    /// larp's `--card-budget`, in MiB as written, in place of a smaller card for a weaker PC.
    pub(crate) card_budget: Option<String>,
    pub(crate) sandbox_off: bool,
}

/// The setting larp's card budget goes through.
#[cfg(target_os = "linux")]
const CARD_BUDGET: &str = "--card-budget";

#[cfg(target_os = "linux")]
impl Changes {
    fn apply(&self, settings: &mut Settings) {
        if let Some(id) = &self.preset {
            settings.profile = Profile::named(id.clone());
        }
        if let Some(budget) = &self.card_budget {
            settings
                .profile_switches
                .insert(CARD_BUDGET.to_owned(), budget.clone());
        }
        settings.sandbox_off |= self.sandbox_off;
    }
}

/// The bench's card budget, as the settings table takes it or not, before anything starts.
#[cfg(target_os = "linux")]
fn budget(changes: Option<&Changes>) -> Result<(), String> {
    let Some(budget) = changes.and_then(|changes| changes.card_budget.as_deref()) else {
        return Ok(());
    };
    Setting::new(CARD_BUDGET, budget)
        .map(drop)
        .map_err(|why| format!("the card budget cannot be used: {why}"))
}

/// A start made from the settings, with the claim on the folders that a launcher holds while its
/// game runs.
#[cfg(target_os = "linux")]
pub(crate) struct Planned {
    pub(crate) start: Start,
    /// The id of the preset the start was made with.
    pub(crate) preset: Option<String>,
    /// The computer the start was made on, as its check said.
    pub(crate) computer: preset::Computer,
    updates: Updates,
    /// Whether a game that starts records the versions it started: `--play` alone, never
    /// `print-start` or `bench`.
    record: bool,
    host: Host,
    _log: RunLog,
    _state: State,
}

pub(crate) fn play() -> ExitCode {
    #[cfg(target_os = "linux")]
    return finish(run(true));
    #[cfg(windows)]
    return finish(windows::run(true));
    #[cfg(not(any(target_os = "linux", windows)))]
    finish(Err("the game cannot start on this system yet".to_owned()))
}

pub(crate) fn print_start() -> ExitCode {
    #[cfg(target_os = "linux")]
    return finish(run(false));
    #[cfg(windows)]
    return finish(windows::run(false));
    #[cfg(not(any(target_os = "linux", windows)))]
    finish(Err("the game cannot start on this system yet".to_owned()))
}

pub(crate) fn finish(result: Result<u8, String>) -> ExitCode {
    match result {
        Ok(code) => ExitCode::from(code),
        Err(why) => {
            // Nobody may read it any more; the exit code says it all the same.
            drop(writeln!(io::stderr(), "sixstar: {why}"));
            ExitCode::from(REFUSED)
        }
    }
}

#[cfg(target_os = "linux")]
fn run(play: bool) -> Result<u8, String> {
    let planned = plan(play, None)?;
    if !play {
        return io::stdout()
            .write_all(planned.start.to_string().as_bytes())
            .map(|()| 0)
            .map_err(|error| error.to_string());
    }
    let (game, signals) = start(&planned)?;
    let outcome = watch_to_end(game);
    say(&ending(&outcome));
    Ok(exit_code(&outcome.ending.verdict, signals.received()))
}

/// What larp is started with, from the settings with the bench's changes over them. Downloads
/// nothing, and refuses a start that cannot happen.
#[cfg(target_os = "linux")]
pub(crate) fn plan(play: bool, bench: Option<&Changes>) -> Result<Planned, String> {
    let folders = Folders::from_environment().map_err(|error| error.to_string())?;
    let chosen = choose(
        &folders,
        play,
        bench,
        env::home_dir,
        |needs| hardware::check(&Computer::this(), needs),
        Updates::start_with_hosts,
    )?;
    finish_plan(play, bench, chosen)
}

/// What the command start uses after its system check, before the judgement of the data folder.
#[cfg(target_os = "linux")]
struct Chosen {
    state: State,
    settings: Settings,
    host: Host,
    computer: preset::Computer,
    card: Option<Card>,
    wayland: Option<PathBuf>,
    updates: Updates,
    files: Files,
    missing: u64,
}

/// Chooses the list, the files and the hosts of a command start from the settings and the supplied
/// system check.
#[cfg(target_os = "linux")]
fn choose(
    folders: &Folders,
    play: bool,
    bench: Option<&Changes>,
    home: impl FnOnce() -> Option<PathBuf>,
    ask: impl FnOnce(&Needs) -> Report,
    start: impl FnOnce(
        Lists,
        &Path,
        Option<CardMaker>,
        bool,
        Vec<String>,
        fn(UpdateEvent),
    ) -> io::Result<Updates>,
) -> Result<Chosen, String> {
    let loaded = Settings::load(&folders.config);
    // Opening the settings moves an unreadable file aside, which no bench may do.
    if bench.is_some()
        && let Some(unreadable) = &loaded.unreadable
    {
        return Err(format!("{unreadable}; open Sixstar's window once first"));
    }
    let lists = Lists::open(&folders.config);
    if let Some(id) = bench.and_then(|changes| changes.preset.as_deref()) {
        let presets = &lists.current().presets;
        if !presets.iter().any(|preset| preset.id == id) {
            let offered: Vec<&str> = presets.iter().map(|preset| preset.id.as_str()).collect();
            return Err(format!(
                "the signed list offers no preset {id:?}; it offers {}",
                offered.join(", ")
            ));
        }
    }
    let chosen = loaded
        .settings
        .data_folder
        .unwrap_or_else(|| folders.data.clone());
    budget(bench)?;
    // Before the claim on the folders, which a window that plays holds too.
    if play && chosen.is_absolute() && launch::is_running(&chosen).unwrap_or(false) {
        return Err("the game is already running: stop it first".to_owned());
    }
    let state = State::open(folders.clone()).map_err(|error| error.to_string())?;
    let mut settings = state.settings().clone();
    if let Some(changes) = bench {
        changes.apply(&mut settings);
    }

    let report = checked(
        &settings,
        state.data_folder(),
        || Sandbox::tried(sandbox::check()),
        ask,
    )?;
    let computer = preset::Computer::of(&report);

    let host = Host {
        person_home: home().ok_or("there is no home folder")?,
        config: folders.config.clone(),
    };
    let card = report.card.clone();
    let card_ref = card.as_ref();
    let hosts: Vec<String> = settings.sources.valid_hosts().map(str::to_owned).collect();
    // The versions the person kept lie beside the kept list. With the daily check off and no check
    // asked for, no host is asked.
    let started = start(
        lists,
        &host.config,
        card_ref.and_then(CardMaker::of),
        false,
        hosts,
        |_| {},
    );
    let updates = started.map_err(|error| error.to_string())?;
    let files = Files::for_start(&updates, card_ref, &settings.proton, &settings.sources)
        .map_err(|error| error.to_string())?;
    let missing = setup::still_to_download(state.data_folder(), &files);
    Ok(Chosen {
        state,
        settings,
        host,
        computer,
        card,
        wayland: report.wayland,
        updates,
        files,
        missing,
    })
}

#[cfg(target_os = "linux")]
fn finish_plan(play: bool, bench: Option<&Changes>, chosen: Chosen) -> Result<Planned, String> {
    let Chosen {
        mut state,
        settings,
        host,
        computer,
        card,
        wayland,
        updates,
        files,
        missing,
    } = chosen;
    if missing > 0 {
        return Err(not_set_up(missing));
    }
    // Everything below writes into the data folder only through this judgement of it. A bench run
    // leaves the settings file as it was.
    let data = if bench.is_some() {
        state.judge_keeping_settings()
    } else {
        state.judge()
    }
    .map_err(|error| match error {
        StartError::GameNotChosen => {
            "choose the game's folder and exe in Sixstar's window first".to_owned()
        }
        error => error.to_string(),
    })?;
    let ready = ready_without_downloads(&data, &files, &host)?;
    let joined = joined(&settings, &ready)?;
    let (preset_id, preset) =
        updates.with_lists(|lists| preset(lists.current(), &settings, &computer));
    let log = RunLog::create(&data).map_err(|error| error.to_string())?;
    let processors = thread::available_parallelism().map_or(4, usize::from);
    let start = launch::plan(&Inputs {
        settings: &settings,
        card: card.as_ref(),
        preset: &preset,
        ready: &ready,
        game: &joined,
        data_folder: data.path(),
        log: log.path(),
        wayland: wayland.as_deref(),
        processors,
    })
    .map_err(|error| error.to_string())?;
    Ok(Planned {
        start,
        preset: preset_id,
        computer,
        updates,
        record: play && bench.is_none(),
        host,
        _log: log,
        _state: state,
    })
}

/// The system check as the window makes it: with the sandbox on, `trial` first tries the sandbox
/// and `ask` judges what it said. Whatever blocks refuses the start with its sentence.
#[cfg(target_os = "linux")]
fn checked(
    settings: &Settings,
    data_folder: &Path,
    trial: impl FnOnce() -> Sandbox,
    ask: impl FnOnce(&Needs) -> Report,
) -> Result<Report, String> {
    let report = ask(&Needs {
        sandbox: if settings.sandbox_off {
            Sandbox::Off
        } else {
            trial()
        },
        data_folder: data_folder.to_owned(),
        to_download: 0,
        for_shaders: 0,
        hdr: settings.hdr,
    });
    let blocking: Vec<String> = report
        .problems
        .iter()
        .filter(|problem| problem.blocks())
        .map(crate::tester::sentence)
        .collect();
    if blocking.is_empty() {
        Ok(report)
    } else {
        Err(format!(
            "the game cannot start here: {}",
            blocking.join("; ")
        ))
    }
}

/// Starts the game as planned, and stops it on SIGTERM and Ctrl+C.
#[cfg(target_os = "linux")]
pub(crate) fn start(planned: &Planned) -> Result<(Game, Signals), String> {
    let start = &planned.start;
    let desktop = Desktop {
        host: planned.host.clone(),
        environment: host_environment::current(),
        session_bus: env::var("DBUS_SESSION_BUS_ADDRESS").ok(),
    };
    say(&format!(
        "starting the game; its log is {}",
        start.log.display()
    ));
    for switch in &start.withheld {
        say(&format!(
            "this launcher cannot give the game its {switch} yet"
        ));
    }
    let told = |reach| say(reached(reach));
    let game = if planned.record {
        start.start_for_person(&desktop, told, &planned.updates)
    } else {
        launch::start(start, &desktop, told)
    }
    .map_err(|error| error.to_string())?;
    if let Some(error) = game.pads_withheld() {
        say(&format!("the game gets no controllers this time: {error}"));
    }
    match launch::stop_on_signals(game.stopper()) {
        Ok(signals) => Ok((game, signals)),
        Err(error) => {
            // A game nobody could stop must not outlive the start that failed.
            drop(game.stop());
            drop(game.wait());
            Err(format!("the game was stopped: {error}"))
        }
    }
}

/// Where a finished setup lies. A setup that still has to download says so and downloads nothing.
#[cfg(target_os = "linux")]
fn ready_without_downloads(data: &DataFolder, files: &Files, host: &Host) -> Result<Ready, String> {
    let cancel = Cancel::default();
    let mut missing = 0;
    let ready = setup::prepare(data, files, host, &cancel, &mut |event| {
        if let Event::Plan(planned) = event {
            missing = planned.iter().map(|part| part.download).sum();
            if missing > 0 {
                cancel.cancel();
            }
        }
    });
    match ready {
        Err(_) if missing > 0 => Err(not_set_up(missing)),
        ready => ready.map_err(|error| error.to_string()),
    }
}

/// What `--play` says about `missing` bytes it does not download.
#[cfg(any(target_os = "linux", windows))]
fn not_set_up(missing: u64) -> String {
    format!(
        "the game is not set up: {} MB are still to download; press Play once in Sixstar's window",
        missing.div_ceil(1_000_000)
    )
}

/// The game's folder and exe as the person picked them, joined for larp.
#[cfg(target_os = "linux")]
fn joined(settings: &Settings, ready: &Ready) -> Result<join::Joined, String> {
    let (Some(game_folder), Some(exe)) = (&settings.game_folder, &settings.game_exe) else {
        return Err("choose the game's folder and exe in Sixstar's window first".to_owned());
    };
    let exe_name = exe
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("{} has no name larp can take", exe.display()))?;
    join::join(
        &Originals {
            game_folder,
            exe,
            exe_name,
        },
        &ready.game.join(JOINED),
    )
    .map_err(|error| error.to_string())
}

/// The id and the settings of the preset the person chose, or else the one picked for the computer
/// the check described, with the person's own changes over them.
#[cfg(any(target_os = "linux", windows))]
fn preset(
    list: &List,
    settings: &Settings,
    computer: &preset::Computer,
) -> (Option<String>, Vec<Setting>) {
    let chosen = match &settings.profile {
        Profile::Named { name, .. } => Some(name.as_str()),
        Profile::Automatic { .. } | Profile::Unknown { .. } => None,
    };
    let picked = preset::pick(list, computer, chosen);
    if let Some(picked) = &picked
        && let Some(gone) = &picked.gone
    {
        say(&format!(
            "the preset {gone:?} is no longer offered; {} counts instead",
            picked.preset.name
        ));
    }
    let preset = picked.map(|picked| picked.preset);
    let launch = Launch::new(preset, computer, &settings.profile_switches);
    for left_out in &launch.unusable {
        say(&format!(
            "the change of {} is left out: {}",
            left_out.name, left_out.why
        ));
    }
    let chosen = launch
        .settings
        .into_iter()
        .map(|applied| applied.setting)
        .collect();
    (preset.map(|preset| preset.id.clone()), chosen)
}

/// What changed in how the game's sound reaches the desktop.
#[cfg(target_os = "linux")]
fn reached(reach: Reach) -> &'static str {
    match (reach.way, reach.reached) {
        (Way::Speakers, true) => "the game's sound reaches the desktop",
        (Way::Speakers, false) => {
            "the game's sound does not reach the desktop; the game plays on silent"
        }
        (Way::Microphone, true) => "the desktop's microphone reaches the game",
        (Way::Microphone, false) => {
            "the desktop's microphone does not reach the game; the game plays on without it"
        }
    }
}

/// Asks how the game does as the window would, and says what changes.
#[cfg(any(target_os = "linux", windows))]
fn watch_to_end(mut game: Game) -> Outcome {
    let mut said = Status::default();
    while !game.has_ended() {
        let status = game.status();
        if let Some(line) = news(&said, &status) {
            say(&line);
        }
        said = status;
        thread::sleep(watch::INTERVAL);
    }
    game.wait()
}

#[cfg(any(target_os = "linux", windows))]
pub(crate) fn news(before: &Status, now: &Status) -> Option<String> {
    if now.pictures && !before.pictures {
        return Some("the game shows pictures".to_owned());
    }
    if now.shaders != before.shaders
        && let Some(shaders) = now.shaders
    {
        let mut line = format!("preparing shaders: {} left", shaders.left);
        if let Some(all) = shaders.all {
            write!(line, " of {all}").expect("a string takes every text");
        }
        return Some(line);
    }
    match (before.silence, now.silence) {
        (None, Some(silence)) => Some(format!(
            "the game has been quiet for {} s, with {} s of processor time meanwhile",
            silence.quiet_for.as_secs(),
            silence.busy_meanwhile.as_secs()
        )),
        _ => None,
    }
}

#[cfg(any(target_os = "linux", windows))]
pub(crate) fn ending(outcome: &Outcome) -> String {
    let mut text = match &outcome.ending.verdict {
        Verdict::Stopped => stopped(outcome),
        Verdict::Ended => "the game ended normally".to_owned(),
        Verdict::Crashed(crash) => {
            let mut text = "the game crashed".to_owned();
            if let Some(code) = crash.code {
                write!(text, " with exit code {code}").expect("a string takes every text");
            }
            if let Some(line) = &crash.line {
                write!(text, ": {line}").expect("a string takes every text");
            }
            text
        }
    };
    write!(text, "; its log is {}", outcome.log.display()).expect("a string takes every text");
    text
}

/// Why a stopped game stopped: on Linux the controller watch may have stopped it.
#[cfg(target_os = "linux")]
fn stopped(outcome: &Outcome) -> String {
    match &outcome.breach {
        Some(Breach::Taken { node }) => format!(
            "the game was stopped: {} took the device number of a controller it was given and is \
             not marked as a controller",
            node.display()
        ),
        Some(Breach::Lost) => {
            "the game was stopped: its controllers could no longer be watched".to_owned()
        }
        None => "the game was stopped".to_owned(),
    }
}

/// Why a stopped game stopped: Windows runs no controller watch.
#[cfg(windows)]
fn stopped(_outcome: &Outcome) -> String {
    "the game was stopped".to_owned()
}

/// 0 after a game that ended normally, 128 and the signal's number after a stop by a signal, 1
/// otherwise.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn exit_code(verdict: &Verdict, signal: Option<i32>) -> u8 {
    match (verdict, signal) {
        (Verdict::Ended, _) => 0,
        (Verdict::Stopped, Some(signal)) => u8::try_from(128 + signal).unwrap_or(1),
        (Verdict::Stopped | Verdict::Crashed(_), _) => 1,
    }
}

#[cfg(any(target_os = "linux", windows))]
pub(crate) fn say(line: &str) {
    // Lutris and Steam may close the terminal; the game goes on regardless.
    drop(writeln!(io::stderr(), "sixstar: {line}"));
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::cell::RefCell;
    use std::fs;
    use std::path::PathBuf;

    use sixstar::engine::hardware::{Card, Driver, DriverId, Kind, Maker, NamespaceRule, Problem};
    use sixstar::engine::launch::KeptAwake;
    use sixstar::engine::list::{Choice, Larp, Preset, Size, Source, System, When};
    use sixstar::engine::state::SourcePart;
    use sixstar::engine::watch::{Crash, Ending};

    use super::*;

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

    fn command_folders(root: &Path) -> (Folders, PathBuf) {
        let folders = Folders {
            config: root.join("config"),
            data: root.join("data"),
        };
        fs::create_dir_all(&folders.config).expect("the config folder");
        fs::create_dir_all(&folders.data).expect("the data folder");
        (folders, root.join("home"))
    }

    fn supplied_report(card: Option<Card>) -> Report {
        Report {
            cards: card.iter().cloned().collect(),
            card,
            wayland: None,
            memory: Some(64 << 30),
            threads: Some(24),
            display: None,
            problems: Vec::new(),
        }
    }

    fn built_in_files() -> (List, Larp) {
        let folder = tempfile::tempdir().expect("a folder for the list");
        let list = Lists::open(folder.path()).current().clone();
        let larp = Larp::for_card(&list.larp, System::Linux, Some(CardMaker::Nvidia))
            .expect("a Linux larp")
            .clone();
        (list, larp)
    }

    /// What the update starter consumed in one start.
    struct Started {
        daily: bool,
        hosts: Vec<String>,
    }

    fn personal_plan(
        folders: &Folders,
        home: &Path,
        report: &Report,
        play: bool,
    ) -> Result<(Chosen, Option<Started>), String> {
        let seen = RefCell::new(None);
        let chosen = choose(
            folders,
            play,
            None,
            || Some(home.to_owned()),
            |needs| {
                assert_eq!(needs.sandbox, Sandbox::Off);
                report.clone()
            },
            |lists, folder, maker, daily, hosts, told| {
                let started = Started { daily, hosts };
                let answer = Updates::start_with_hosts(
                    lists,
                    folder,
                    maker,
                    started.daily,
                    started.hosts.clone(),
                    told,
                );
                let mut slot = seen.borrow_mut();
                assert!(slot.is_none(), "the update starter was called twice");
                *slot = Some(started);
                answer
            },
        )?;
        Ok((chosen, seen.into_inner()))
    }

    fn assert_data_folder_empty(folders: &Folders) {
        assert!(
            fs::read_dir(&folders.data)
                .expect("read the data folder")
                .next()
                .is_none(),
            "the data folder changed"
        );
    }

    #[test]
    fn linux_commands_plan_the_persons_larp_sdl3_and_list_hosts_in_order_without_downloading() {
        let (list, larp) = built_in_files();
        let sdl3 = list.sdl3.files.first().expect("an sdl3").clone();
        let root = tempfile::tempdir().expect("a folder for the command");
        let (folders, home) = command_folders(root.path());
        let mut settings = Settings::default();
        settings.sandbox_off = true;
        settings.sound = false;
        for address in PERSONAL_LARP {
            settings
                .sources
                .add_address(SourcePart::Larp, address)
                .expect("a larp address");
        }
        for address in PERSONAL_SDL3 {
            settings
                .sources
                .add_address(SourcePart::Sdl3, address)
                .expect("an sdl3 address");
        }
        for host in PERSONAL_HOSTS {
            settings.sources.add_host(host).expect("a list host");
        }
        settings.save(&folders.config).expect("save the settings");
        let report = supplied_report(Some(card("A graphics card", Maker::Nvidia, 16_384)));
        for play in [false, true] {
            let (chosen, started) = personal_plan(&folders, &home, &report, play)
                .unwrap_or_else(|error| panic!("{play}: {error}"));
            let started = started.expect("the update thread started");
            assert!(!started.daily, "{play}");
            let expected_hosts: Vec<String> = PERSONAL_HOSTS
                .iter()
                .map(|host| (*host).to_owned())
                .collect();
            assert_eq!(started.hosts, expected_hosts, "{play}");
            assert_eq!(
                chosen.card.as_ref().map(|card| card.maker),
                Some(Maker::Nvidia)
            );
            let mut larp_addresses: Vec<String> = PERSONAL_LARP
                .iter()
                .map(|address| (*address).to_owned())
                .collect();
            larp_addresses.extend(larp.file.addresses.iter().cloned());
            assert_eq!(chosen.files.larp.addresses, larp_addresses, "{play}");
            let mut sdl3_addresses: Vec<String> = PERSONAL_SDL3
                .iter()
                .map(|address| (*address).to_owned())
                .collect();
            sdl3_addresses.extend(sdl3.addresses.iter().cloned());
            assert_eq!(chosen.files.sdl3.addresses, sdl3_addresses, "{play}");
            assert_eq!(chosen.files.larp.size, larp.file.size, "{play}");
            assert_eq!(chosen.files.sdl3.size, sdl3.size, "{play}");
            assert!(chosen.missing > 0, "{play}");
            let missing = chosen.missing;
            let refused = finish_plan(play, None, chosen);
            assert_eq!(refused.err(), Some(not_set_up(missing)), "{play}");
            assert_data_folder_empty(&folders);
        }
    }

    #[test]
    fn clearing_the_persons_sources_changes_the_linux_plans_not_their_sizes() {
        let (list, larp) = built_in_files();
        let sdl3 = list.sdl3.files.first().expect("an sdl3").clone();
        let root = tempfile::tempdir().expect("a folder for the command");
        let (folders, home) = command_folders(root.path());
        let report = supplied_report(Some(card("A graphics card", Maker::Nvidia, 16_384)));
        let expected_hosts: Vec<String> = PERSONAL_HOSTS
            .iter()
            .map(|host| (*host).to_owned())
            .collect();
        for play in [false, true] {
            let mut settings = Settings::default();
            settings.sandbox_off = true;
            settings.sound = false;
            for address in PERSONAL_LARP {
                settings
                    .sources
                    .add_address(SourcePart::Larp, address)
                    .expect("a larp address");
            }
            for address in PERSONAL_SDL3 {
                settings
                    .sources
                    .add_address(SourcePart::Sdl3, address)
                    .expect("an sdl3 address");
            }
            for host in PERSONAL_HOSTS {
                settings.sources.add_host(host).expect("a list host");
            }
            settings.save(&folders.config).expect("save the settings");
            let (with_sources, started) = personal_plan(&folders, &home, &report, play)
                .unwrap_or_else(|error| panic!("{play}: {error}"));
            let started = started.expect("the update thread started");
            assert!(!started.daily, "{play}");
            assert_eq!(started.hosts, expected_hosts, "{play}");
            let (larp_size, sdl3_size) =
                (with_sources.files.larp.size, with_sources.files.sdl3.size);
            let planned_larp = with_sources.files.larp.addresses.clone();
            let planned_sdl3 = with_sources.files.sdl3.addresses.clone();
            let missing_with = with_sources.missing;
            assert_eq!(
                finish_plan(play, None, with_sources).err(),
                Some(not_set_up(missing_with))
            );
            assert_data_folder_empty(&folders);

            settings.sources.clear();
            settings
                .save(&folders.config)
                .expect("save the cleared settings");
            let (without_sources, started) = personal_plan(&folders, &home, &report, play)
                .unwrap_or_else(|error| panic!("{play}: {error}"));
            let started = started.expect("the update thread started");
            assert!(!started.daily, "{play}");
            assert_eq!(started.hosts, Vec::<String>::new(), "{play}");
            assert_eq!(without_sources.files.larp.size, larp_size, "{play}");
            assert_eq!(without_sources.files.sdl3.size, sdl3_size, "{play}");
            assert_eq!(
                without_sources.files.larp.addresses, larp.file.addresses,
                "{play}"
            );
            assert_eq!(
                without_sources.files.sdl3.addresses, sdl3.addresses,
                "{play}"
            );
            assert_ne!(without_sources.files.larp.addresses, planned_larp, "{play}");
            assert_ne!(without_sources.files.sdl3.addresses, planned_sdl3, "{play}");
            let missing = without_sources.missing;
            assert_eq!(missing, missing_with, "{play}");
            assert_eq!(
                finish_plan(play, None, without_sources).err(),
                Some(not_set_up(missing))
            );
            assert_data_folder_empty(&folders);
        }
    }

    #[test]
    fn malformed_stored_sources_are_left_out_of_the_linux_plan() {
        let (list, larp) = built_in_files();
        let sdl3 = list.sdl3.files.first().expect("an sdl3").clone();
        let root = tempfile::tempdir().expect("a folder for the command");
        let (folders, home) = command_folders(root.path());
        let raw = serde_json::json!({
            "version": 1,
            "sandbox_off": true,
            "sound": false,
            "sources": {
                "larp": [
                    "https://larp-one.example/larp.zip",
                    "http://bad.example/larp.zip",
                    "https://larp-two.example/larp.zip",
                ],
                "sdl3": [
                    "https://sdl-one.example/sdl.zip",
                    "https://user@bad.example/sdl.zip",
                    "https://sdl-two.example/sdl.zip",
                ],
                "hosts": [
                    "https://host-one.example/list/",
                    "https://bad.example/list",
                    "https://host-two.example/list/",
                ],
            },
        });
        fs::write(folders.config.join("settings.json"), raw.to_string())
            .expect("write the settings");
        let report = supplied_report(Some(card("A graphics card", Maker::Nvidia, 16_384)));
        let mut larp_addresses: Vec<String> = PERSONAL_LARP
            .iter()
            .map(|address| (*address).to_owned())
            .collect();
        larp_addresses.extend(larp.file.addresses.iter().cloned());
        let mut sdl3_addresses: Vec<String> = PERSONAL_SDL3
            .iter()
            .map(|address| (*address).to_owned())
            .collect();
        sdl3_addresses.extend(sdl3.addresses.iter().cloned());
        let expected_hosts: Vec<String> = PERSONAL_HOSTS
            .iter()
            .map(|host| (*host).to_owned())
            .collect();
        for play in [false, true] {
            let (chosen, started) = personal_plan(&folders, &home, &report, play)
                .unwrap_or_else(|error| panic!("{play}: {error}"));
            let started = started.expect("the update thread started");
            assert!(!started.daily, "{play}");
            assert_eq!(started.hosts, expected_hosts, "{play}");
            assert_eq!(chosen.files.larp.addresses, larp_addresses, "{play}");
            assert_eq!(chosen.files.sdl3.addresses, sdl3_addresses, "{play}");
            let missing = chosen.missing;
            assert_eq!(
                finish_plan(play, None, chosen).err(),
                Some(not_set_up(missing))
            );
            assert_data_folder_empty(&folders);
        }
    }

    #[test]
    fn a_blocking_hardware_fact_refuses_the_linux_command_without_writing() {
        let root = tempfile::tempdir().expect("a folder for the command");
        let (folders, home) = command_folders(root.path());
        let mut settings = Settings::default();
        settings.sandbox_off = true;
        settings.sound = false;
        settings.save(&folders.config).expect("save the settings");
        let report = Report {
            cards: Vec::new(),
            card: None,
            wayland: None,
            memory: None,
            threads: None,
            display: None,
            problems: vec![Problem::NoGraphicsCard],
        };
        assert!(personal_plan(&folders, &home, &report, false).is_err());
        assert_data_folder_empty(&folders);
    }

    #[test]
    fn an_unknown_proton_choice_refuses_the_linux_command_before_any_download() {
        let root = tempfile::tempdir().expect("a folder for the command");
        let (folders, home) = command_folders(root.path());
        let mut settings = Settings::default();
        settings.sandbox_off = true;
        settings.sound = false;
        settings.proton = sixstar::engine::state::Proton::Unknown {
            kind: "newer".to_owned(),
            unknown: serde_json::Map::new(),
        };
        settings.save(&folders.config).expect("save the settings");
        let report = supplied_report(Some(card("A graphics card", Maker::Nvidia, 16_384)));
        assert!(personal_plan(&folders, &home, &report, false).is_err());
        assert_data_folder_empty(&folders);
    }

    fn built_in() -> List {
        let folder = tempfile::tempdir().expect("a folder for the test");
        Lists::open(folder.path()).current().clone()
    }

    fn card(name: &str, maker: Maker, mebibytes: u64) -> Card {
        Card {
            name: name.to_owned(),
            maker,
            kind: Kind::Own,
            video_memory: mebibytes << 20,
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

    fn choice(name: &str, value: &str, when: When) -> Choice {
        Choice {
            setting: Setting::new(name, value).expect("on the table"),
            source: Source::Larp,
            when,
        }
    }

    /// The built-in list with presets of the test's own: `light` below 7000 MiB, `balanced` from
    /// there.
    fn with_presets() -> List {
        let maker = |maker| When {
            maker: Some(maker),
            ..When::default()
        };
        let mut list = built_in();
        let light = Preset {
            id: "light".to_owned(),
            name: "Light".to_owned(),
            line: "A line".to_owned(),
            memory_from: 0,
            memory_to: Some(7000),
            ram_from: 16_384,
            cores_from: 4,
            needs: Vec::new(),
            settings: vec![
                choice("LARP_UPSCALER", "dlss", maker(CardMaker::Nvidia)),
                choice("LARP_UPSCALER", "off", When::default()),
                choice("LARP_FRAME_RATE", "30", When::default()),
            ],
            measured: Vec::new(),
        };
        list.presets = vec![light, balanced()];
        list
    }

    fn balanced() -> Preset {
        let maker = |maker| When {
            maker: Some(maker),
            ..When::default()
        };
        Preset {
            id: "balanced".to_owned(),
            name: "Balanced".to_owned(),
            line: "A line".to_owned(),
            memory_from: 7000,
            memory_to: None,
            ram_from: 16_384,
            cores_from: 6,
            needs: Vec::new(),
            settings: vec![
                choice("LARP_UPSCALER", "dlss", maker(CardMaker::Nvidia)),
                choice("LARP_UPSCALER", "fsr", maker(CardMaker::Amd)),
                choice("LARP_UPSCALER", "off", When::default()),
                choice(
                    "LARP_FRAME_GENERATION",
                    "2x",
                    When {
                        memory_from: Some(12_000),
                        ..When::default()
                    },
                ),
                choice("LARP_FRAME_GENERATION", "off", When::default()),
                choice(
                    "LARP_RESOLUTION",
                    "2560x1440",
                    When {
                        display_from: Some(Size {
                            width: 2560,
                            height: 1440,
                        }),
                        ..When::default()
                    },
                ),
                choice("LARP_RESOLUTION", "1920x1080", When::default()),
                choice(
                    "LARP_TEXTURE_DETAIL",
                    "full",
                    When {
                        families: vec!["rdna3".to_owned()],
                        ..When::default()
                    },
                ),
                choice("--console", "series-s", When::default()),
            ],
            measured: Vec::new(),
        }
    }

    fn named(name: &str) -> Settings {
        let mut settings = Settings::default();
        settings.profile = Profile::named(name.to_owned());
        settings
    }

    fn computer(card: Option<&Card>) -> preset::Computer {
        preset::Computer {
            card: card.map(|card| preset::Card {
                name: card.name.clone(),
                maker: CardMaker::of(card),
                video_memory: Some(card.video_memory),
            }),
            ..preset::Computer::default()
        }
    }

    fn chosen(settings: &Settings, card: Option<&Card>) -> Vec<String> {
        preset(&with_presets(), settings, &computer(card))
            .1
            .iter()
            .map(|setting| format!("{}={}", setting.name(), setting.value()))
            .collect()
    }

    /// A card of 24 GB on a display of `size`, checked on a computer of 64 GiB and 24 threads.
    fn found(size: Option<(u32, u32)>, with_card: bool) -> preset::Computer {
        let card =
            with_card.then(|| card("AMD Radeon RX 7900 XTX (RADV NAVI31)", Maker::Amd, 24_576));
        preset::Computer::of(&Report {
            cards: card.iter().cloned().collect(),
            card,
            wayland: None,
            memory: Some(64 << 30),
            threads: Some(24),
            display: size.map(|(width, height)| Size { width, height }),
            problems: Vec::new(),
        })
    }

    /// The computer the check described picks as the window does: a 24 GB card gets Very High at
    /// the display's size, 4K only on a 4K display; with no card the lightest preset counts.
    #[test]
    fn the_preset_follows_the_display_and_the_card_the_check_found() {
        let settings = Settings::default();
        let (id, chosen) = preset(&built_in(), &settings, &found(Some((3840, 2160)), true));
        assert_eq!(id.as_deref(), Some("very-high"));
        assert!(
            chosen
                .iter()
                .any(|set| set.name() == "LARP_RESOLUTION" && set.value() == "3840x2160"),
            "{chosen:?}"
        );
        let (id, chosen) = preset(&built_in(), &settings, &found(Some((1920, 1080)), true));
        assert_eq!(id.as_deref(), Some("very-high"));
        assert!(
            chosen
                .iter()
                .any(|set| set.name() == "LARP_RESOLUTION" && set.value() == "1920x1080"),
            "{chosen:?}"
        );
        let (id, chosen) = preset(&built_in(), &settings, &found(None, false));
        assert_eq!(id.as_deref(), Some("very-low"));
        assert!(
            chosen
                .iter()
                .any(|set| set.name() == "LARP_RESOLUTION" && set.value() == "1280x720"),
            "{chosen:?}"
        );
    }

    /// The bench's card budget reaches the start as the person's own change would, and only for
    /// that start; one the table does not take refuses before anything starts.
    #[test]
    fn a_card_budget_the_table_does_not_take_is_refused_before_anything_starts() {
        assert_eq!(budget(None), Ok(()));
        let with = |budget: &str| Changes {
            card_budget: Some(budget.to_owned()),
            ..Changes::default()
        };
        assert_eq!(budget(Some(&with("13500"))), Ok(()));
        for refused in ["0", "05", "abc", "1_048_577", ""] {
            assert_eq!(
                budget(Some(&with(refused))),
                Err(format!(
                    "the card budget cannot be used: the setting --card-budget does not take the \
                     value {refused:?}"
                )),
                "{refused:?}"
            );
        }
    }

    /// The maker, the memory and the family that the card's name gives fit; a display never does.
    #[test]
    fn named_preset_gives_the_first_choice_of_each_name_that_fits_the_card() {
        let settings = named("balanced");
        assert_eq!(
            chosen(
                &settings,
                Some(&card("AMD Radeon RX 7800 XT", Maker::Amd, 12_000))
            ),
            [
                "LARP_UPSCALER=fsr",
                "LARP_FRAME_GENERATION=2x",
                "LARP_RESOLUTION=1920x1080",
                "LARP_TEXTURE_DETAIL=full",
                "--console=series-s"
            ]
        );
        assert_eq!(
            chosen(
                &settings,
                Some(&card("AMD Radeon RX 5700", Maker::Amd, 12_000))
            ),
            [
                "LARP_UPSCALER=fsr",
                "LARP_FRAME_GENERATION=2x",
                "LARP_RESOLUTION=1920x1080",
                "--console=series-s"
            ]
        );
        assert_eq!(
            chosen(
                &settings,
                Some(&card("NVIDIA GeForce RTX 4070", Maker::Nvidia, 11_999))
            ),
            [
                "LARP_UPSCALER=dlss",
                "LARP_FRAME_GENERATION=off",
                "LARP_RESOLUTION=1920x1080",
                "--console=series-s"
            ]
        );
        assert_eq!(
            chosen(&settings, None),
            [
                "LARP_UPSCALER=off",
                "LARP_FRAME_GENERATION=off",
                "LARP_RESOLUTION=1920x1080",
                "--console=series-s"
            ]
        );
    }

    #[test]
    fn automatic_preset_follows_the_cards_memory_and_the_persons_changes_win() {
        let mut settings = Settings::default();
        settings
            .profile_switches
            .insert("LARP_UPSCALER".to_owned(), "fsr".to_owned());
        settings
            .profile_switches
            .insert("LARP_FRAME_RATE".to_owned(), "40".to_owned());
        assert_eq!(
            chosen(
                &settings,
                Some(&card("NVIDIA GeForce RTX 3070", Maker::Nvidia, 8_192))
            ),
            [
                "LARP_UPSCALER=fsr",
                "LARP_FRAME_GENERATION=off",
                "LARP_RESOLUTION=1920x1080",
                "--console=series-s",
                "LARP_FRAME_RATE=40"
            ]
        );
        assert_eq!(
            chosen(
                &settings,
                Some(&card("NVIDIA GeForce RTX 3050", Maker::Nvidia, 6_999))
            ),
            ["LARP_UPSCALER=fsr", "LARP_FRAME_RATE=40"]
        );
        // The preset for the least memory, without a card or for one the list has gone.
        settings.profile_switches.clear();
        assert_eq!(
            chosen(&settings, None),
            ["LARP_UPSCALER=off", "LARP_FRAME_RATE=30"]
        );
        settings.profile = Profile::named("gone".to_owned());
        assert_eq!(
            chosen(&settings, None),
            ["LARP_UPSCALER=off", "LARP_FRAME_RATE=30"]
        );
        // A change the table refuses is left out, and the others stay.
        settings
            .profile_switches
            .insert("LARP_WINE_NO_SPARSE".to_owned(), "1".to_owned());
        settings
            .profile_switches
            .insert("LARP_FRAME_RATE".to_owned(), "40".to_owned());
        assert_eq!(
            chosen(&settings, None),
            ["LARP_UPSCALER=off", "LARP_FRAME_RATE=40"]
        );
    }

    /// The bench names a preset, a card budget and may turn the sandbox off; nothing else of the
    /// settings moves, a card budget of the person's gives way to the bench's, and a sandbox the
    /// person turned off stays off.
    #[test]
    fn bench_changes_the_preset_and_the_sandbox_alone() {
        let mut person = Settings::default();
        person.hdr = true;
        person
            .profile_switches
            .insert("LARP_FRAME_RATE".to_owned(), "40".to_owned());
        person
            .profile_switches
            .insert("--card-budget".to_owned(), "9000".to_owned());
        let mut changed = person.clone();
        Changes {
            preset: Some("high".to_owned()),
            card_budget: Some("13500".to_owned()),
            sandbox_off: true,
        }
        .apply(&mut changed);
        let mut expected = person.clone();
        expected.profile = Profile::named("high".to_owned());
        expected.sandbox_off = true;
        expected
            .profile_switches
            .insert("--card-budget".to_owned(), "13500".to_owned());
        assert_eq!(changed, expected);

        let mut unchanged = person.clone();
        Changes::default().apply(&mut unchanged);
        assert_eq!(unchanged, person);

        person.sandbox_off = true;
        let mut kept_off = person.clone();
        Changes::default().apply(&mut kept_off);
        assert_eq!(kept_off, person);
    }

    #[test]
    fn exit_code_is_0_only_after_a_game_that_ended_normally() {
        let crash = Verdict::Crashed(Crash {
            code: Some(0),
            line: None,
            known: None,
        });
        let codes = [
            exit_code(&Verdict::Ended, None),
            exit_code(&Verdict::Ended, Some(15)),
            exit_code(&Verdict::Stopped, Some(15)),
            exit_code(&Verdict::Stopped, Some(2)),
            exit_code(&Verdict::Stopped, Some(1)),
            exit_code(&Verdict::Stopped, None),
            exit_code(&crash, None),
            exit_code(&crash, Some(15)),
        ];
        assert_eq!(codes, [0, 0, 143, 130, 129, 1, 1, 1]);
    }

    fn report(problems: Vec<Problem>) -> Report {
        Report {
            cards: Vec::new(),
            card: None,
            wayland: None,
            memory: None,
            threads: None,
            display: None,
            problems,
        }
    }

    /// The window's trial and check, stood in for: what the trial said reaches the check, and the
    /// rule the check found picks the sentence that refuses the start.
    #[test]
    fn play_with_the_sandbox_on_tries_it_first_and_names_the_rule_that_forbids_it() {
        let mut on = Settings::default();
        on.sandbox_off = false;
        let message = "setting up uid map: Permission denied".to_owned();
        let forbidden = Sandbox::NamespacesForbidden {
            message: message.clone(),
        };
        for (rule, said) in [
            (
                NamespaceRule::AppArmor,
                "the game cannot start here: AppArmor's rule does not let bubblewrap make a sandbox",
            ),
            (
                NamespaceRule::Kernel,
                "the game cannot start here: a kernel setting does not let bubblewrap make a sandbox",
            ),
        ] {
            let mut asked = None;
            let refused = checked(
                &on,
                Path::new("/data"),
                || forbidden.clone(),
                |needs| {
                    asked = Some(needs.sandbox.clone());
                    report(vec![Problem::NamespacesForbidden {
                        message: message.clone(),
                        rule,
                    }])
                },
            );
            assert_eq!(asked.as_ref(), Some(&forbidden), "{rule:?}");
            assert_eq!(refused.err().as_deref(), Some(said), "{rule:?}");
        }
    }

    #[test]
    fn play_with_the_sandbox_off_tries_nothing_and_passes_the_hdr_switch_on() {
        let mut off = Settings::default();
        off.sandbox_off = true;
        off.hdr = true;
        let mut asked = None;
        let passed = checked(
            &off,
            Path::new("/data"),
            || panic!("the sandbox was tried"),
            |needs| {
                asked = Some((needs.sandbox.clone(), needs.hdr, needs.data_folder.clone()));
                report(vec![Problem::HdrOnNvidia])
            },
        )
        .expect("advice alone lets the game start");
        assert_eq!(passed.problems, [Problem::HdrOnNvidia]);
        assert_eq!(asked, Some((Sandbox::Off, true, PathBuf::from("/data"))));
    }

    #[test]
    fn ending_says_why_the_launcher_stopped_the_game_itself() {
        let stopped = |breach| Outcome {
            ending: Ending {
                verdict: Verdict::Stopped,
                last_lines: Vec::new(),
            },
            log: PathBuf::from("/data/logs/sixstar-run-000001.log"),
            kept_awake: KeptAwake::Nobody,
            breach,
        };
        let taken = Breach::Taken {
            node: PathBuf::from("/dev/input/event20"),
        };
        assert_eq!(
            [
                ending(&stopped(Some(taken))),
                ending(&stopped(Some(Breach::Lost))),
                ending(&stopped(None)),
            ],
            [
                "the game was stopped: /dev/input/event20 took the device number of a controller \
                 it was given and is not marked as a controller; its log is \
                 /data/logs/sixstar-run-000001.log",
                "the game was stopped: its controllers could no longer be watched; its log is \
                 /data/logs/sixstar-run-000001.log",
                "the game was stopped; its log is /data/logs/sixstar-run-000001.log",
            ]
        );
    }
}
