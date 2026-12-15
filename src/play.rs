//! `sixstar --play`: starts the game without a window, as Lutris, Steam or a terminal call it, and
//! the hidden `print-start`, which prints what larp would be started with and starts nothing. Both
//! print the engine's own words; neither downloads anything. The hidden bench starts the game
//! through the same steps.

use std::env;
use std::fmt::Write as _;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;
use std::thread;

use sixstar::engine::audio::{Reach, Way};
use sixstar::engine::fetch::{self, Cancel, Package, Sha256};
use sixstar::engine::find::join::{self, Originals};
use sixstar::engine::hardware::{self, Card, Computer, Maker, Needs, Sandbox};
use sixstar::engine::host_environment;
use sixstar::engine::launch::{self, Desktop, Game, Inputs, Outcome, Signals, Start};
use sixstar::engine::list::{self, CardMaker, List, Lists, Setting, System};
use sixstar::engine::preset::{self, Launch};
use sixstar::engine::setup::{self, Event, Files, Host, Ready};
use sixstar::engine::state::{self, Folders, Profile, RunLog, Settings, State};
use sixstar::engine::watch::{self, Status, Verdict};

/// The joined folder of a start without the window, below the game's folder.
const JOINED: &str = "joined";
/// The exit code of a start that did not happen.
const REFUSED: u8 = 2;
/// The space a version takes unpacked, per byte of its download: the list names only the download.
/// Of the first list's archives umu's runtime unpacks the most, to 4.2 times its download
/// (measured 2026-12-14: 175324116 B as `tar.xz`, 732246016 B on disk).
const UNPACKED_PER_DOWNLOADED: u64 = 5;
/// The Windows SDK's cabinet that holds Microsoft's shader compiler, and the compiler in it: the
/// list names the cabinet alone.
const CABINET_SHA256: &str = "d951f1eefc051643ed28a0ba8bee804097bb9d6e7ee309d5c1be04f8272c0486";
const COMPILER_MEMBER: &str = "fil3585cb2ea5db13cc0838f8d06b5c9679";
const COMPILER_NAME: &str = "d3dcompiler_47.dll";
const COMPILER_SIZE: u64 = 4_753_904;
const COMPILER_SHA256: &str = "3e56c1a0867aa04cbca948b3664fcac5d51275865cd044a45a3fd6ce636ee914";

/// What the bench changes of the person's settings for its own start, in memory alone.
#[derive(Debug, Default)]
pub(crate) struct Changes {
    /// The id of a preset of the signed list, in place of the one the settings name.
    pub(crate) preset: Option<String>,
    pub(crate) sandbox_off: bool,
}

impl Changes {
    fn apply(&self, settings: &mut Settings) {
        if let Some(id) = &self.preset {
            settings.profile = Profile::named(id.clone());
        }
        settings.sandbox_off |= self.sandbox_off;
    }
}

/// A start made from the settings, with the claim on the folders that a launcher holds while its
/// game runs.
pub(crate) struct Planned {
    pub(crate) start: Start,
    /// The id of the preset the start was made with.
    pub(crate) preset: Option<String>,
    host: Host,
    _log: RunLog,
    _state: State,
}

pub(crate) fn play() -> ExitCode {
    finish(run(true))
}

