//! `sixstar --play`: starts the game without a window, as Lutris, Steam or a terminal call it, and
//! the hidden `print-start`, which prints what larp would be started with and starts nothing. Both
//! print the engine's own words; neither downloads anything. The hidden bench starts the game
//! through the same steps.

#[cfg(windows)]
mod windows;

#[cfg(all(test, target_os = "linux"))]
#[path = "../tests/launch/fixture.rs"]
#[expect(
    dead_code,
    reason = "the launch tests' fixture, of which these tests use a part"
)]
mod fixture;

#[cfg(all(test, any(target_os = "linux", windows)))]
#[path = "../tests/support/minisign.rs"]
mod minisign_support;

#[cfg(target_os = "linux")]
use std::env;
#[cfg(any(target_os = "linux", windows))]
use std::fmt::Write as _;
use std::io::{self, Write};
#[cfg(any(target_os = "linux", windows))]
use std::path::Path;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
use std::process::ExitCode;
#[cfg(any(target_os = "linux", windows))]
use std::thread;

#[cfg(target_os = "linux")]
use sixstar::engine::audio::{Reach, Way};
#[cfg(any(target_os = "linux", windows))]
use sixstar::engine::builds;
#[cfg(target_os = "linux")]
use sixstar::engine::fetch::Cancel;
#[cfg(any(target_os = "linux", windows))]
use sixstar::engine::fetch::Step;
#[cfg(any(target_os = "linux", windows))]
use sixstar::engine::find::Gone;
#[cfg(target_os = "linux")]
use sixstar::engine::find::join::{self, Originals};
#[cfg(target_os = "linux")]
use sixstar::engine::hardware::{self, Card, Computer, Needs, Report, Sandbox};
#[cfg(target_os = "linux")]
use sixstar::engine::host_environment;
#[cfg(target_os = "linux")]
use sixstar::engine::launch::{self, Desktop, Holder, Inputs, Signals, Start};
#[cfg(any(target_os = "linux", windows))]
use sixstar::engine::launch::{Game, Outcome};
#[cfg(target_os = "linux")]
use sixstar::engine::list::CardMaker;
#[cfg(target_os = "linux")]
use sixstar::engine::list::Lists;
#[cfg(any(target_os = "linux", windows))]
use sixstar::engine::list::{List, Setting};
#[cfg(target_os = "linux")]
use sixstar::engine::mods::{self, Tools};
#[cfg(any(target_os = "linux", windows))]
use sixstar::engine::preset;
#[cfg(target_os = "linux")]
use sixstar::engine::sandbox::{self, Breach};
#[cfg(any(target_os = "linux", windows))]
use sixstar::engine::setup::{self, Files};
#[cfg(target_os = "linux")]
use sixstar::engine::setup::{Host, Ready};
#[cfg(any(target_os = "linux", windows))]
use sixstar::engine::state::history;
#[cfg(any(target_os = "linux", windows))]
use sixstar::engine::state::{DataFolder, Settings, StartError};
#[cfg(target_os = "linux")]
use sixstar::engine::state::{Folders, Profile, RunLog, State};
#[cfg(target_os = "linux")]
use sixstar::engine::update::Event as UpdateEvent;
#[cfg(any(target_os = "linux", windows))]
use sixstar::engine::update::Updates;
#[cfg(target_os = "linux")]
use sixstar::engine::victory;
#[cfg(any(target_os = "linux", windows))]
use sixstar::engine::watch::{self, Status, Verdict};

/// The exit code of a start that did not happen.
const REFUSED: u8 = 2;
#[cfg(any(target_os = "linux", windows))]
const CHOOSE: &str = "choose the game's folder and exe in SixStar's window first";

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
    Setting::for_launch(CARD_BUDGET, budget)
        .map(drop)
        .map_err(|why| format!("the card budget cannot be used: {why}"))
}

/// A start made from the settings, with the claim on the folders that a launcher holds while its
/// game runs.
#[cfg(target_os = "linux")]
pub(crate) struct Planned {
    pub(crate) start: Start,
    /// The data folder the start was made in, claimed.
    pub(crate) data: DataFolder,
    /// The id of the preset the start was made with.
    pub(crate) preset: Option<String>,
    /// The preset the start was made with, its id and name, for the run history.
    pub(crate) preset_info: Option<history::PresetInfo>,
    /// The computer the start was made on, as its check said.
    pub(crate) computer: preset::Computer,
    updates: Updates,
    /// Whether a game that starts records the versions it started: `--play` alone, never
    /// `print-start` or `bench`.
    record: bool,
    /// A build from its maker's release starts in place of larp's official release.
    build: bool,
    saves: sixstar::engine::saves::Saves,
    release: sixstar::engine::saves::Build,
    automatic: bool,
    host: Host,
    log: RunLog,
    _state: State,
}

pub(crate) fn play() -> ExitCode {
    #[cfg(target_os = "linux")]
    return command(true, plan, play_to_end, io::stdout(), io::stderr());
    #[cfg(windows)]
    return finish(windows::run(true));
}

pub(crate) fn print_start() -> ExitCode {
    #[cfg(target_os = "linux")]
    return command(false, plan, play_to_end, io::stdout(), io::stderr());
    #[cfg(windows)]
    return finish(windows::run(false));
}

pub(crate) fn finish(result: Result<u8, String>) -> ExitCode {
    finish_to(result, io::stderr())
}

fn finish_to(result: Result<u8, String>, mut stderr: impl Write) -> ExitCode {
    match result {
        Ok(code) => ExitCode::from(code),
        Err(why) => {
            // Nobody may read it any more; the exit code says it all the same.
            drop(writeln!(stderr, "sixstar: {why}"));
            ExitCode::from(REFUSED)
        }
    }
}

#[cfg(target_os = "linux")]
fn command(
    play: bool,
    prepare: impl FnOnce(bool, Option<&Changes>) -> Result<Planned, String>,
    launch: impl FnOnce(&Planned) -> Result<u8, String>,
    mut stdout: impl Write,
    stderr: impl Write,
) -> ExitCode {
    let result = prepare(play, None).and_then(|planned| {
        if play {
            return launch(&planned);
        }
        stdout
            .write_all(planned.start.to_string().as_bytes())
            .map(|()| 0)
            .map_err(|error| error.to_string())
    });
    finish_to(result, stderr)
}

#[cfg(target_os = "linux")]
fn play_to_end(planned: &Planned) -> Result<u8, String> {
    play_until(planned, watch_to_end)
}

#[cfg(target_os = "linux")]
fn play_until(planned: &Planned, wait: impl FnOnce(Game) -> Outcome) -> Result<u8, String> {
    let session = planned
        .saves
        .before(&planned.release, planned.automatic)
        .map_err(|error| format!("cannot protect the saves before starting: {error}"))?;
    let (mut game, signals) = start(planned)?;
    let played = history::Played {
        build: history::BuildInfo::of(session.build()),
        preset: planned.preset_info.clone(),
        log: planned
            .log
            .path()
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned),
    };
    let (run, error) = history::begin(&planned.data, played, Box::new(history::SystemClock::new()));
    if let Some(error) = error {
        say(&error.to_string());
    }
    game.record(run);
    if let Err(error) = session.started() {
        say(&format!("cannot record the version played: {error}"));
    }
    let outcome = wait(game);
    if let Err(error) = session.ended() {
        say(&format!("the after-game backup was not saved: {error}"));
    }
    say(&ending(&outcome));
    Ok(exit_code(&outcome.ending.verdict, signals.received()))
}

/// The files of the next start before a fallback to the version before: larp's official release
/// for the card, the build the settings saved in larp's place, or the larp of the repository the
/// person named, as it lies whole in `data_folder`.
#[cfg(target_os = "linux")]
fn chosen_files(
    updates: &Updates,
    card: Option<&Card>,
    settings: &Settings,
    data_folder: &Path,
) -> Result<Files, builds::StartError> {
    builds::start_files(updates, card, settings, data_folder)
}

/// What larp is started with, from the settings with the bench's changes over them. Downloads
/// nothing, and refuses a start that cannot happen.
#[cfg(target_os = "linux")]
pub(crate) fn plan(play: bool, bench: Option<&Changes>) -> Result<Planned, String> {
    let folders = Folders::from_environment().map_err(|error| error.to_string())?;
    let chosen = choose(
        &folders,
        bench,
        env::home_dir(),
        Lists::open,
        try_sandbox,
        |needs| hardware::check(&Computer::this(), needs),
        Updates::start_with_hosts,
    )?;
    finish_plan(play, bench, chosen)
}