pub(crate) fn print_start() -> ExitCode {
    finish(run(false))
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
pub(crate) fn plan(play: bool, bench: Option<&Changes>) -> Result<Planned, String> {
    let folders = Folders::from_environment().map_err(|error| error.to_string())?;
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
    // Before the claim on the folders, which a window that plays holds too.
    if play && chosen.is_absolute() && launch::is_running(&chosen).unwrap_or(false) {
        return Err("the game is already running: stop it first".to_owned());
    }
    let state = State::open(folders.clone()).map_err(|error| error.to_string())?;
    let mut settings = state.settings().clone();
    if let Some(changes) = bench {
        changes.apply(&mut settings);
    }
    let data = state.data_folder().to_owned();

    let report = hardware::check(
        &Computer::this(),
        &Needs {
            sandbox: if settings.sandbox_off {
                Sandbox::Off
            } else {
                Sandbox::Untried
            },
            data_folder: data.clone(),
            to_download: 0,
            for_shaders: 0,
        },
    );
    let blocking: Vec<String> = report
        .problems
        .iter()
        .filter(|problem| problem.blocks())
        .map(crate::tester::sentence)
        .collect();
    if !blocking.is_empty() {
        return Err(format!(
            "the game cannot start here: {}",
            blocking.join("; ")
        ));
    }

    let host = Host {
        person_home: env::home_dir().ok_or("there is no home folder")?,
        config: folders.config,
    };
    let files = files(lists.current(), &settings.proton, report.card.as_ref())?;
    let ready = ready_without_downloads(&data, &files, &host)?;
    let joined = joined(&settings, &ready)?;
    let (preset_id, preset) = preset(lists.current(), &settings, report.card.as_ref());
    let log = RunLog::create(&data).map_err(|error| error.to_string())?;
    let processors = thread::available_parallelism().map_or(4, usize::from);
    let start = launch::plan(&Inputs {
        settings: &settings,
        card: report.card.as_ref(),
        preset: &preset,
        ready: &ready,
        game: &joined,
        data_folder: &data,
        log: log.path(),
        wayland: report.wayland.as_deref(),
        processors,
    })
    .map_err(|error| error.to_string())?;
    Ok(Planned {
        start,
        preset: preset_id,
        host,
        _log: log,
        _state: state,
    })
}

/// Starts the game as planned, and stops it on SIGTERM and Ctrl+C.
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
    let game = launch::start(start, &desktop, |reach| say(reached(reach)))
        .map_err(|error| error.to_string())?;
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

/// The files of the signed list in `setup`'s terms, with the Proton the person chose.
///
/// umu's runtime is umu's second file. Of Microsoft's cabinet the shader compiler is taken out, which
/// is checked on its own.
fn files(list: &List, proton: &state::Proton, card: Option<&Card>) -> Result<Files, String> {
    let larp = larp_for(&list.larp, card)?;
    let [umu, runtime, ..] = list.umu.files.as_slice() else {
        return Err("the signed list names no runtime for umu".to_owned());
    };
    let proton = match proton {
        state::Proton::Tested { .. } => {
            setup::Proton::Download(package("proton", &list.proton, first(&list.proton)?)?)
        }
        state::Proton::Installed { path, .. } => setup::Proton::Installed(path.clone()),
        state::Proton::Unknown { kind, .. } => {
            return Err(format!(
                "the Proton chosen in Sixstar's window is of a kind this version does not know \
                 ({kind:?}): choose it again there"
            ));
        }
    };
    Ok(Files {
        larp: package_of("larp", &larp.version, &larp.file)?,
        proton,
        umu: package("umu", &list.umu, umu)?,
        sdl3: package("sdl3", &list.sdl3, first(&list.sdl3)?)?,
        shader_compiler: shader_compiler(&list.d3dcompiler)?,
        runtime: package("runtime", &list.umu, runtime)?,
    })
}

/// The larp for this card's maker on Linux, or, where the list gives every maker on Linux the same
/// file, that one.
fn larp_for<'a>(larps: &'a [list::Larp], card: Option<&Card>) -> Result<&'a list::Larp, String> {
    if !larps.iter().any(|larp| larp.system == System::Linux) {
        return Err("the signed list names no larp for Linux".to_owned());
    }
    list::Larp::for_card(larps, System::Linux, card.and_then(card_maker))
        .ok_or_else(|| "the signed list names no larp for this graphics card".to_owned())
}

fn first(component: &list::Component) -> Result<&list::File, String> {
    component.files.first().ok_or_else(|| {
        format!(
            "the signed list names no file of version {}",
            component.version
        )
    })
}

fn package(name: &str, component: &list::Component, file: &list::File) -> Result<Package, String> {
    package_of(name, &component.version, file)
}

/// An archive of the list as [`fetch`] takes it.
fn package_of(name: &str, version: &str, file: &list::File) -> Result<Package, String> {
    let kind = match file.kind {
        list::Kind::Zip => fetch::Kind::Zip,
        list::Kind::Tar => fetch::Kind::Tar,
        list::Kind::TarGz => fetch::Kind::TarGz,
        list::Kind::TarXz => fetch::Kind::TarXz,
        list::Kind::TarZst => fetch::Kind::TarZst,
        list::Kind::Plain => {
            return Err(format!(
                "the signed list gives {name} {version} as a single file, where this launcher \
                 needs an archive"
            ));
        }
    };
    Ok(Package {
        name: name.to_owned(),
        version: version.to_owned(),
        addresses: file.addresses.clone(),
        size: file.size,
        sha256: Sha256::from(file.sha256),
        kind,
        unpacked_size: file.size.saturating_mul(UNPACKED_PER_DOWNLOADED),
    })
}

/// The shader compiler out of the one cabinet whose member this launcher knows.
fn shader_compiler(component: &list::Component) -> Result<Package, String> {
    let file = first(component)?;
    let sha256 = Sha256::from(file.sha256);
    if file.kind != list::Kind::Plain || sha256.to_string() != CABINET_SHA256 {
        return Err(format!(
            "the signed list names a file for the shader compiler {} that this launcher cannot \
             take the compiler out of",
            component.version
        ));
    }
    let compiler_sha256 = COMPILER_SHA256
        .parse()
        .expect("the compiler's SHA-256 is a hand-checked literal");
    Ok(Package {
        name: "d3dcompiler".to_owned(),
        version: component.version.clone(),
        addresses: file.addresses.clone(),
        size: file.size,
        sha256,
        kind: fetch::Kind::CabinetMember {
            member: COMPILER_MEMBER.to_owned(),
            name: COMPILER_NAME.to_owned(),
            size: COMPILER_SIZE,
            sha256: compiler_sha256,
        },
        unpacked_size: COMPILER_SIZE,
    })
}

/// The list's name for the card's maker.
fn card_maker(card: &Card) -> Option<CardMaker> {
    match card.maker {
        Maker::Amd => Some(CardMaker::Amd),
        Maker::Nvidia => Some(CardMaker::Nvidia),
        Maker::Intel => Some(CardMaker::Intel),
        Maker::Other => None,
    }
}

/// Where a finished setup lies. A setup that still has to download says so and downloads nothing.
fn ready_without_downloads(data: &Path, files: &Files, host: &Host) -> Result<Ready, String> {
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
        Err(_) if missing > 0 => Err(format!(
            "the game is not set up: {} MB are still to download; press Play once in Sixstar's \
             window",
            missing.div_ceil(1_000_000)
        )),
        ready => ready.map_err(|error| error.to_string()),
    }
}

/// The game's folder and exe as the person picked them, joined for larp.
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