#[cfg(target_os = "linux")]
fn try_sandbox() -> Sandbox {
    Sandbox::tried(sandbox::check())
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

/// Chooses the files and the hosts of a command start from the settings, the supplied list, and the
/// supplied trial of the sandbox and system check.
#[cfg(target_os = "linux")]
fn choose(
    folders: &Folders,
    bench: Option<&Changes>,
    person_home: Option<PathBuf>,
    open: impl FnOnce(&Path) -> Lists,
    trial: impl FnOnce() -> Sandbox,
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
        return Err(format!("{unreadable}; open SixStar's window once first"));
    }
    let lists = open(&folders.config);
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
    // Before the claim on the folders, which a window that plays holds too, and one that gets a game
    // ready: the claim's refusal names that window.
    if chosen.is_absolute() && chosen.is_dir() {
        match launch::holder(&chosen) {
            Ok(Some(Holder::Game)) => {
                return Err("the game is already running: stop it first".to_owned());
            }
            Err(error) => return Err(format!("cannot check the game lock: {error}")),
            Ok(Some(Holder::Setup) | None) => {}
        }
    }
    let state = State::open(folders.clone()).map_err(|error| error.to_string())?;
    if bench.is_some() {
        state
            .check_bench_folder()
            .map_err(|error| error.to_string())?;
    }
    let mut settings = state.settings().clone();
    if let Some(changes) = bench {
        changes.apply(&mut settings);
    }

    let report = checked(&settings, state.data_folder(), trial, ask)?;
    let computer = preset::Computer::of(&report);

    let host = Host {
        person_home: person_home.ok_or("there is no home folder")?,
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
    // Without it, a link to a drive that is not there would count as a game that was never set up.
    Tools::find(state.data_folder()).map_err(|error| error.to_string())?;
    let files = chosen_files(&updates, card_ref, &settings, state.data_folder())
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
        mut files,
        mut missing,
    } = chosen;
    let fell_back = play
        && bench.is_none()
        && fall_back_to_older(state.data_folder(), &mut files, &mut missing, || {
            builds::start_files_before(&updates, card.as_ref(), &settings, state.data_folder())
        });
    if play {
        victory::playable(&files).map_err(str::to_owned)?;
    }
    // Everything below writes into the data folder only through this judgement of it. A bench
    // run leaves the settings file as it was and refuses a chosen folder normal play has not used.
    let judged = if bench.is_some() {
        state.judge_keeping_settings()
    } else {
        state.judge()
    };
    let data = startable(judged, &settings, missing)?;
    let saves = sixstar::engine::saves::Saves::open(data.clone(), &settings)
        .map_err(|error| error.to_string())?;
    saves.check().map_err(|error| error.to_string())?;
    if play {
        mods::switch_off_blocked(&data, &updates).map_err(|error| error.to_string())?;
    }
    let mut ready = ready_without_downloads(&data, &files, &host)?;
    ready.saves = saves.root();
    let release = sixstar::engine::saves::Build::chosen(&files, &updates);
    let joined = joined(&settings, data.path())?;
    let (preset_id, preset_info, preset) =
        updates.with_lists(|lists| preset(lists.current(), &settings, &computer));
    if bench.is_some() {
        // A benchmark measures the picture larp starts with; changes left in its files would
        // measure another one.
        let own = sixstar::engine::launch::graphics::own_defaults(card.as_ref(), &ready.larp_exe);
        let target = sixstar::engine::launch::graphics::Target::new(
            data.path(),
            &ready.saves,
            saves.id(),
            &settings,
            &preset,
        )
        .with_own(&own)
        .with_rules(
            files
                .build
                .as_ref()
                .map_or_else(sixstar::engine::list::Rules::default, |build| {
                    build.rules.clone()
                }),
        );
        let open = target.open_changes().map_err(|error| error.to_string())?;
        if !open.is_empty() {
            return Err(
                "the game's settings hold changes from the last game: keep or restore them in \
                 SixStar's window first"
                    .to_owned(),
            );
        }
    }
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
        build: files.build.as_ref(),
    })
    .map_err(|error| error.to_string())?;
    if fell_back {
        take_back_for_start(&updates);
    }
    Ok(Planned {
        start,
        data,
        preset: preset_id,
        preset_info,
        computer,
        updates,
        record: play && bench.is_none(),
        build: files.build.is_some(),
        saves,
        release,
        automatic: settings.automatic_backups,
        host,
        log,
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
    let build = builds::saves_build_id(settings, data_folder);
    let report = ask(&Needs {
        sandbox: if settings.sandbox_off {
            Sandbox::Off
        } else {
            trial()
        },
        nvidia_shader_cache: setup::nvidia_shader_cache(data_folder, build.as_deref()),
        data_folder: data_folder.to_owned(),
        to_download: 0,
        for_shaders: 0,
        // The official larp's documents name no processor feature its build needs.
        cpu_features: &[],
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
    for left_out in &start.left_out {
        say(&format!("left out: {left_out}"));
    }
    let told = |reach| say(reached(reach));
    let game = if planned.record {
        start.start_for_person(&desktop, told, &planned.updates, planned.build)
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

/// When a part of the version the person said yes to is not unpacked yet and the version started
/// last is whole, the command starts that one instead, also where the newer one's archives lie
/// here: they can be damaged, or find no space. The yes is taken back once the start goes ahead.
#[cfg(any(target_os = "linux", windows))]
fn fall_back_to_older(
    data_folder: &Path,
    files: &mut Files,
    missing: &mut u64,
    older: impl FnOnce() -> Option<Result<Files, builds::StartError>>,
) -> bool {
    if setup::is_set_up(data_folder, files) {
        return false;
    }
    let Some(Ok(older)) = older() else {
        return false;
    };
    // Archives alone make the older one better only than a version that needs a download.
    let is_better = setup::is_set_up(data_folder, &older)
        || (*missing > 0 && setup::still_to_download(data_folder, &older) == 0);
    if is_better {
        *files = older;
        *missing = 0;
    }
    is_better
}

/// Forgets a yes whose version was not started; a save that fails is logged and still counts
/// until the launcher ends.
#[cfg(any(target_os = "linux", windows))]
fn take_back_for_start(updates: &Updates) {
    if let Err(error) = updates.take_back() {
        say(&format!("going back to the versions before: {error}"));
    }
}

/// Where a finished setup lies. A setup that still has to download says so and downloads nothing.
#[cfg(target_os = "linux")]
fn ready_without_downloads(data: &DataFolder, files: &Files, host: &Host) -> Result<Ready, String> {
    let cancel = Cancel::default();
    let mut missing = 0;
    let ready = setup::prepare(data, files, host, &cancel, &mut |event| {
        let bytes = bytes_to_download(&event);
        if bytes > 0 {
            missing = bytes;
            cancel.cancel();
        }
    });
    match ready {
        Err(_) if missing > 0 => Err(not_set_up(missing)),
        ready => ready.map_err(|error| error.to_string()),
    }
}

/// The bytes a setup that tells `event` is about to download: those of its plan, or those of an
/// archive that lay here whole and turned out damaged.
#[cfg(any(target_os = "linux", windows))]
fn bytes_to_download(event: &setup::Event) -> u64 {
    match event {
        setup::Event::Plan(planned) => planned.iter().map(|part| part.download).sum(),
        setup::Event::Fetching { progress, .. } if progress.step == Step::Downloading => {
            progress.total.saturating_sub(progress.done)
        }
        setup::Event::Fetching { .. }
        | setup::Event::Fetched { .. }
        | setup::Event::Preparing { .. }
        | setup::Event::Done { .. } => 0,
    }
}

/// What `--play` says about `missing` bytes it does not download.
#[cfg(any(target_os = "linux", windows))]
fn not_set_up(missing: u64) -> String {
    format!(
        "the game is not set up: {} MB are still to download; press Play once in SixStar's window",
        missing.div_ceil(1_000_000)
    )
}

/// The `judged` data folder of a start that has its game and no `missing` bytes, or what it lacks:
/// a game that is gone comes before what is still to download.
#[cfg(any(target_os = "linux", windows))]
fn startable(
    judged: Result<DataFolder, StartError>,
    settings: &Settings,
    missing: u64,
) -> Result<DataFolder, String> {
    let data = judged.map_err(|error| match error {
        StartError::GameNotChosen if missing > 0 => not_set_up(missing),
        StartError::GameNotChosen => CHOOSE.to_owned(),
        error => error.to_string(),
    })?;
    match Gone::of(settings) {
        Some(gone) => Err(gone.to_string()),
        None if missing > 0 => Err(not_set_up(missing)),
        None => Ok(data),
    }
}

/// A public key and the signature of `text` by a key of the test's own, made with `minisign` or
/// its test emulation.
#[cfg(all(test, any(target_os = "linux", windows)))]
fn signed_list(text: &str) -> (String, String) {
    let folder = tempfile::tempdir().expect("a key folder");
    minisign_support::minisign(
        folder.path(),
        &["-G", "-W", "-p", "key.pub", "-s", "key.sec", "-E"],
    );
    let public = std::fs::read_to_string(folder.path().join("key.pub"))
        .expect("the public key")
        .lines()
        .nth(1)
        .expect("a key line")
        .to_owned();
    std::fs::write(folder.path().join("sixstar.json"), text).expect("the list");
    minisign_support::minisign(
        folder.path(),
        &[
            "-S",
            "-W",
            "-s",
            "key.sec",
            "-m",
            "sixstar.json",
            "-x",
            "sixstar.json.minisig",
        ],
    );
    let signature =
        std::fs::read_to_string(folder.path().join("sixstar.json.minisig")).expect("the signature");
    (public, signature)
}

/// The game's folder and exe as the person picked them, joined for larp.
#[cfg(target_os = "linux")]
fn joined(settings: &Settings, data_folder: &Path) -> Result<join::Joined, String> {
    let (Some(game_folder), Some(exe)) = (&settings.game_folder, &settings.game_exe) else {
        return Err(CHOOSE.to_owned());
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
        &join::joined_folder(data_folder),
    )
    .map_err(|error| error.to_string())
}

/// The id or name and the settings of the preset the person chose, or else the one picked for the
/// computer the check described, with the person's own changes over them.
#[cfg(any(target_os = "linux", windows))]
fn preset(
    list: &List,
    settings: &Settings,
    computer: &preset::Computer,
) -> (Option<String>, Option<history::PresetInfo>, Vec<Setting>) {
    let (picked, launch) = preset::for_start(Some(list), computer, settings);
    let (id, info) = match picked {
        Some(preset::Chosen::Listed(picked)) => {
            if let Some(gone) = &picked.gone {
                say(&format!(
                    "the preset {gone:?} is no longer offered; {} counts instead",
                    picked.preset.name
                ));
            }
            (
                Some(picked.preset.id.clone()),
                Some(history::PresetInfo {
                    id: Some(picked.preset.id.clone()),
                    name: picked.preset.name.clone(),
                }),
            )
        }
        Some(preset::Chosen::Own(picked)) => (
            Some(picked.preset.name.clone()),
            Some(history::PresetInfo {
                id: None,
                name: picked.preset.name.clone(),
            }),
        ),
        None => (None, None),
    };
    let chosen = launch
        .settings
        .into_iter()
        .map(|applied| applied.setting)
        .collect();
    (id, info, chosen)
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
        // The game could have read a keyboard, a mouse or a device nothing showed to be a
        // controller.
        Some(Breach::Taken { node }) => format!(
            "the game was stopped: {} has the device number of a controller it was given and is \
             not known to be only a controller",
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
#[path = "../tests/launch/save_runs.rs"]
mod save_runs;

#[cfg(all(test, target_os = "linux"))]
#[path = "../tests/launch/mods.rs"]
mod mod_start;

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::ffi::OsStr;
    use std::fs;
    use std::path::PathBuf;

    use sixstar::engine::hardware::{
        Card, Driver, DriverId, Kind, Maker, NamespaceRule, Problem, SystemFacts,
    };
    use sixstar::engine::launch::KeptAwake;
    use sixstar::engine::list::{Choice, Larp, Preset, Size, Source, System, When};
    use sixstar::engine::setup::FilesError;
    use sixstar::engine::state::SourcePart;
    use sixstar::engine::watch::{Crash, Ending};

    use super::fixture::{Fixture, copy_into, environment, sandbox_off_settings, tree, win};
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
            system: SystemFacts::default(),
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
    ) -> Result<(Chosen, Option<Started>), String> {
        let seen = RefCell::new(None);
        let chosen = choose(
            folders,
            None,
            Some(home.to_owned()),
            Lists::open,
            try_sandbox,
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
            let (chosen, started) = personal_plan(&folders, &home, &report)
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
            let (with_sources, started) = personal_plan(&folders, &home, &report)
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
            let (without_sources, started) = personal_plan(&folders, &home, &report)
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
            let (chosen, started) = personal_plan(&folders, &home, &report)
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
            system: SystemFacts::default(),
            problems: vec![Problem::NoGraphicsCard],
        };
        assert!(personal_plan(&folders, &home, &report).is_err());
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
        assert!(personal_plan(&folders, &home, &report).is_err());
        assert_data_folder_empty(&folders);
    }

    fn built_in() -> List {
        let folder = tempfile::tempdir().expect("a folder for the test");
        Lists::open(folder.path()).current().clone()
    }

    /// A `--play` start whose newer version is not downloaded yet starts the version it started
    /// last, taking the yes back once the start goes ahead; hidden `print-start` refuses without
    /// touching the versions, and a version before that is not whole still refuses.
    #[test]
    fn a_command_start_goes_back_to_the_started_version_when_the_newer_files_are_not_here() {
        let fixture = Fixture::new();
        fixture.set_up("exit 0");
        fixture.write_settings(&sandbox_off_settings(&fixture));
        let old_text = fixture::BUILT_IN;
        let mut new_list: serde_json::Value =
            serde_json::from_str(old_text).expect("the built-in list");
        new_list["serial"] = serde_json::json!(11);
        for larp in new_list["larp"].as_array_mut().expect("the larps") {
            if larp["system"] == "linux" && larp["maker"] == "amd" {
                larp["version"] = serde_json::json!("v9.9.9");
                let size = larp["file"]["size"].as_u64().expect("a size") + 1;
                larp["file"]["size"] = serde_json::json!(size);
                larp["file"]["sha256"] = serde_json::json!("09".repeat(32));
            }
        }
        let new_text = new_list.to_string();
        let (public, signature) = signed_list(&new_text);
        let versions = serde_json::json!({
            "checked_at": null,
            "larp": {
                "in_use": { "list": old_text, "signature": "" },
                "trying": { "list": new_text, "signature": signature },
            },
            "proton": {
                "in_use": { "list": old_text, "signature": "" },
                "trying": null,
            },
        });
        let plan_in = |fixture: &Fixture, play: bool| -> Result<Planned, String> {
            let folders = fixture.folders();
            let chosen = choose(
                &folders,
                None,
                Some(fixture.path("home")),
                |config| Lists::open_from(config, &public, old_text).expect("the test list"),
                try_sandbox,
                |_| found_report(Some((3840, 2160)), true),
                Updates::start_with_hosts,
            )?;
            finish_plan(play, None, chosen)
        };
        let versions_path = fixture.path("home/.config/sixstar/updates.json");

        // A hidden `print-start` still says what it would need and leaves the yes waiting.
        fs::write(&versions_path, versions.to_string()).expect("write the versions");
        let before = fs::read(&versions_path).expect("the versions");
        let refused = plan_in(&fixture, false);
        assert!(
            refused
                .as_ref()
                .is_err_and(|error| error.starts_with("the game is not set up")),
            "{:?}",
            refused.err()
        );
        assert_eq!(
            fs::read(&versions_path).expect("the versions"),
            before,
            "print-start wrote the versions"
        );

        // The next `--play` starts the version started last and takes the yes back.
        let planned = plan_in(&fixture, true).expect("the version started last starts");
        assert_eq!(planned.preset.as_deref(), Some("very-high"));
        // The saves are kept for the version that starts, not for the one that waits.
        assert_eq!(
            planned.release,
            sixstar::engine::saves::Build::official("v1.3.1")
        );
        let saved: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&versions_path).expect("the versions file"))
                .expect("a versions record");
        assert!(
            saved["larp"]["trying"].is_null() && saved["larp"]["in_use"].is_object(),
            "the yes was taken back: {saved}"
        );
        drop(planned);

        // When the version before is not whole either, `--play` still refuses and keeps the yes.
        let fixture = Fixture::new();
        fixture.write_settings(&sandbox_off_settings(&fixture));
        let versions_path = fixture.path("home/.config/sixstar/updates.json");
        fs::write(&versions_path, versions.to_string()).expect("write the versions");
        let before = fs::read(&versions_path).expect("the versions");
        let refused = plan_in(&fixture, true);
        assert!(
            refused
                .as_ref()
                .is_err_and(|error| error.starts_with("the game is not set up")),
            "{:?}",
            refused.err()
        );
        assert_eq!(
            fs::read(&versions_path).expect("the versions"),
            before,
            "a refused start wrote the versions"
        );
    }

    /// The window was closed while a newer version was checked or unpacked: its archive lies whole
    /// in the work folder and is no version yet, and this one is damaged. `--play` starts the
    /// version started last where that one is whole, and else says what is missing: it never
    /// downloads the archive anew.
    #[test]
    fn a_command_start_goes_back_to_the_started_version_when_the_newer_archive_is_only_downloaded()
    {
        const SIZE: usize = 4096;
        let old_text = fixture::BUILT_IN;
        let mut new_list: serde_json::Value =
            serde_json::from_str(old_text).expect("the built-in list");
        new_list["serial"] = serde_json::json!(11);
        for larp in new_list["larp"].as_array_mut().expect("the larps") {
            if larp["system"] == "linux" && larp["maker"] == "amd" {
                larp["version"] = serde_json::json!("v9.9.9");
                larp["file"]["addresses"] = serde_json::json!(["https://example.invalid/larp.zip"]);
                larp["file"]["size"] = serde_json::json!(SIZE);
                larp["file"]["sha256"] = serde_json::json!("09".repeat(32));
            }
        }
        let new_text = new_list.to_string();
        let (public, signature) = signed_list(&new_text);
        let versions = serde_json::json!({
            "checked_at": null,
            "larp": {
                "in_use": { "list": old_text, "signature": "" },
                "trying": { "list": new_text, "signature": signature },
            },
            "proton": {
                "in_use": { "list": old_text, "signature": "" },
                "trying": null,
            },
        });
        let source = serde_json::json!({
            "sha256": "09".repeat(32),
            "size": SIZE,
            "address": "https://example.invalid/larp.zip",
            "version": null,
        });
        let older = sixstar::engine::saves::Build::official("v1.3.1");
        for (older_is_whole, wanted) in [(true, Ok(older)), (false, Err(not_set_up(4096)))] {
            let fixture = Fixture::new();
            fixture.set_up("exit 0");
            fixture.write_settings(&sandbox_off_settings(&fixture));
            fs::write(
                fixture.path("home/.config/sixstar/updates.json"),
                versions.to_string(),
            )
            .expect("write the versions");
            let larps = fixture.data().join("tools/larp");
            if !older_is_whole {
                fs::remove_dir_all(larps.join("v1.3.1")).expect("remove the older larp");
            }
            let work = larps.join(".v9.9.9.work");
            fs::create_dir_all(&work).expect("the work folder");
            fs::write(work.join("download"), vec![0_u8; SIZE]).expect("the whole archive");
            fs::write(work.join("source.json"), source.to_string()).expect("its source");

            let chosen = choose(
                &fixture.folders(),
                None,
                Some(fixture.path("home")),
                |config| Lists::open_from(config, &public, old_text).expect("the test list"),
                try_sandbox,
                |_| found_report(Some((3840, 2160)), true),
                Updates::start_with_hosts,
            )
            .expect("the start");
            let started = finish_plan(true, None, chosen).map(|planned| planned.release);
            assert_eq!(started, wanted, "older whole: {older_is_whole}");
        }
    }

    /// The version before a yes keeps the chosen build: a newer Proton waiting for its download
    /// does not make the fallback plan larp's official release in place of the person's build.
    #[test]
    fn the_version_before_a_yes_keeps_the_chosen_build() {
        let fixture = Fixture::new();
        fixture.set_up("exit 0");
        let data = fixture.data();
        let proof = install_fast(&data, FAST, "fast", b"run");
        let mut settings = sandbox_off_settings(&fixture);
        settings.build = Some("fast".to_owned());
        settings.warned_sources = proof.warned_sources;
        fixture.write_settings(&settings);
        // Without the official larp, only the chosen build makes the old version whole.
        fs::remove_dir_all(data.join("tools/larp")).expect("remove the official larp");
        let (public, old_text, updates) = waiting_for_proton(&fixture, &serde_json::json!([]));
        let card = card("A graphics card", Maker::Amd, 16_384);
        let older = Files::for_start_before(&updates, Some(&card), &settings, &data)
            .expect("a version before")
            .expect("its files");
        assert_eq!(
            older.build.as_ref().map(|build| build.id.as_str()),
            Some("fast")
        );
        assert_eq!(setup::still_to_download(&data, &older), 0);
        drop(updates);

        // The version before is no way around a block.
        let blocked = Fixture::new();
        let (_, _, updates) = waiting_for_proton(&blocked, &serde_json::json!([drops("malware")]));
        assert_eq!(
            Files::for_start_before(&updates, Some(&card), &settings, &data),
            Some(Err(FilesError::BuildBlocked {
                name: "Fast".to_owned(),
                text: "It reads your files.".to_owned(),
            }))
        );
        drop(updates);

        let chosen = choose(
            &fixture.folders(),
            None,
            Some(fixture.path("home")),
            |config| Lists::open_from(config, &public, &old_text).expect("the test list"),
            try_sandbox,
            |_| found_report(Some((3840, 2160)), true),
            Updates::start_with_hosts,
        )
        .expect("the start");
        assert!(chosen.missing > 0, "the newer Proton is not here");
        let planned =
            finish_plan(true, None, chosen).expect("the build starts on the version before");
        assert!(planned.build, "the start uses the chosen build");
        assert_eq!(
            planned.release,
            sixstar::engine::saves::Build {
                id: Some("fast".to_owned()),
                name: "Fast".to_owned(),
                version: "v1".to_owned(),
                repository: None,
            }
        );
        let prepared = fixture.path(&format!("data/tools/.setup/makers/{FAST}/v1/bin/run.exe"));
        assert_eq!(
            planned
                .start
                .variables
                .get(OsStr::new("SIXSTAR_LARP"))
                .map(|value| value.to_string_lossy().into_owned()),
            Some(win(&prepared)),
            "{:?}",
            planned.start.variables
        );
        let saved: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(fixture.path("home/.config/sixstar/updates.json"))
                .expect("the versions file"),
        )
        .expect("a versions record");
        assert!(
            saved["proton"]["trying"].is_null() && saved["proton"]["in_use"].is_object(),
            "the yes was taken back: {saved}"
        );
    }

    /// A list with the build Fast in it and these entries in `dropped`, in use with a newer Proton
    /// that the person said yes to and that is not downloaded: the key it is opened with, its text
    /// and the update thread over it.
    fn waiting_for_proton(
        fixture: &Fixture,
        dropped: &serde_json::Value,
    ) -> (String, String, Updates) {
        let mut old_list: serde_json::Value =
            serde_json::from_str(fixture::BUILT_IN).expect("the built-in list");
        old_list["builds"] = serde_json::json!([{
            "id": "fast",
            "name": "Fast",
            "line": "A build of the test's own.",
            "repository": "https://forge.example/maker/fast",
            "executable": "bin/run.exe",
            "systems": ["linux"],
            "makers": []
        }]);
        old_list["dropped"] = dropped.clone();
        let old_text = old_list.to_string();
        let mut new_list = old_list.clone();
        new_list["serial"] = serde_json::json!(11);
        let proton_size = new_list["proton"]["files"][0]["size"]
            .as_u64()
            .expect("a proton size")
            + 1;
        new_list["proton"]["files"][0]["size"] = serde_json::json!(proton_size);
        new_list["proton"]["files"][0]["sha256"] = serde_json::json!("09".repeat(32));
        let new_text = new_list.to_string();
        let (public, signature) = signed_list(&new_text);
        let config = fixture.path("home/.config/sixstar");
        let versions = serde_json::json!({
            "checked_at": null,
            "larp": { "in_use": { "list": old_text, "signature": "" }, "trying": null },
            "proton": {
                "in_use": { "list": old_text, "signature": "" },
                "trying": { "list": new_text, "signature": signature },
            },
        });
        fs::write(config.join("updates.json"), versions.to_string()).expect("write the versions");
        let lists = Lists::open_from(&config, &public, &old_text).expect("the test list");
        let updates = Updates::start(lists, &config, Some(CardMaker::Amd), false, |_| {})
            .expect("the update thread");
        (public, old_text, updates)
    }

    pub(super) fn card(name: &str, maker: Maker, mebibytes: u64) -> Card {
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
            .2
            .iter()
            .map(|setting| format!("{}={}", setting.name(), setting.value()))
            .collect()
    }

    /// The check's report of a computer of the test's own: a 24 GB card on a display of `size`,
    /// 64 GiB of RAM and 24 threads.
    fn found_report(size: Option<(u32, u32)>, with_card: bool) -> Report {
        let card =
            with_card.then(|| card("AMD Radeon RX 7900 XTX (RADV NAVI31)", Maker::Amd, 24_576));
        Report {
            cards: card.iter().cloned().collect(),
            card,
            wayland: None,
            memory: Some(64 << 30),
            threads: Some(24),
            display: size.map(|(width, height)| Size { width, height }),
            system: SystemFacts::default(),
            problems: Vec::new(),
        }
    }

    /// A card of 24 GB on a display of `size`, checked on a computer of 64 GiB and 24 threads.
    fn found(size: Option<(u32, u32)>, with_card: bool) -> preset::Computer {
        preset::Computer::of(&found_report(size, with_card))
    }

    /// Plans a start for `fixture` as [`plan`] does, with the supplied list and check.
    pub(super) fn plan_on(
        fixture: &Fixture,
        play: bool,
        bench: Option<&Changes>,
        open: impl FnOnce(&Path) -> Lists,
        ask: impl FnOnce(&Needs) -> Report,
    ) -> Result<Planned, String> {
        let chosen = choose(
            &fixture.folders(),
            bench,
            Some(fixture.path("home")),
            open,
            try_sandbox,
            ask,
            Updates::start_with_hosts,
        )?;
        finish_plan(play, bench, chosen)
    }

    /// Plans a bench start for `fixture` with the supplied check of its computer.
    fn plan_bench(fixture: &Fixture) -> Result<Planned, String> {
        plan_on(
            fixture,
            true,
            Some(&Changes::default()),
            Lists::open,
            |_| found_report(Some((3840, 2160)), true),
        )
    }

    /// The computer the check described picks as the window does: a 24 GB card gets Very High at
    /// the display's size, 4K only on a 4K display; with no card the lightest preset counts.
    #[test]
    fn the_preset_follows_the_display_and_the_card_the_check_found() {
        let settings = Settings::default();
        let (id, _, chosen) = preset(&built_in(), &settings, &found(Some((3840, 2160)), true));
        assert_eq!(id.as_deref(), Some("very-high"));
        assert!(
            chosen
                .iter()
                .any(|set| set.name() == "LARP_RESOLUTION" && set.value() == "3840x2160"),
            "{chosen:?}"
        );
        let (id, _, chosen) = preset(&built_in(), &settings, &found(Some((1920, 1080)), true));
        assert_eq!(id.as_deref(), Some("very-high"));
        assert!(
            chosen
                .iter()
                .any(|set| set.name() == "LARP_RESOLUTION" && set.value() == "1920x1080"),
            "{chosen:?}"
        );
        let (id, _, chosen) = preset(&built_in(), &settings, &found(None, false));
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
        for refused in ["0", "05", "abc", "1_048_577", "", "default"] {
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

    /// An own preset chosen gives the start its settings alone, over the automatic pick and under
    /// the person's single changes; the list supplies none of it.
    #[test]
    fn an_own_preset_chosen_gives_its_settings_over_the_automatic_pick() {
        let mut settings = Settings::default();
        settings.profile = Profile::own("High".to_owned());
        settings
            .own_presets
            .push(sixstar::engine::state::OwnPreset::new(
                "High".to_owned(),
                std::collections::BTreeMap::from([
                    ("LARP_UPSCALER".to_owned(), "off".to_owned()),
                    ("gamma".to_owned(), "15".to_owned()),
                ]),
            ));
        settings
            .profile_switches
            .insert("gamma".to_owned(), "20".to_owned());
        let gpu = card("NVIDIA GeForce RTX 3070", Maker::Nvidia, 8_192);
        let (id, _, chosen) = preset(&with_presets(), &settings, &computer(Some(&gpu)));
        assert_eq!(id.as_deref(), Some("High"));
        assert_eq!(
            chosen
                .iter()
                .map(|setting| format!("{}={}", setting.name(), setting.value()))
                .collect::<Vec<_>>(),
            ["LARP_UPSCALER=off", "gamma=20"]
        );
        settings.profile_switches.clear();
        let (id, _, chosen) = preset(&with_presets(), &settings, &computer(Some(&gpu)));
        assert_eq!(id.as_deref(), Some("High"));
        assert_eq!(
            chosen
                .iter()
                .map(|setting| format!("{}={}", setting.name(), setting.value()))
                .collect::<Vec<_>>(),
            ["LARP_UPSCALER=off", "gamma=15"]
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

    pub(super) fn report(problems: Vec<Problem>) -> Report {
        Report {
            cards: Vec::new(),
            card: None,
            wayland: None,
            memory: None,
            threads: None,
            display: None,
            system: SystemFacts::default(),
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

    /// Inside a Flatpak sandbox the start is refused with its sentence, naming Flatpak Steam for
    /// Steam's app, whether the sandbox is on or off, and the bubblewrap trial says nothing.
    #[test]
    fn play_inside_flatpak_is_refused_with_its_sentence() {
        let mut settings = Settings::default();
        for (steam, said) in [
            (
                true,
                "the game cannot start here: run sixstar outside Flatpak Steam’s sandbox",
            ),
            (
                false,
                "the game cannot start here: run sixstar outside the Flatpak sandbox",
            ),
        ] {
            for off in [false, true] {
                settings.sandbox_off = off;
                let refused = checked(
                    &settings,
                    Path::new("/data"),
                    || Sandbox::NamespacesForbidden {
                        message: "No permissions to create a new namespace".to_owned(),
                    },
                    |_| report(vec![Problem::FlatpakSandbox { steam }]),
                );
                assert_eq!(refused.err().as_deref(), Some(said), "{steam} {off}");
            }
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
                asked = Some((
                    needs.sandbox.clone(),
                    needs.hdr,
                    needs.data_folder.clone(),
                    needs.nvidia_shader_cache.clone(),
                ));
                report(vec![Problem::HdrOnNvidia])
            },
        )
        .expect("advice alone lets the game start");
        assert_eq!(passed.problems, [Problem::HdrOnNvidia]);
        assert_eq!(
            asked,
            Some((
                Sandbox::Off,
                true,
                PathBuf::from("/data"),
                PathBuf::from("/data/game/cache/gl-shader-cache")
            ))
        );
    }

    /// A chosen build's start uses its own shader cache folder, and `--play`'s check is given
    /// that folder.
    #[test]
    fn play_with_a_chosen_build_checks_that_builds_shader_cache() {
        let mut settings = Settings::default();
        settings.build = Some("fast".to_owned());
        settings.sandbox_off = true;
        let mut asked = None;
        checked(
            &settings,
            Path::new("/data"),
            || panic!("the sandbox was tried"),
            |needs| {
                asked = Some(needs.nvidia_shader_cache.clone());
                report(Vec::new())
            },
        )
        .expect("no problem lets the game start");
        assert_eq!(
            asked,
            Some(PathBuf::from(
                "/data/game/cache/build-66617374/gl-shader-cache"
            ))
        );
    }

    #[test]
    fn ending_says_why_the_launcher_stopped_the_game_itself() {
        let stopped = |breach| Outcome {
            ending: Ending {
                verdict: Verdict::Stopped,
                last_lines: Vec::new(),
            },
            ran: None,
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
                "the game was stopped: /dev/input/event20 has the device number of a controller \
                 it was given and is not known to be only a controller; its log is \
                 /data/logs/sixstar-run-000001.log",
                "the game was stopped: its controllers could no longer be watched; its log is \
                 /data/logs/sixstar-run-000001.log",
                "the game was stopped; its log is /data/logs/sixstar-run-000001.log",
            ]
        );
    }

    /// The benchmark's planning accepts the default data folder and a chosen folder normal play
    /// recorded, one used before a switch back, with the supplied check: the planned start is for
    /// the reported card and display, the chosen folder is claimed and prepares its log, and the
    /// settings file stays byte for byte.
    #[test]
    fn bench_planning_accepts_a_recorded_or_default_folder_with_a_supplied_check() {
        let fixture = Fixture::new();
        fixture.set_up("exit 0");
        let settings = sandbox_off_settings(&fixture);
        fixture.write_settings(&settings);
        let file = fixture.path("home/.config/sixstar/settings.json");
        let before = std::fs::read(&file).expect("read the settings file");
        let planned = plan_bench(&fixture).expect("the default folder needs no record");
        let expected = preset::Computer::of(&found_report(Some((3840, 2160)), true));
        assert_eq!(planned.computer, expected);
        assert_eq!(planned.preset.as_deref(), Some("very-high"));
        assert_eq!(planned.start.data_folder, fixture.data());
        assert!(planned.start.log.exists(), "{:?}", planned.start.log);
        assert!(fixture.data().join("instance.lock").exists());
        assert_eq!(
            std::fs::read(&file).expect("read the settings file again"),
            before
        );
        drop(planned);

        let fixture = Fixture::new();
        fixture.set_up("exit 0");
        let first = fixture.path("custom-first");
        let second = fixture.path("custom-second");
        copy_into(&fixture.data(), &first);
        copy_into(&fixture.data(), &second);
        let template = tree(&fixture.data());
        let mut settings = sandbox_off_settings(&fixture);
        settings.data_folder = Some(first.clone());
        fixture.record_used_folder(&settings);
        let mut next = Settings::load(&fixture.path("home/.config/sixstar")).settings;
        next.data_folder = Some(second);
        fixture.record_used_folder(&next);
        let mut back = Settings::load(&fixture.path("home/.config/sixstar")).settings;
        back.data_folder = Some(first.clone());
        fixture.write_settings(&back);
        let file = fixture.path("home/.config/sixstar/settings.json");
        let before = std::fs::read(&file).expect("read the settings file");
        let planned = plan_bench(&fixture).expect("a folder used before a switch back counts");
        assert_eq!(planned.computer, expected);
        assert_eq!(planned.start.data_folder, first);
        assert!(
            planned.start.log.starts_with(&first),
            "{:?}",
            planned.start.log
        );
        assert!(planned.start.log.exists(), "{:?}", planned.start.log);
        assert!(first.join("instance.lock").exists());
        assert_eq!(
            std::fs::read(&file).expect("read the settings file again"),
            before
        );
        assert_eq!(
            tree(&fixture.data()),
            template,
            "the default folder was touched"
        );
    }

    /// An unrecorded chosen folder with its files ready and a check that reports no problem is
    /// refused for lack of prior use before the check runs or anything is claimed or written
    /// there, and the settings file stays byte for byte.
    #[test]
    fn bench_planning_refuses_an_unrecorded_chosen_folder_with_a_supplied_check() {
        let fixture = Fixture::new();
        fixture.set_up("exit 0");
        let chosen = fixture.path("unrecorded");
        copy_into(&fixture.data(), &chosen);
        let mut settings = sandbox_off_settings(&fixture);
        settings.data_folder = Some(chosen.clone());
        fixture.write_settings(&settings);
        let file = fixture.path("home/.config/sixstar/settings.json");
        let before = std::fs::read(&file).expect("read the settings file");
        let before_tree = tree(&chosen);
        let mut asked = false;
        let error = plan_on(
            &fixture,
            true,
            Some(&Changes::default()),
            Lists::open,
            |_| {
                asked = true;
                found_report(Some((3840, 2160)), true)
            },
        )
        .err()
        .expect("an unrecorded chosen folder is refused");
        assert!(!asked, "the check ran before the prior-use refusal");
        assert_eq!(
            error,
            format!(
                "the data folder {} has not been used for normal play: use the folder for normal \
                 play first",
                chosen.display()
            )
        );
        assert_eq!(
            std::fs::read(&file).expect("read the settings file again"),
            before
        );
        assert_eq!(tree(&chosen), before_tree);
    }

    /// A chosen folder normal play recorded, once it is gone, keeps the missing-drive refusal in
    /// planning with a supplied check, and the settings file stays as it was.
    #[test]
    fn bench_planning_keeps_the_missing_drive_refusal_for_a_gone_recorded_folder() {
        let fixture = Fixture::new();
        fixture.set_up("exit 0");
        let chosen = fixture.path("recorded-gone");
        copy_into(&fixture.data(), &chosen);
        let mut settings = sandbox_off_settings(&fixture);
        settings.data_folder = Some(chosen.clone());
        fixture.record_used_folder(&settings);
        std::fs::remove_dir_all(&chosen).expect("take the folder away");
        let file = fixture.path("home/.config/sixstar/settings.json");
        let before = std::fs::read(&file).expect("read the settings file");
        let error = plan_bench(&fixture)
            .err()
            .expect("a recorded folder that is gone is refused");
        assert_eq!(
            error,
            format!(
                "cannot use the data folder {}: the data folder used before is empty or gone: \
                 its drive may not be there",
                chosen.display()
            )
        );
        assert_eq!(
            std::fs::read(&file).expect("read the settings file again"),
            before
        );
        assert!(!chosen.exists(), "the data folder was made anew");
    }

    const FAST: &str = "0270732ba77ca4a202e5daac5bd19ea4ae7449cf14b1b4b311094939890f0e8d";
    const SECOND: &str = "bad0fcae07199e1ffe922a94e84bd0ff84ff97753488a7b3572ffbafd1115786";

    fn install_fast(data: &Path, key: &str, repository: &str, payload: &[u8]) -> Settings {
        let folder = data.join(format!("tools/maker-{key}"));
        fs::create_dir_all(folder.join("v1/files/bin")).expect("the build's files");
        fs::write(folder.join("v1/files/bin/run.exe"), payload).expect("the executable");
        fs::write(
            folder.join("v1/record.json"),
            r#"{"sha256":"0000000000000000000000000000000000000000000000000000000000000000","kind":"Zip","entries":[]}"#,
        )
        .expect("the version's record");
        let source = serde_json::json!({
            "id": "fast", "repository": format!("https://forge.example/maker/{repository}"),
            "executable": "bin/run.exe", "tag_prefix": null, "archive_name": null, "archive_parts": null,
        });
        fs::write(
            folder.join(".installed.json"),
            serde_json::json!({
                "version":"v1", "published":100, "fraction":"", "source":source,
                "alternate":false, "sha256":"0".repeat(64),
            })
            .to_string(),
        )
        .expect("the installed record");
        serde_json::from_value(
            serde_json::json!({"build":"fast", "warned_sources":{"fast":source}}),
        )
        .expect("the settings of the confirmed source")
    }

    fn with_fast(config: &Path) -> Lists {
        with_source(config, "fast", "linux", &[])
    }

    fn with_source(config: &Path, repo: &str, system: &str, makers: &[&str]) -> Lists {
        let mut list: serde_json::Value =
            serde_json::from_str(fixture::BUILT_IN).expect("the built-in list");
        list["builds"] = serde_json::json!([{
            "id": "fast",
            "name": "Fast",
            "line": "A build of the test's own.",
            "repository": format!("https://forge.example/maker/{repo}"),
            "executable": "bin/run.exe",
            "systems": [system],
            "makers": makers,
        }]);
        let lists = Lists::open(config);
        Lists::open_from(config, lists.trusted_key(), &list.to_string()).expect("the test's list")
    }

    fn command_on(
        fixture: &Fixture,
        play: bool,
        open: fn(&Path) -> Lists,
        launch: impl FnOnce(&Planned) -> Result<u8, String>,
    ) -> (ExitCode, String, String) {
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let code = command(
            play,
            |playing, bench| {
                plan_on(fixture, playing, bench, open, |_| {
                    found_report(Some((3840, 2160)), true)
                })
            },
            launch,
            &mut stdout,
            &mut stderr,
        );
        (
            code,
            String::from_utf8(stdout).expect("UTF-8 on stdout"),
            String::from_utf8(stderr).expect("UTF-8 on stderr"),
        )
    }

    #[test]
    fn both_commands_refuse_the_saved_build_before_preparing_any_game() {
        for play in [false, true] {
            let fixture = Fixture::new();
            fixture.set_up("exit 1");
            let mut settings = sandbox_off_settings(&fixture);
            settings.build = Some("fast".to_owned());
            fixture.write_settings(&settings);
            let refused_as = |open: fn(&Path) -> Lists, why: &str| {
                let before = tree(&fixture.data());
                let (code, printed, said) = command_on(&fixture, play, open, |_| {
                    panic!("started a game instead of refusing: {why}")
                });
                assert_eq!(code, ExitCode::from(2), "play={play}: {said}");
                assert_eq!(printed, "");
                assert_eq!(said, format!("sixstar: {why}\n"));
                assert_eq!(tree(&fixture.data()), before);
                fixture.assert_no_start();
            };
            let refused = |open: fn(&Path) -> Lists, identity: &str| {
                refused_as(
                    open,
                    &format!("the build {identity} chosen to start is not installed"),
                );
            };
            refused(Lists::open, "fast");
            let data = fixture.data();
            let proof = install_fast(&data, FAST, "fast", b"run");
            settings.warned_builds.insert("fast".into());
            fixture.write_settings(&settings);
            refused(with_fast, "Fast");
            settings.warned_sources = proof.warned_sources;
            fixture.write_settings(&settings);
            refused_as(
                |p| with_source(p, "fast", "windows", &[]),
                "the build Fast chosen to start is made for another system",
            );
            refused_as(
                |p| with_source(p, "fast", "linux", &["intel"]),
                "the build Fast chosen to start is not for this computer's graphics card",
            );
            refused(|p| with_source(p, "second", "linux", &[]), "Fast");
            let folder = data.join(format!("tools/maker-{FAST}"));
            fs::write(
                folder.join(".installed.json"),
                r#"{"version":"v1","published":100}"#,
            )
            .unwrap();
            refused(with_fast, "Fast");
            install_fast(&data, FAST, "fast", b"run");
            fs::remove_file(folder.join("v1/files/bin/run.exe"))
                .expect("take away the listed executable");
            refused(with_fast, "Fast");
        }
    }

    #[test]
    fn both_commands_use_the_prepared_executable_of_the_saved_build() {
        const BATCH: &str = "@echo off\r\n\
            \"%SIXSTAR_LARP%\" run \"%SIXSTAR_GAME%\" --execute \
            >> \"%SIXSTAR_LOG%\" 2>&1\r\n\
            set LARP_RC=%ERRORLEVEL%\r\n\
            echo [larp exited with code %LARP_RC%] >> \"%SIXSTAR_LOG%\"\r\n\
            exit /b %LARP_RC%\r\n";
        for choice in [None, Some(FAST), Some(SECOND)] {
            for play in [false, true] {
                let fixture = Fixture::new();
                fixture.set_up("exit 1");
                let data = fixture.data();
                let first = install_fast(&data, FAST, "fast", b"one");
                let second = install_fast(&data, SECOND, "second", b"two");
                let mut settings = sandbox_off_settings(&fixture);
                let mut open: fn(&Path) -> Lists = with_fast;
                let (prepared, source) = if let Some(key) = choice {
                    settings.build = Some("fast".into());
                    settings.warned_sources = if key == SECOND {
                        open = |p| with_source(p, "second", "linux", &[]);
                        second.warned_sources
                    } else {
                        first.warned_sources
                    };
                    (
                        format!("data/tools/.setup/makers/{key}/v1/bin/run.exe"),
                        format!("data/tools/maker-{key}/v1/files/bin/run.exe"),
                    )
                } else {
                    (
                        "data/tools/.setup/larp/v1.3.1+3.4.22/bin/larp.exe".to_owned(),
                        "data/tools/larp/v1.3.1/files/bin/larp.exe".to_owned(),
                    )
                };
                fixture.write_settings(&settings);
                let program = fixture.path("data/tools/umu/1.4.4/files/umu/umu-run");
                let batch = fixture.path("data/game/sixstar-start.cmd");
                let executable = fixture.path(&prepared);
                let joined = fixture.path("data/game/joined/game.exe");
                let paths = [
                    ("SIXSTAR_LARP", win(&executable)),
                    ("SIXSTAR_GAME", win(&joined)),
                    ("SIXSTAR_LOG", win(&fixture.log())),
                    ("LARP_DATA_DIR", win(&fixture.path("data/game/data"))),
                ];
                let mut started = false;
                let (code, printed, said) = command_on(&fixture, play, open, |planned| {
                    started = true;
                    let start = &planned.start;
                    assert_eq!(start.program, program);
                    assert_eq!(start.arguments, ["cmd", "/c", "sixstar-start.cmd"]);
                    assert_eq!(start.batch, batch);
                    assert_eq!(start.batch_text, BATCH);
                    assert!(
                        start.larp_arguments.is_empty(),
                        "{:?}",
                        start.larp_arguments
                    );
                    for (name, value) in &paths {
                        assert_eq!(
                            start
                                .variables
                                .get(OsStr::new(name))
                                .map(std::ffi::OsString::as_os_str),
                            Some(OsStr::new(value)),
                            "{name}"
                        );
                    }
                    let file = |name: &str| {
                        start
                            .graphics
                            .files
                            .iter()
                            .find(|file| file.name == name)
                            .unwrap_or_else(|| panic!("{name} planned"))
                    };
                    let settings_file = file("settings.ini");
                    assert!(
                        settings_file
                            .values
                            .iter()
                            .any(|(key, value)| key == "resolution" && value == "3840x2160"),
                        "{:?}",
                        settings_file.values
                    );
                    let menu_file = file("menu_style.ini");
                    assert!(
                        menu_file
                            .values
                            .iter()
                            .any(|(key, value)| key == "console" && value == "series-x"),
                        "{:?}",
                        menu_file.values
                    );
                    Ok(0)
                });
                assert_eq!(code, ExitCode::SUCCESS, "{prepared}, play={play}: {said}");
                assert_eq!(said, "");
                assert_eq!(started, play);
                assert_eq!(
                    fs::read_link(&joined).unwrap(),
                    fixture.path("disk/Game Folder/game.exe")
                );
                assert_eq!(fs::read_link(&executable).unwrap(), fixture.path(&source));
                if let Some(key) = choice {
                    let expected = if key == SECOND { b"two" } else { b"one" };
                    assert_eq!(fs::read(&executable).unwrap(), expected);
                }
                assert_eq!(
                    fs::read_link(executable.with_file_name("SDL3.dll")).unwrap(),
                    fixture.path("data/tools/sdl3/3.4.22/files/SDL3.dll")
                );
                if play {
                    assert_eq!(printed, "");
                } else {
                    assert!(printed.starts_with(&format!(
                        "program: {}\narguments: cmd /c sixstar-start.cmd\nvariables:\n",
                        program.display()
                    )));
                    for (name, value) in paths {
                        let prefix = format!("  {name}=");
                        let values: Vec<_> = printed
                            .lines()
                            .filter_map(|line| line.strip_prefix(&prefix))
                            .collect();
                        assert_eq!(values, [value], "{name}");
                    }
                    let lines = BATCH.lines().collect::<Vec<_>>().join("\n  ");
                    assert!(
                        printed.contains(&format!(
                            "batch file {}:\n  {lines}\nlog: {}\nsandbox: off\ngraphics files:\n",
                            batch.display(),
                            fixture.log().display()
                        )),
                        "{printed}"
                    );
                    let settings_line = printed
                        .lines()
                        .find(|line| line.starts_with("  settings.ini: "))
                        .expect("the settings file line");
                    assert!(
                        settings_line.contains("resolution = 3840x2160"),
                        "{settings_line}"
                    );
                    let menu_line = printed
                        .lines()
                        .find(|line| line.starts_with("  menu_style.ini: "))
                        .expect("the menu file line");
                    assert!(menu_line.contains("console = series-x"), "{menu_line}");
                }
            }
        }
    }

    const OWN_LINK: &str = "https://forge.example/maker/larp";
    const OWN_ID: &str = "larp-64be97e313cbac9005a9b7054a6db4b1";
    const OWN_KEY: &str = "64be97e313cbac9005a9b7054a6db4b1cd7841bf6f91ebcb94a5dd8dd5f538ce";

    /// An own build installed under its maker's folder, with its yes and its program, as the
    /// window's install leaves it.
    fn install_own_build(fixture: &Fixture) -> Settings {
        let folder = fixture.path(&format!("data/tools/maker-{OWN_KEY}"));
        fs::create_dir_all(folder.join("v2.0.0/files/bin")).expect("the build's files");
        fs::write(folder.join("v2.0.0/files/bin/larp.exe"), b"MZ").expect("the executable");
        fs::write(
            folder.join("v2.0.0/record.json"),
            serde_json::to_vec(&serde_json::json!({
                "sha256": "0".repeat(64),
                "kind": "Zip",
                "entries": [[std::ffi::OsString::from("bin/larp.exe"), {
                    "File": {
                        "size": 2,
                        "sha256": "9b8db510ef42b8ed54a3712636fda55a4f8cfcd5493e20b74ab00cd4f3979f2d",
                        "executable": false,
                    }
                }]],
            }))
            .expect("the version's record"),
        )
        .expect("the version's record");
        fs::write(
            folder.join(".installed.json"),
            serde_json::json!({
                "version": "v2.0.0",
                "published": 100,
                "fraction": "",
                "source": {
                    "id": "larp",
                    "repository": OWN_LINK,
                    "executable": "bin/larp.exe",
                    "tag_prefix": null,
                    "archive_name": null,
                    "archive_parts": null,
                },
                "alternate": false,
                "sha256": "0".repeat(64),
                "program": "bin/larp.exe",
                "file": "larp.zip",
            })
            .to_string(),
        )
        .expect("the installed record");
        let mut settings = sandbox_off_settings(fixture);
        settings.own_builds.add(OWN_LINK, true);
        settings.own_builds.set_rule(OWN_ID, builds::FileRule::Larp);
        settings.own_builds.set_program(OWN_ID, "bin/larp.exe");
        settings.build = Some(OWN_ID.to_owned());
        settings
    }

    /// `--play`, `print-start` and `bench` name the same own-built program, and each refuses to
    /// start when the played own build lacks its yes, its program or a file, naming it.
    #[test]
    fn the_commands_name_the_own_builds_program_and_refuse_without_its_yes_program_or_file() {
        let check = || found_report(Some((3840, 2160)), true);
        // With its yes, its program and its files whole, --play, print-start and bench each name
        // its prepared program.
        for (play, bench, what) in [
            (true, None, "--play"),
            (false, None, "print-start"),
            (true, Some(&Changes::default()), "bench"),
        ] {
            let fixture = Fixture::new();
            fixture.set_up("exit 0");
            let settings = install_own_build(&fixture);
            fixture.write_settings(&settings);
            let relaid = Settings::load(&fixture.folders().config).settings;
            let entry = relaid
                .own_builds
                .find_id(OWN_ID)
                .unwrap_or_else(|| panic!("{what}: no entry among {:?}", relaid.own_builds));
            assert!(entry.confirmed, "{what}");
            assert_eq!(entry.program.as_deref(), Some("bin/larp.exe"), "{what}");
            assert_eq!(entry.file_rule, Some(builds::FileRule::Larp), "{what}");
            let own_build = entry.build().expect("the entry builds");
            assert_eq!(own_build.id, OWN_ID, "{what}");
            assert_eq!(
                builds::installed(&fixture.data(), &own_build).map(|found| found.version),
                Some("v2.0.0".to_owned()),
                "{what}"
            );
            let own_program = fixture.path(&format!(
                "data/tools/.setup/makers/{OWN_KEY}/v2.0.0/bin/larp.exe"
            ));
            let expected = win(&own_program);
            let planned = plan_on(&fixture, play, bench, Lists::open, |_| check())
                .unwrap_or_else(|error| panic!("{what}: {error}"));
            assert_eq!(
                planned
                    .start
                    .variables
                    .get(OsStr::new("SIXSTAR_LARP"))
                    .map(std::ffi::OsString::as_os_str),
                Some(OsStr::new(&expected)),
                "{what}"
            );
            assert_eq!(planned.release.name, "larp", "{what}");
            assert_eq!(planned.release.version, "v2.0.0", "{what}");
        }

        // Without the yes, without the program, or with a file missing, all three refuse before
        // preparing anything and name the build and what is missing.
        let fixture = Fixture::new();
        fixture.set_up("exit 0");
        let settings = install_own_build(&fixture);
        let no_yes = {
            let mut without = settings.clone();
            without.own_builds = builds::OwnBuilds::default();
            without.own_builds.add(OWN_LINK, false);
            without.own_builds.set_program(OWN_ID, "bin/larp.exe");
            (
                "not confirmed",
                without,
                "larp (forge.example/maker) isn't confirmed yet. Confirm it on Builds.",
            )
        };
        let no_program = {
            let mut without = settings.clone();
            without.own_builds = builds::OwnBuilds::default();
            without.own_builds.add(OWN_LINK, true);
            (
                "no program",
                without,
                "the build larp (forge.example/maker) chosen to start is not installed",
            )
        };
        let missing =
            "the build larp (forge.example/maker) has files missing or changed; install it again";
        let check_each = |fixture: &Fixture, what: &str, sentence: &str| {
            let before = tree(&fixture.data());
            for (play, bench, name) in [
                (true, None, "--play"),
                (false, None, "print-start"),
                (true, Some(&Changes::default()), "bench"),
            ] {
                let said = plan_on(fixture, play, bench, Lists::open, |_| check())
                    .err()
                    .unwrap_or_else(|| panic!("{what}: {name} planned a start"));
                assert_eq!(said, sentence, "{what}: {name}");
                assert_eq!(tree(&fixture.data()), before, "{what}: {name}");
            }
        };
        fixture.write_settings(&no_yes.1);
        check_each(&fixture, no_yes.0, no_yes.2);
        fixture.write_settings(&no_program.1);
        check_each(&fixture, no_program.0, no_program.2);
        fixture.write_settings(&settings);
        fs::remove_file(fixture.path(&format!(
            "data/tools/maker-{OWN_KEY}/v2.0.0/files/bin/larp.exe"
        )))
        .expect("take the program away");
        check_each(&fixture, "missing file", missing);
    }

    /// The program's list with these entries in `dropped`, naming the build Fast or none.
    fn with_dropped(config: &Path, listed: bool, dropped: &serde_json::Value) -> Lists {
        let mut list: serde_json::Value =
            serde_json::from_str(fixture::BUILT_IN).expect("the built-in list");
        list["builds"] = serde_json::json!([]);
        if listed {
            list["builds"] = serde_json::json!([{
                "id": "fast", "name": "Fast", "line": "A build of the test's own.",
                "repository": "https://forge.example/maker/fast", "executable": "bin/run.exe",
                "systems": ["linux"],
            }]);
        }
        list["dropped"] = dropped.clone();
        let lists = Lists::open(config);
        Lists::open_from(config, lists.trusted_key(), &list.to_string()).expect("the test's list")
    }

    /// What `--play`, `print-start` and `bench` each plan under that list: larp's program and the
    /// name its backups get, or why they refuse, which leaves the data folder as it was.
    fn each_command(
        fixture: &Fixture,
        listed: bool,
        dropped: &serde_json::Value,
    ) -> [Result<(String, String), String>; 3] {
        let bench = Changes::default();
        [(true, None), (false, None), (true, Some(&bench))].map(|(play, bench)| {
            let before = tree(&fixture.data());
            let open = |config: &Path| with_dropped(config, listed, dropped);
            let check = |_: &Needs| found_report(Some((3840, 2160)), true);
            match plan_on(fixture, play, bench, open, check) {
                Ok(planned) => {
                    let program = planned.start.variables.get(OsStr::new("SIXSTAR_LARP"));
                    let program = program.expect("larp's program").to_string_lossy();
                    Ok((program.into_owned(), planned.release.name.clone()))
                }
                Err(refused) => {
                    let after = tree(&fixture.data());
                    assert!(after == before, "{refused}: something changed");
                    Err(refused)
                }
            }
        })
    }

    /// Fast 'v1' installed under the name Quick, chosen and confirmed.
    fn quick_installed(fixture: &Fixture) -> Settings {
        let proof = install_fast(&fixture.data(), FAST, "fast", b"run");
        let record = fixture.path(&format!("data/tools/maker-{FAST}/.installed.json"));
        let text = fs::read_to_string(&record).expect("the record");
        let mut value: serde_json::Value = serde_json::from_str(&text).expect("its JSON");
        value["name"] = "Quick".into();
        fs::write(&record, value.to_string()).expect("write the record");
        let mut settings = sandbox_off_settings(fixture);
        settings.build = Some("fast".to_owned());
        settings.warned_sources = proof.warned_sources;
        settings
    }

    fn drops(reason: &str) -> serde_json::Value {
        serde_json::json!({
            "kind": "build", "id": "fast", "repository": "https://forge.example/maker/fast",
            "reason": reason, "text": "It reads your files.",
        })
    }

    /// What a start of the build `name` says that [`drops`] calls malware.
    fn blocked(name: &str) -> String {
        let refused = FilesError::BuildBlocked {
            name: name.to_owned(),
            text: "It reads your files.".to_owned(),
        };
        refused.to_string()
    }

    #[test]
    fn a_build_that_left_the_list_goes_on_playing_by_every_command() {
        let fixture = Fixture::new();
        fixture.set_up("exit 0");
        let mut settings = quick_installed(&fixture);
        // The settings can have lost the yes; the installation is there all the same.
        settings.warned_sources.clear();
        fixture.write_settings(&settings);
        let program =
            win(&fixture.path(&format!("data/tools/.setup/makers/{FAST}/v1/bin/run.exe")));
        let mut other_version = drops("malware");
        other_version["versions"] = serde_json::json!(["v2"]);
        let mut other_build = drops("malware");
        other_build["id"] = "wide".into();
        other_build["repository"] = "https://forge.example/maker/wide".into();
        for dropped in [
            serde_json::json!([]),
            serde_json::json!([drops("discontinued")]),
            serde_json::json!([other_version, other_build]),
        ] {
            let started = Ok((program.clone(), "Quick".to_owned()));
            assert_eq!(
                each_command(&fixture, false, &dropped),
                [started.clone(), started.clone(), started],
                "{dropped}"
            );
        }
    }

    #[test]
    fn what_the_list_calls_malware_is_started_by_no_command() {
        let fixture = Fixture::new();
        fixture.set_up("exit 0");
        let mut settings = quick_installed(&fixture);
        settings.lists_off = true;
        settings.tried_sources.clone_from(&settings.warned_sources);
        settings
            .broken_builds
            .insert("fast".to_owned(), ["v1".to_owned()].into());
        fixture.write_settings(&settings);
        let mut this_version = drops("malware");
        this_version["versions"] = serde_json::json!(["v1"]);
        let mut same_repository = drops("malware");
        same_repository["id"] = "wide".into();
        for (listed, name, entry) in [
            (false, "Quick", drops("malware")),
            (true, "Fast", this_version),
            (true, "Fast", same_repository),
        ] {
            let refused = Err(blocked(name));
            assert_eq!(
                each_command(&fixture, listed, &serde_json::json!([entry])),
                [refused.clone(), refused.clone(), refused],
                "{entry}"
            );
        }

        // A build added by its link is blocked by its repository.
        let fixture = Fixture::new();
        fixture.set_up("exit 0");
        fixture.write_settings(&install_own_build(&fixture));
        let mut own = drops("malware");
        own["repository"] = format!("{OWN_LINK}.git").into();
        let refused = Err(blocked("larp (forge.example/maker)"));
        assert_eq!(
            each_command(&fixture, false, &serde_json::json!([own])),
            [refused.clone(), refused.clone(), refused]
        );
    }

    #[test]
    fn a_broken_version_starts_by_every_command_only_after_the_yes_to_it() {
        let fixture = Fixture::new();
        fixture.set_up("exit 0");
        let mut settings = quick_installed(&fixture);
        let dropped = serde_json::json!([drops("broken")]);
        for (versions, starts) in [
            (&[][..], false),
            (&["v0"][..], false),
            (&["v0", "v1"][..], true),
        ] {
            let agreed = versions.iter().map(ToString::to_string).collect();
            settings.broken_builds.insert("fast".to_owned(), agreed);
            fixture.write_settings(&settings);
            for (listed, planned) in [
                (true, each_command(&fixture, true, &dropped)),
                (false, each_command(&fixture, false, &dropped)),
            ] {
                for planned in planned {
                    match planned {
                        Ok(_) => assert!(starts, "{versions:?} {listed}"),
                        Err(refused) => {
                            assert!(!starts, "{versions:?} {listed}: {refused}");
                            let where_to = "press Play in SixStar's window";
                            assert!(refused.contains(where_to), "{refused}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_mod_the_list_calls_malware_is_loaded_by_no_start_even_when_its_file_is_gone() {
        for (gone, build) in [(false, false), (true, false), (false, true)] {
            let fixture = Fixture::new();
            fixture.set_up("exit 0");
            let mut settings = quick_installed(&fixture);
            if !build {
                settings.build = None;
            }
            fixture.write_settings(&settings);
            let mut state = State::open(fixture.folders()).expect("the folders");
            let data = state.judge().expect("the data folder");
            for name in ["beam.asi", "lamp.asi"] {
                let source = fixture.path(name);
                fs::write(&source, name).expect("write a mod");
                let chosen = mods::inspect(&source).expect("a mod");
                chosen
                    .import(&data, &Cancel::default())
                    .expect("add the mod");
            }
            drop((data, state));
            // The first of them came from the list.
            let index = fixture.path("data/tools/.mods/current/installed.json");
            let read = || -> serde_json::Value {
                serde_json::from_slice(&fs::read(&index).expect("the records")).expect("JSON")
            };
            let mut records = read();
            records["installed"][0]["origin"] = serde_json::json!({
                "Listed": { "id": "beam", "package": "00".repeat(32) },
            });
            fs::write(&index, records.to_string()).expect("write the records");
            let slot = records["installed"][0]["slot"]
                .as_str()
                .expect("its folder");
            let package = fixture.path(&format!("data/tools/.mods/{slot}/beam.asi"));
            let loads = |name: &str| fs::read(fixture.path(&format!("data/game/mods/{name}"))).ok();

            let mut entry = serde_json::json!({
                "kind": "mod", "id": "beam", "reason": "broken", "text": "It reads your files.",
            });
            let started = each_command(&fixture, false, &serde_json::json!([entry]));
            assert!(started.iter().all(Result::is_ok), "{started:?}");
            assert_eq!(loads("beam.asi").as_deref(), Some(&b"beam.asi"[..]));

            if gone {
                fs::remove_file(&package).expect("take the mod's file away");
            }
            entry["reason"] = "malware".into();
            if !gone {
                // `print-start` starts nothing and leaves its switch alone; `bench` starts the game.
                let dropped = serde_json::json!([entry]);
                let plan = |play: bool, bench: Option<&Changes>| {
                    let open = |config: &Path| with_dropped(config, false, &dropped);
                    let check = |_: &Needs| found_report(Some((3840, 2160)), true);
                    plan_on(&fixture, play, bench, open, check).map(drop)
                };
                let before = read();
                assert_eq!(plan(false, None), Ok(()));
                assert_eq!(read(), before, "print-start changed a mod");
                assert_eq!(plan(true, Some(&Changes::default())), Ok(()));
                assert_eq!(loads("beam.asi"), None, "bench loads it");
            }
            let started = each_command(&fixture, false, &serde_json::json!([entry]));
            assert!(started.iter().all(Result::is_ok), "{gone}: {started:?}");
            assert_eq!(loads("beam.asi"), None, "gone {gone}");
            assert_eq!(loads("lamp.asi").as_deref(), Some(&b"lamp.asi"[..]));
            let records = read();
            let on = |at: usize| records["installed"][at]["enabled"].as_bool();
            assert_eq!((on(0), on(1)), (Some(false), Some(true)), "gone {gone}");
            assert_eq!(package.exists(), !gone, "the installed file stays");
        }
    }

    /// The person's larp addresses come before the list's for larp's official release alone: a
    /// chosen build stays the one its own source gave, needs its own confirmation all the same,
    /// and leaves larp's release out of what is still to download.
    #[test]
    fn the_persons_larp_addresses_reach_the_official_release_and_no_chosen_build() {
        let folder = tempfile::tempdir().expect("a test folder");
        let config = folder.path().join("config");
        let data = folder.path().join("data");
        let proof = install_fast(&data, FAST, "fast", b"run");
        let updates = Updates::start(with_fast(&config), &config, None, false, |_| {})
            .expect("the update thread");
        let card = card("A card", Maker::Nvidia, 16_000);
        let files = |settings: &Settings| chosen_files(&updates, Some(&card), settings, &data);

        let listed = files(&Settings::default()).expect("larp's files");
        let mut settings = Settings::default();
        for address in PERSONAL_LARP {
            settings
                .sources
                .add_address(SourcePart::Larp, address)
                .expect("a larp address");
        }
        let official = files(&settings).expect("larp's files from the person's addresses");
        let (personal, rest) = official.larp.addresses.split_at(PERSONAL_LARP.len());
        assert_eq!(personal, PERSONAL_LARP);
        assert_eq!(rest, listed.larp.addresses);

        settings.build = Some("fast".to_owned());
        assert_eq!(
            files(&settings),
            Err(builds::StartError::Files(FilesError::BuildNotInstalled {
                id: "fast".to_owned(),
                name: Some("Fast".to_owned()),
            }))
        );
        settings.warned_sources = proof.warned_sources;
        let chosen = files(&settings).expect("Fast in larp's place");
        settings.sources.clear();
        let without = files(&settings).expect("Fast without the person's addresses");
        assert!(chosen.build.is_some());
        assert_eq!(chosen.build, without.build);
        assert_eq!(
            setup::still_to_download(&data, &official) - setup::still_to_download(&data, &chosen),
            listed.larp.size
        );
    }

    /// The file choice does not require a graphics card. An unavailable build is refused by name.
    #[test]
    fn the_saved_build_is_chosen_by_the_start_seam_without_a_graphics_card() {
        let folder = tempfile::tempdir().expect("a test folder");
        let config = folder.path().join("config");
        let data = folder.path().join("data");
        let proof = install_fast(&data, FAST, "fast", b"run");
        let updates = Updates::start(with_fast(&config), &config, None, false, |_| {})
            .expect("the update thread");
        let card = card("A card", Maker::Nvidia, 16_000);
        let mut settings = Settings::default();
        let official = chosen_files(&updates, Some(&card), &settings, &data).expect("larp's files");
        assert_eq!(official.build, None);
        settings.build = Some("fast".to_owned());
        settings.warned_sources = proof.warned_sources;
        let chosen =
            chosen_files(&updates, Some(&card), &settings, &data).expect("Fast in larp's place");
        assert_eq!(
            chosen.build,
            Some(sixstar::engine::builds::Installed {
                source: FAST.parse().unwrap(),
                sha256: [0; 32].into(),
                fraction: String::new(),
                id: "fast".to_owned(),
                version: "v1".to_owned(),
                published: 100,
                root: data.join(format!("tools/maker-{FAST}/v1/files")),
                executable: PathBuf::from("bin/run.exe"),
                damaged: false,
                rules: sixstar::engine::list::Rules::default(),
                direct3d: None,
                engine: sixstar::engine::list::Engine::Larp,
            })
        );
        // No card, and so no graphics card: the saved build is still the one chosen.
        let chosen = chosen_files(&updates, None, &settings, &data).expect("Fast without a card");
        assert_eq!(
            chosen.build.as_ref().map(|build| build.id.as_str()),
            Some("fast")
        );
        settings.build = Some("gone".to_owned());
        assert_eq!(
            chosen_files(&updates, None, &settings, &data).map(|files| files.build),
            Err(builds::StartError::Files(
                sixstar::engine::setup::FilesError::BuildNotInstalled {
                    id: "gone".to_owned(),
                    name: None,
                }
            ))
        );
        settings.build = Some("fast".to_owned());
        std::fs::remove_dir_all(data.join(format!("tools/maker-{FAST}")))
            .expect("remove Fast's files");
        assert_eq!(
            chosen_files(&updates, None, &settings, &data).map(|files| files.build),
            Err(builds::StartError::Files(
                sixstar::engine::setup::FilesError::BuildNotInstalled {
                    id: "fast".to_owned(),
                    name: Some("Fast".to_owned()),
                }
            ))
        );
    }

    /// G-keep: a game's change to `gamma` and `frame_rate` is left alone by a second start through
    /// `--play`; Keep returns the person's changes to save and asks nothing after they are saved;
    /// Restore writes SixStar's values back; an unchanged run finds nothing to ask. The command runs
    /// with a computer of the test's own, so the test needs no graphics card of the host.
    #[test]
    fn g_keep_a_games_changes_survive_play_and_keep_and_restore_settle_them() {
        use sixstar::engine::list::Overrides;
        use sixstar::engine::list::Setting;
        use sixstar::engine::preset::{Card as PresetCard, Computer, Launch};

        const CHANGING: &str = "printf 'gamma = 10\\nframe_rate = 60\\n' >> data/00000000/settings.ini; \
                                 echo '[larp exited with code 0]'";
        let fixture = Fixture::new();
        fixture.set_up(CHANGING);
        let mut settings = sandbox_off_settings(&fixture);
        settings.profile = Profile::named("balanced".to_owned());
        fixture.write_settings(&settings);
        let planned = plan_on(&fixture, true, None, Lists::open, |_| {
            found_report(Some((3840, 2160)), true)
        })
        .expect("the first start");
        assert_eq!(play_to_end(&planned), Ok(0));
        drop(planned);
        let settings_file = fixture.path("data/game/data/00000000/settings.ini");
        let changed = fs::read_to_string(&settings_file).expect("read settings.ini");
        assert!(changed.contains("frame_rate = 30\n"), "{changed}");
        assert!(
            changed.trim_end().ends_with("gamma = 10\nframe_rate = 60"),
            "{changed}"
        );

        // A second start through --play leaves both lines alone and gives larp no variable for them.
        fixture.set_up("env | sort; echo '[larp exited with code 0]'");
        let planned = plan_on(&fixture, true, None, Lists::open, |_| {
            found_report(Some((3840, 2160)), true)
        })
        .expect("the second start");
        assert_eq!(
            planned.start.variables.get(OsStr::new("LARP_FRAME_RATE")),
            None,
            "the second start gave larp a variable for an open change"
        );
        assert_eq!(play_to_end(&planned), Ok(0));
        drop(planned);
        assert_eq!(
            fs::read_to_string(&settings_file).expect("read settings.ini"),
            changed
        );

        let lists = Lists::open(&fixture.path("home/.config/sixstar"));
        let balanced = lists
            .current()
            .presets
            .iter()
            .find(|preset| preset.id == "balanced")
            .expect("the built-in list has Balanced");
        let computer = Computer {
            card: Some(PresetCard {
                name: "a card".into(),
                maker: None,
                video_memory: None,
            }),
            ram: Some(16 << 30),
            threads: Some(8),
            display: None,
        };
        let preset = |changes: &BTreeMap<String, String>| -> Vec<Setting> {
            Launch::new(Overrides::strict(), Some(balanced), &computer, changes)
                .settings
                .into_iter()
                .map(|applied| applied.setting)
                .collect()
        };
        let before = preset(&settings.profile_switches);
        let data_folder = fixture.data();
        let saves_root = fixture.path("data/game/data");
        let target = sixstar::engine::launch::graphics::Target::new(
            &data_folder,
            &saves_root,
            0,
            &settings,
            &before,
        );
        let open = target.open_changes().expect("the open changes");
        let listed: Vec<(&str, &str, &str)> = open
            .iter()
            .map(|change| (change.name, change.sixstar.as_str(), change.file.as_str()))
            .collect();
        assert_eq!(
            listed,
            [("LARP_FRAME_RATE", "30", "60"), ("gamma", "default", "10"),]
        );
        assert_eq!(open[0].key, "frame_rate");
        assert_eq!(open[0].label, "Frame-rate cap");
        assert_eq!(open[1].key, "gamma");
        assert_eq!(open[1].label, "Gamma");

        let changes = target.keep().expect("keep");
        assert_eq!(
            changes,
            BTreeMap::from([
                ("LARP_FRAME_RATE".to_owned(), "60".to_owned()),
                ("gamma".to_owned(), "10".to_owned()),
            ])
        );
        let mut saved = settings.clone();
        saved.profile_switches.extend(changes);
        fixture.write_settings(&saved);
        let after = preset(&saved.profile_switches);
        let settled = sixstar::engine::launch::graphics::Target::new(
            &data_folder,
            &saves_root,
            0,
            &saved,
            &after,
        );
        assert_eq!(settled.open_changes().expect("open"), Vec::new());
        let planned = plan_on(&fixture, true, None, Lists::open, |_| {
            found_report(Some((3840, 2160)), true)
        })
        .expect("the third start");
        assert_eq!(play_to_end(&planned), Ok(0));
        drop(planned);
        assert_eq!(settled.open_changes().expect("open"), Vec::new());

        // Restore brings SixStar's values back over the changes and asks nothing after.
        let restoring = Fixture::new();
        restoring.set_up(CHANGING);
        let mut settings = sandbox_off_settings(&restoring);
        settings.profile = Profile::named("balanced".to_owned());
        restoring.write_settings(&settings);
        let planned = plan_on(&restoring, true, None, Lists::open, |_| {
            found_report(Some((3840, 2160)), true)
        })
        .expect("the first start of the restoring fixture");
        assert_eq!(play_to_end(&planned), Ok(0));
        drop(planned);
        let preset_before = preset(&settings.profile_switches);
        let restoring_data = restoring.data();
        let restoring_saves = restoring.path("data/game/data");
        let target = sixstar::engine::launch::graphics::Target::new(
            &restoring_data,
            &restoring_saves,
            0,
            &settings,
            &preset_before,
        );
        assert_eq!(target.open_changes().expect("open").len(), 2);
        target.restore().expect("restore");
        let restored = fs::read_to_string(restoring.path("data/game/data/00000000/settings.ini"))
            .expect("read settings.ini");
        assert!(
            restored
                .trim_end()
                .ends_with("gamma = default\nframe_rate = 30"),
            "{restored}"
        );
        assert_eq!(target.open_changes().expect("open"), Vec::new());
        restoring.set_up("env | sort; echo '[larp exited with code 0]'");
        let planned = plan_on(&restoring, true, None, Lists::open, |_| {
            found_report(Some((3840, 2160)), true)
        })
        .expect("the start after the restore");
        assert_eq!(play_to_end(&planned), Ok(0));
        drop(planned);
        assert_eq!(target.open_changes().expect("open"), Vec::new());
    }

    /// The bench refuses while the files hold changes from the game, because it would measure the
    /// wrong picture, and changes nothing. The command runs with a computer of the test's own, so
    /// the test needs no graphics card of the host.
    #[test]
    fn bench_refuses_while_the_files_hold_changes_from_the_game() {
        let fixture = Fixture::new();
        fixture.set_up("env | sort; echo '[larp exited with code 0]'");
        let mut settings = sandbox_off_settings(&fixture);
        settings.profile = Profile::named("balanced".to_owned());
        fixture.write_settings(&settings);
        let planned = plan_on(&fixture, true, None, Lists::open, |_| {
            found_report(Some((3840, 2160)), true)
        })
        .expect("the first start");
        assert_eq!(play_to_end(&planned), Ok(0));
        drop(planned);
        let settings_file = fixture.path("data/game/data/00000000/settings.ini");
        let before = fs::read_to_string(&settings_file).expect("read settings.ini");
        assert!(before.contains("frame_rate = 30\n"), "{before}");
        let changed = format!("{before}gamma = 10\n");
        fs::write(&settings_file, &changed).expect("the game's change");
        let error = plan_on(
            &fixture,
            true,
            Some(&Changes {
                sandbox_off: true,
                ..Changes::default()
            }),
            Lists::open,
            |_| found_report(Some((3840, 2160)), true),
        )
        .err()
        .expect("the bench is refused");
        assert_eq!(
            error,
            "the game's settings hold changes from the last game: keep or restore them in \
             SixStar's window first"
        );
        assert_eq!(fs::read_to_string(&settings_file).expect("read"), changed);
    }

    /// U19-b with U18: `print-start`, `--play`, `bench` and an own preset chosen in the settings give
    /// the same values by the same routes. The commands run with a computer of the test's own, so
    /// the test needs no graphics card of the host.
    #[test]
    fn print_start_play_bench_and_an_own_preset_give_the_same_routes() {
        use sixstar::engine::state::OwnPreset;

        const LOCAL_PLAY: &str =
            "env | sort\ncat sixstar-start.cmd\necho '[larp exited with code 0]'\n";
        let own = BTreeMap::from([
            ("gamma".to_owned(), "20".to_owned()),
            ("style".to_owned(), "new".to_owned()),
            ("sensitivity".to_owned(), "1.5".to_owned()),
            ("LARP_FRAME_RATE".to_owned(), "75".to_owned()),
            ("--stream-budget".to_owned(), "2400".to_owned()),
            ("profile".to_owned(), "modern".to_owned()),
        ]);
        let configure = |fixture: &Fixture| {
            let mut settings = sandbox_off_settings(fixture);
            settings.own_presets = vec![OwnPreset::new("Mine".to_owned(), own.clone())];
            settings.profile = Profile::own("Mine".to_owned());
            fixture.write_settings(&settings);
        };

        let printing = Fixture::new();
        printing.set_up(LOCAL_PLAY);
        configure(&printing);
        let (code, printed, said) = command_on(&printing, false, Lists::open, |_| {
            panic!("print-start started a game")
        });
        assert_eq!(code, ExitCode::SUCCESS, "{said}");
        assert_eq!(said, "");
        assert!(printed.contains("LARP_FRAME_RATE=75"), "{printed}");
        assert!(
            printed.contains("\"--stream-budget\" \"2400\""),
            "{printed}"
        );
        assert!(
            printed.contains("settings.ini:") && printed.contains("gamma = 20"),
            "{printed}"
        );
        assert!(
            printed.contains("menu_style.ini:") && printed.contains("style = new"),
            "{printed}"
        );
        assert!(
            printed.contains("controls.ini:") && printed.contains("sensitivity = 1.50"),
            "{printed}"
        );
        assert!(!printed.contains("profile ="), "{printed}");
        for hidden in ["gamma", "style", "sensitivity", "profile"] {
            assert!(
                !printed.contains(&format!("  {hidden}=")),
                "{hidden}: {printed}"
            );
        }
        assert!(
            !printing.path("data/logs/sixstar-history.json").exists(),
            "print-start recorded a run"
        );

        let playing = Fixture::new();
        playing.set_up(LOCAL_PLAY);
        configure(&playing);
        let planned = plan_on(&playing, true, None, Lists::open, |_| {
            found_report(Some((3840, 2160)), true)
        })
        .expect("the play start");
        for hidden in ["gamma", "style", "sensitivity", "profile"] {
            assert_eq!(
                planned.start.variables.get(OsStr::new(hidden)),
                None,
                "{hidden}"
            );
        }
        assert_eq!(play_to_end(&planned), Ok(0));
        drop(planned);
        let playing_data = playing.data_folder();
        let record =
            sixstar::engine::state::history::Record::open(&playing_data).expect("open the history");
        assert_eq!(record.runs().len(), 1);
        let recorded = record.last().expect("the run");
        assert_eq!(
            recorded.ending,
            sixstar::engine::state::history::Ending::ByItself
        );
        assert_eq!(
            recorded.preset,
            Some(sixstar::engine::state::history::PresetInfo {
                id: None,
                name: "Mine".to_owned(),
            })
        );
        let play_title = playing.path("data/game/data/00000000");
        let settings_text =
            fs::read_to_string(play_title.join("settings.ini")).expect("read settings.ini");
        assert!(settings_text.contains("gamma = 20\n"), "{settings_text}");
        assert!(!settings_text.contains("frame_rate"), "{settings_text}");
        assert_eq!(
            fs::read_to_string(play_title.join("menu_style.ini")).expect("read menu_style.ini"),
            "style = new\n"
        );
        assert_eq!(
            fs::read_to_string(play_title.join("controls.ini")).expect("read controls.ini"),
            "sensitivity = 1.50\n"
        );
        let play_log = playing.latest_log_text();
        assert_eq!(
            environment(&play_log)
                .get("LARP_FRAME_RATE")
                .map(String::as_str),
            Some("75")
        );
        assert!(
            play_log.contains("\"--stream-budget\" \"2400\""),
            "{play_log}"
        );

        // Each `--play` records its run with its build and preset; a run without larp's frames
        // stays out of the sessions, and a later opening counts it no second time.
        let listed = Fixture::new();
        listed.set_up(LOCAL_PLAY);
        for profile in ["high", "low"] {
            let mut settings = sandbox_off_settings(&listed);
            settings.profile = Profile::named(profile.to_owned());
            listed.write_settings(&settings);
            let planned = plan_on(&listed, true, None, Lists::open, |_| {
                found_report(Some((3840, 2160)), true)
            })
            .expect("a listed preset's play start");
            assert_eq!(play_to_end(&planned), Ok(0));
            drop(planned);
        }
        let lists = Lists::open(&listed.path("home/.config/sixstar"));
        let version = lists
            .current()
            .larp
            .iter()
            .find(|larp| larp.system == System::Linux)
            .map(|larp| larp.version.clone())
            .expect("a Linux larp version");
        let listed_data = listed.data_folder();
        let record =
            sixstar::engine::state::history::Record::open(&listed_data).expect("open the history");
        assert_eq!(record.runs().len(), 2);
        for (run, (id, name)) in record.runs().iter().zip([("high", "High"), ("low", "Low")]) {
            assert_eq!(run.build.name, "larp");
            assert_eq!(run.build.version, version, "the build's version");
            assert!(run.build.id.is_none());
            assert_eq!(
                run.preset,
                Some(sixstar::engine::state::history::PresetInfo {
                    id: Some(id.to_owned()),
                    name: name.to_owned(),
                })
            );
            assert_eq!(
                run.ending,
                sixstar::engine::state::history::Ending::ByItself
            );
            assert_eq!(
                (run.average, run.lowest, run.video_memory),
                (None, None, None)
            );
        }
        let total: u64 = record.runs().iter().map(|run| run.length).sum();
        assert_eq!(record.total(), total);
        assert_eq!(
            record.sessions().count(),
            0,
            "no larp frames to make a session"
        );
        let again =
            sixstar::engine::state::history::Record::open(&listed_data).expect("open again");
        assert_eq!(again.runs().len(), 2);
        assert_eq!(again.total(), total);

        let benching = Fixture::new();
        benching.set_up(LOCAL_PLAY);
        configure(&benching);
        let planned = plan_on(
            &benching,
            true,
            Some(&Changes {
                sandbox_off: true,
                ..Changes::default()
            }),
            Lists::open,
            |_| found_report(Some((3840, 2160)), true),
        )
        .expect("the bench start");
        assert!(!planned.record);
        for hidden in ["gamma", "style", "sensitivity", "profile"] {
            assert_eq!(
                planned.start.variables.get(OsStr::new(hidden)),
                None,
                "{hidden}"
            );
        }
        let (game, signals) = super::start(&planned).expect("the bench game starts");
        let outcome = watch_to_end(game);
        assert_eq!(
            outcome.ending.verdict,
            sixstar::engine::watch::Verdict::Ended
        );
        drop(signals);
        drop(planned);
        assert!(
            !benching.path("data/logs/sixstar-history.json").exists(),
            "bench recorded a run"
        );
        let bench_title = benching.path("data/game/data/00000000");
        for name in ["settings.ini", "menu_style.ini", "controls.ini"] {
            assert_eq!(
                fs::read(bench_title.join(name)).expect("read the bench's file"),
                fs::read(play_title.join(name)).expect("read the play's file"),
                "{name}"
            );
        }
        let bench_log = benching.latest_log_text();
        assert_eq!(
            environment(&bench_log)
                .get("LARP_FRAME_RATE")
                .map(String::as_str),
            Some("75")
        );
        assert!(
            bench_log.contains("\"--stream-budget\" \"2400\""),
            "{bench_log}"
        );
    }

    /// `--play` and `print-start` name a gone game folder or exe before "not set up" and
    /// before the saves, set up or not, and start nothing.
    #[test]
    fn commands_name_a_gone_game_folder_or_exe_before_saying_not_set_up() {
        for set_up in [true, false] {
            for gone in ["folder", "exe"] {
                let fixture = Fixture::new();
                if set_up {
                    fixture.set_up("exit 0");
                }
                fixture.write_settings(&sandbox_off_settings(&fixture));
                let folder = fixture.path("disk/Game Folder");
                let exe = folder.join("game.exe");
                let (path, what, aside) = if gone == "folder" {
                    (
                        folder,
                        "the game folder isn't there",
                        fixture.path("disk/Gone Folder"),
                    )
                } else {
                    (exe, "the game exe isn't there", folder.join("gone.exe"))
                };
                fs::rename(&path, &aside).expect("rename the game path away");
                let expected = format!(
                    "{what}: {}. Connect its drive or choose it again.",
                    path.display()
                );
                for play in [false, true] {
                    let folders = fixture.folders();
                    let chosen = choose(
                        &folders,
                        None,
                        Some(fixture.path("home")),
                        Lists::open,
                        try_sandbox,
                        |_| found_report(Some((3840, 2160)), true),
                        Updates::start_with_hosts,
                    )
                    .unwrap_or_else(|error| panic!("{set_up} {gone} {play}: {error}"));
                    let refused = finish_plan(play, None, chosen);
                    assert_eq!(
                        refused.err().as_deref(),
                        Some(expected.as_str()),
                        "{set_up} {gone} {play}"
                    );
                    let logs = fixture.data().join("logs");
                    assert!(
                        fs::read_dir(&logs).map_or(true, |mut entries| entries.next().is_none()),
                        "{set_up} {gone} {play}: a start began"
                    );
                }
            }
        }
    }
}