/// The id and the settings of the preset the person chose, or else the one picked for the card, as
/// the window picks it, with the person's own changes over them. Without a window the display is
/// unknown, so a choice for a display size keeps larp's own value.
fn preset(list: &List, settings: &Settings, card: Option<&Card>) -> (Option<String>, Vec<Setting>) {
    let computer = preset::Computer {
        card: card.map(|card| preset::Card {
            name: card.name.clone(),
            maker: card_maker(card),
            video_memory: Some(card.video_memory),
        }),
        ram: None,
        threads: None,
        display: None,
    };
    let chosen = match &settings.profile {
        Profile::Named { name, .. } => Some(name.as_str()),
        Profile::Automatic { .. } | Profile::Unknown { .. } => None,
    };
    let picked = preset::pick(list, &computer, chosen);
    if let Some(picked) = &picked
        && let Some(gone) = &picked.gone
    {
        say(&format!(
            "the preset {gone:?} is no longer offered; {} counts instead",
            picked.preset.name
        ));
    }
    let preset = picked.map(|picked| picked.preset);
    let launch = Launch::new(preset, &computer, &settings.profile_switches);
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

pub(crate) fn ending(outcome: &Outcome) -> String {
    let mut text = match &outcome.ending.verdict {
        Verdict::Stopped => "the game was stopped".to_owned(),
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

/// 0 after a game that ended normally, 128 and the signal's number after a stop by a signal, 1
/// otherwise.
pub(crate) fn exit_code(verdict: &Verdict, signal: Option<i32>) -> u8 {
    match (verdict, signal) {
        (Verdict::Ended, _) => 0,
        (Verdict::Stopped, Some(signal)) => u8::try_from(128 + signal).unwrap_or(1),
        (Verdict::Stopped | Verdict::Crashed(_), _) => 1,
    }
}

pub(crate) fn say(line: &str) {
    // Lutris and Steam may close the terminal; the game goes on regardless.
    drop(writeln!(io::stderr(), "sixstar: {line}"));
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use sixstar::engine::hardware::{Driver, DriverId, Kind};
    use sixstar::engine::list::{Choice, Preset, Size, Source, When};
    use sixstar::engine::watch::Crash;

    use super::*;

    fn built_in() -> List {
        let folder = tempfile::tempdir().expect("a folder for the test");
        Lists::open(folder.path()).current().clone()
    }

    fn package(
        name: &str,
        version: &str,
        address: &str,
        size: u64,
        sha256: &str,
        kind: fetch::Kind,
        unpacked_size: u64,
    ) -> Package {
        Package {
            name: name.to_owned(),
            version: version.to_owned(),
            addresses: vec![address.to_owned()],
            size,
            sha256: sha256.parse().expect("a SHA-256"),
            kind,
            unpacked_size,
        }
    }

    /// The files of the first list, as measured from their makers' addresses on 2026-12-13, each
    /// unpacked size five times its download, the cabinet's that of its member.
    #[test]
    fn signed_list_gives_setup_the_files_it_names() {
        let files = files(
            &built_in(),
            &state::Proton::tested(),
            Some(&card("AMD Radeon RX 7800 XT", Maker::Amd, 16_384)),
        )
        .expect("the files");
        assert_eq!(
            files.larp,
            package(
                "larp",
                "v1.3.1",
                "https://github.com/larpcity/larp/releases/download/v1.3.1/larp-v1.3.1-linux-linux-FULL.zip",
                134_542_175,
                "f290cb841ea9287383e3ba559795ff3d44477ae27f0ca99d64f7c9e738be999e",
                fetch::Kind::Zip,
                672_710_875,
            )
        );
        let setup::Proton::Download(proton) = &files.proton else {
            panic!("the tested Proton is downloaded: {:?}", files.proton);
        };
        assert_eq!(
            *proton,
            package(
                "proton",
                "GE-Proton11-17",
                "https://github.com/GloriousEggroll/proton-ge-custom/releases/download/GE-Proton11-17/GE-Proton11-17-x86_64.tar.gz",
                598_770_705,
                "2ea856b78585da26858095001c2f41daae4b418c024d26aa752e7b260fe94c78",
                fetch::Kind::TarGz,
                2_993_853_525,
            )
        );
        assert_eq!(
            files.umu,
            package(
                "umu",
                "1.4.4",
                "https://github.com/Open-Wine-Components/umu-launcher/releases/download/1.4.4/umu-launcher-1.4.4-zipapp.tar",
                430_080,
                "eb590691841f7fad3fc3ad8fd5db4ccb87849fe7948e62b28ece7a4ee48cc851",
                fetch::Kind::Tar,
                2_150_400,
            )
        );
        assert_eq!(
            files.sdl3,
            package(
                "sdl3",
                "3.4.22",
                "https://github.com/libsdl-org/SDL/releases/download/release-3.4.22/SDL3-3.4.22-win32-x64.zip",
                1_168_379,
                "274a51d063f1e66dc4a529af80e52e5f9de382be3f045b84f0560d76b277f417",
                fetch::Kind::Zip,
                5_841_895,
            )
        );
        assert_eq!(
            files.shader_compiler,
            package(
                "d3dcompiler",
                "47",
                "https://download.microsoft.com/download/38ab8f6d-3676-4860-ae84-3361308b9d7f/KIT_BUNDLE_WINDOWSSDK_MEDIACREATION/Installers/61d57a7a82309cd161a854a6f4619e52.cab",
                9_495_635,
                "d951f1eefc051643ed28a0ba8bee804097bb9d6e7ee309d5c1be04f8272c0486",
                fetch::Kind::CabinetMember {
                    member: "fil3585cb2ea5db13cc0838f8d06b5c9679".to_owned(),
                    name: "d3dcompiler_47.dll".to_owned(),
                    size: 4_753_904,
                    sha256: "3e56c1a0867aa04cbca948b3664fcac5d51275865cd044a45a3fd6ce636ee914"
                        .parse()
                        .expect("a SHA-256"),
                },
                4_753_904,
            )
        );
        assert_eq!(
            files.runtime,
            package(
                "runtime",
                "1.4.4",
                "https://repo.steampowered.com/steamrt4/images/4.0.20261209.273066/SteamLinuxRuntime_4.tar.xz",
                175_324_116,
                "137c4bbb3527de425518e404b9b188c88f07886fecc29504134f29e7f28ee0ef",
                fetch::Kind::TarXz,
                876_620_580,
            )
        );
    }

    #[test]
    fn installed_proton_is_used_where_it_lies_and_an_unknown_choice_is_refused() {
        let list = built_in();
        let installed = PathBuf::from("/opt/GE-Proton11-20");
        let files =
            files(&list, &state::Proton::installed(installed.clone()), None).expect("the files");
        assert!(
            matches!(&files.proton, setup::Proton::Installed(path) if *path == installed),
            "{:?}",
            files.proton
        );
        let unknown = state::Proton::Unknown {
            kind: "newer".to_owned(),
            unknown: serde_json::Map::new(),
        };
        let refused = super::files(&list, &unknown, None).map(|_| ());
        assert_eq!(
            refused,
            Err(
                "the Proton chosen in Sixstar's window is of a kind this version does not know \
                 (\"newer\"): choose it again there"
                    .to_owned()
            )
        );
    }

    /// The first list gives every maker on Linux the same larp.
    #[test]
    fn larp_is_the_one_for_the_cards_maker_or_the_only_one_for_linux() {
        let list = built_in();
        let mut linux: Vec<list::Larp> = list
            .larp
            .iter()
            .filter(|larp| larp.system == System::Linux)
            .cloned()
            .collect();
        let amd = card("A card", Maker::Amd, 8_000);
        let other = card("A card", Maker::Other, 8_000);
        for card in [Some(&amd), Some(&other), None] {
            let larp = larp_for(&list.larp, card).expect("a larp");
            assert_eq!(
                (larp.system, &larp.file.addresses[0]),
                (
                    System::Linux,
                    &"https://github.com/larpcity/larp/releases/download/v1.3.1/larp-v1.3.1-linux-linux-FULL.zip"
                        .to_owned()
                ),
                "{card:?}"
            );
        }
        for larp in &mut linux {
            if larp.maker == CardMaker::Amd {
                larp.file.addresses = vec!["https://example.org/larp-amd.zip".to_owned()];
                larp.file.sha256 = [7; 32];
            }
        }
        let nvidia = card("A card", Maker::Nvidia, 8_000);
        let found = |card| larp_for(&linux, card).map(|larp| larp.file.addresses[0].clone());
        assert_eq!(
            found(Some(&amd)),
            Ok("https://example.org/larp-amd.zip".to_owned())
        );
        assert_eq!(
            found(Some(&nvidia)),
            Ok("https://github.com/larpcity/larp/releases/download/v1.3.1/larp-v1.3.1-linux-linux-FULL.zip".to_owned())
        );
        for card in [Some(&other), None] {
            assert_eq!(
                found(card),
                Err("the signed list names no larp for this graphics card".to_owned()),
                "{card:?}"
            );
        }
        let windows: Vec<list::Larp> = list
            .larp
            .iter()
            .filter(|larp| larp.system == System::Windows)
            .cloned()
            .collect();
        assert_eq!(
            larp_for(&windows, Some(&amd)).map(|_| ()),
            Err("the signed list names no larp for Linux".to_owned())
        );
    }

    #[test]
    fn list_whose_files_this_launcher_cannot_take_is_refused_with_the_file() {
        let refused = |change: fn(&mut List)| {
            let mut list = built_in();
            change(&mut list);
            files(&list, &state::Proton::tested(), None).map(|_| ())
        };
        assert_eq!(
            refused(|list| list.umu.files.truncate(1)),
            Err("the signed list names no runtime for umu".to_owned())
        );
        assert_eq!(
            refused(|list| list.d3dcompiler.files[0].sha256 = [1; 32]),
            Err(
                "the signed list names a file for the shader compiler 47 that this launcher \
                 cannot take the compiler out of"
                    .to_owned()
            )
        );
        assert_eq!(
            refused(|list| list.d3dcompiler.files[0].kind = list::Kind::Zip),
            Err(
                "the signed list names a file for the shader compiler 47 that this launcher \
                 cannot take the compiler out of"
                    .to_owned()
            )
        );
        assert_eq!(
            refused(|list| list.sdl3.files[0].kind = list::Kind::Plain),
            Err(
                "the signed list gives sdl3 3.4.22 as a single file, where this launcher needs \
                 an archive"
                    .to_owned()
            )
        );
        assert_eq!(
            refused(|list| list.proton.files.clear()),
            Err("the signed list names no file of version GE-Proton11-17".to_owned())
        );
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

    fn chosen(settings: &Settings, card: Option<&Card>) -> Vec<String> {
        preset(&with_presets(), settings, card)
            .1
            .iter()
            .map(|setting| format!("{}={}", setting.name(), setting.value()))
            .collect()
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

    /// The bench names a preset and may turn the sandbox off; nothing else of the settings moves,
    /// and a sandbox the person turned off stays off.
    #[test]
    fn bench_changes_the_preset_and_the_sandbox_alone() {
        let mut person = Settings::default();
        person.hdr = true;
        person
            .profile_switches
            .insert("LARP_FRAME_RATE".to_owned(), "40".to_owned());
        let mut changed = person.clone();
        Changes {
            preset: Some("high".to_owned()),
            sandbox_off: true,
        }
        .apply(&mut changed);
        let mut expected = person.clone();
        expected.profile = Profile::named("high".to_owned());
        expected.sandbox_off = true;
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
}
