//! Starts umu's real release and Proton in the sandbox, with the real files in the folder that
//! `SIXSTAR_REAL_DATA` names and a Windows program of the test's own in place of `larp.exe`. Name
//! that folder with spaces, letters beyond ASCII, `&`, `^`, `(` and `!`, as a person's home can
//! be: every path larp gets then holds them. Never larp itself, never a game.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use sixstar::engine::fetch::Cancel;
use sixstar::engine::find::join::Joined;
use sixstar::engine::launch::{self, Inputs, Isolation};
use sixstar::engine::list::{Lists, Setting};
use sixstar::engine::setup::{self, Files, Host, Ready};
use sixstar::engine::state::{self, Settings};
use sixstar::engine::update::Updates;
use sixstar::engine::watch::{Crash, Verdict};

use crate::fixture::win;

const REAL_DATA: &str = "SIXSTAR_REAL_DATA";

fn data() -> PathBuf {
    PathBuf::from(env::var_os(REAL_DATA).expect("SIXSTAR_REAL_DATA names a folder"))
}

fn host(data: &Path) -> Host {
    let home = data.with_extension("home");
    fs::create_dir_all(home.join(".config/sixstar")).expect("make the stand-in home");
    Host {
        config: home.join(".config/sixstar"),
        person_home: home,
    }
}

/// Gets the data folder ready with what a start needs from the list the program is built with, as
/// `--play` reads it.
fn prepare(data: &Path) -> Ready {
    let host = host(data);
    let lists = Lists::open(&host.config);
    let updates =
        Updates::start(lists, &host.config, None, false, |_| {}).expect("the update thread");
    let files = Files::for_start_official(&updates, None, &state::Settings::default())
        .expect("the files of the list");
    let data = judged(data, &host);
    setup::prepare(&data, &files, &host, &Cancel::default(), &mut |_| {}).expect("the setup")
}

/// The data folder as the launcher judges it before writing into it, against a stand-in game
/// beside it.
fn judged(data: &Path, host: &Host) -> state::DataFolder {
    let game = data.with_extension("game");
    fs::create_dir_all(&game).expect("make the stand-in game folder");
    let exe = game.join("game.exe");
    fs::write(&exe, b"MZ").expect("write the stand-in exe");
    let mut settings = Settings::load(&host.config).settings;
    settings.game_folder = Some(game);
    settings.game_exe = Some(exe);
    settings.save(&host.config).expect("keep the stand-in game");
    state::State::open(state::Folders {
        config: host.config.clone(),
        data: data.to_owned(),
    })
    .expect("open the folders")
    .judge()
    .expect("judge the data folder")
}

/// Builds the probe as `bin/larp.exe` in `folder`.
fn probe(folder: &Path) -> PathBuf {
    let exe = folder.join("bin/larp.exe");
    fs::create_dir_all(folder.join("bin")).expect("make the probe's folder");
    let built = Command::new("rustc")
        .args([
            "--edition",
            "2024",
            "--target",
            "x86_64-pc-windows-gnu",
            "-o",
        ])
        .arg(&exe)
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/launch/windows_probe.rs"))
        .status()
        .expect("start rustc");
    assert!(built.success(), "rustc: {built}");
    exe
}

/// A compositor that hangs up on everyone, in a folder of its own beside the data folder.
fn wayland(data: &Path) -> PathBuf {
    let folder = data.with_extension("run");
    fs::create_dir_all(&folder).expect("make the folder of the session");
    let socket = folder.join("wayland-0");
    if let Err(error) = fs::remove_file(&socket) {
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound, "{error}");
    }
    let listener = UnixListener::bind(&socket).expect("listen");
    thread::spawn(move || while listener.accept().is_ok() {});
    socket
}

/// The joined folder with a stand-in for the game's exe, whose name says how the probe ends.
fn game(ready: &Ready, exe_name: &str) -> Joined {
    let folder = ready.game.join("joined");
    fs::create_dir_all(&folder).expect("make the joined folder");
    let exe = folder.join(exe_name);
    fs::write(&exe, "MZ").expect("write the stand-in exe");
    Joined {
        folder,
        exe,
        read_only: Vec::new(),
        kept: Vec::new(),
    }
}

const OFF: &str = "real::real_sandbox_off_starts_and_stops_proton_on_a_computer_of_its_own";

/// Without the sandbox, on a computer of the test's own that has no network, no desktop and a home
/// of its own: Proton starts the probe, which ends normally once and is stopped once, and the stop
/// ends everything Proton started, its server and its container included.
#[test]
#[ignore = "starts Proton and a Windows program of the test's own on a computer of the test's own"]
fn real_sandbox_off_starts_and_stops_proton_on_a_computer_of_its_own() {
    if env::var_os("SIXSTAR_TEST_COMPUTER").is_some_and(|entered| entered == OFF) {
        return without_sandbox_inside();
    }
    let data = data();
    let ready = prepare(&data);
    probe(&ready.game.join("probe"));
    let data = data.to_str().expect("Unicode");
    let output = crate::computer::computer(
        OFF,
        &[
            "--bind",
            data,
            data,
            "--setenv",
            REAL_DATA,
            data,
            "--dev-bind",
            "/dev/dri",
            "/dev/dri",
        ],
    )
    .output()
    .expect("start bubblewrap");
    eprint!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "the test failed on its computer");
}

fn without_sandbox_inside() {
    let data = data();
    let mut ready = prepare(&data);
    ready.larp_exe = ready.game.join("probe/bin/larp.exe");
    let mut settings = Settings::default();
    settings.sandbox_off = true;
    let desktop = launch::Desktop {
        host: host(&data),
        environment: sixstar::engine::host_environment::current(),
        session_bus: None,
    };
    // On this computer the test is the only process besides bubblewrap's first: every other one
    // is the game's or descends from it, whatever group, session or namespace it went to.
    let others = || {
        crate::start::numbers()
            .into_iter()
            .filter(|&process| process != 1 && process != std::process::id())
            .collect::<Vec<u32>>()
    };
    assert_eq!(others(), Vec::<u32>::new(), "the computer is not empty");
    for (exe, verdict) in [
        ("the game exit-0.exe", Verdict::Ended),
        ("the game sleep.exe", Verdict::Stopped),
    ] {
        let joined = game(&ready, exe);
        let log = data.join("logs/sixstar-run-real-off.log");
        fs::write(&log, "").expect("empty the log");
        let start = launch::plan(&Inputs {
            settings: &settings,
            card: None,
            preset: &[],
            ready: &ready,
            game: &joined,
            data_folder: &data,
            log: &log,
            wayland: None,
            processors: 12,
            build: None,
        })
        .expect("a start");
        assert_eq!(start.isolation, Isolation::None);
        let mut game = launch::start(&start, &desktop, |_| {}).expect("the start");
        let started = Instant::now();
        while !fs::read_to_string(&log)
            .unwrap_or_default()
            .contains("probe started")
        {
            assert!(
                started.elapsed() < Duration::from_secs(120),
                "the probe never ran: {}",
                fs::read_to_string(&log).unwrap_or_default()
            );
            game.status();
            thread::sleep(Duration::from_millis(100));
        }
        let said = fs::read_to_string(&log).expect("read the log");
        let arguments: Vec<&str> = said
            .lines()
            .filter(|line| line.starts_with("argument "))
            .collect();
        let expected = [
            "argument run".to_owned(),
            format!("argument {}", win(&joined.exe)),
            "argument --execute".to_owned(),
        ];
        assert_eq!(arguments, expected, "{exe}: {said}");
        let before = others().len();
        let asked = Instant::now();
        if verdict == Verdict::Stopped {
            game.stop().expect("the stop");
        }
        let outcome = game.wait();
        let took = asked.elapsed();
        eprintln!(
            "{exe}: {before} processes, gone after {:.3} s",
            took.as_secs_f64()
        );
        assert_eq!(others(), Vec::<u32>::new(), "{exe}");
        assert!(took < Duration::from_secs(5), "{exe}: {took:?}");
        assert_eq!(outcome.ending.verdict, verdict, "{exe}");
    }
}

/// Proton's own processes, its server and its container included, end with a stop.
#[test]
#[ignore = "starts Proton and a Windows program of the test's own in the sandbox"]
fn real_stop_ends_proton_and_everything_it_started_within_5_s() {
    let data = data();
    let mut ready = prepare(&data);
    ready.larp_exe = probe(&ready.game.join("probe"));
    let joined = game(&ready, "the game sleep.exe");
    let log = data.join("logs/sixstar-run-real-stop.log");
    fs::write(&log, "").expect("empty the log");
    let wayland = wayland(&data);
    let mut settings = Settings::default();
    settings.sound = false;
    let start = launch::plan(&Inputs {
        settings: &settings,
        card: None,
        preset: &[],
        ready: &ready,
        game: &joined,
        data_folder: &data,
        log: &log,
        wayland: Some(&wayland),
        processors: 12,
        build: None,
    })
    .expect("a start");
    let desktop = launch::Desktop {
        host: host(&data),
        environment: BTreeMap::default(),
        session_bus: None,
    };
    let mut game = launch::start(&start, &desktop, |_| {}).expect("the start");
    let started = Instant::now();
    while !fs::read_to_string(&log)
        .unwrap_or_default()
        .contains("probe started")
    {
        assert!(
            started.elapsed() < Duration::from_secs(120),
            "the probe never ran"
        );
        assert!(!game.has_ended(), "the game ended");
        game.status();
        thread::sleep(Duration::from_millis(100));
    }
    let namespace = crate::start::sandbox_of_program(&ready.umu_run);
    let before = crate::start::in_namespace(&namespace).len();
    let asked = Instant::now();
    game.stop().expect("the stop");
    let outcome = game.wait();
    let took = asked.elapsed();
    let after = crate::start::in_namespace(&namespace);
    eprintln!("{before} processes, gone after {:.3} s", took.as_secs_f64());
    assert_eq!(after, Vec::<u32>::new());
    assert!(took < Duration::from_secs(5), "{took:?}");
    assert_eq!(outcome.ending.verdict, Verdict::Stopped);
}

#[test]
#[ignore = "starts Proton and a Windows program of the test's own in the sandbox"]
fn real_paths_and_settings_reach_larp_exactly() {
    let data = data();
    let mut ready = prepare(&data);
    ready.larp_exe = probe(&ready.game.join("probe"));
    let joined = game(&ready, "the game exit-3.exe");
    let log = data.join("logs/sixstar-run-real.log");
    fs::write(&log, "").expect("empty the log");
    let wayland = wayland(&data);
    let mut settings = Settings::default();
    settings.sound = false;
    let preset = [
        Setting::new("--console", "series-s").expect("on the table"),
        Setting::new("LARP_UPSCALER_SCALE", "ultra quality").expect("on the table"),
    ];
    let start = launch::plan(&Inputs {
        settings: &settings,
        card: None,
        preset: &preset,
        ready: &ready,
        game: &joined,
        data_folder: &data,
        log: &log,
        wayland: Some(&wayland),
        processors: 12,
        build: None,
    })
    .expect("a start");
    assert!(matches!(start.isolation, Isolation::Sandbox(_)));
    let desktop = launch::Desktop {
        host: host(&data),
        environment: BTreeMap::default(),
        session_bus: None,
    };
    let started = Instant::now();
    let mut game = launch::start(&start, &desktop, |_| {}).expect("the start");
    while !game.has_ended() {
        assert!(
            started.elapsed() < Duration::from_secs(120),
            "no end after 120 s: {}",
            fs::read_to_string(&log).unwrap_or_default()
        );
        game.status();
        thread::sleep(Duration::from_millis(250));
    }
    let outcome = game.wait();
    let said = fs::read_to_string(&log).expect("read the log");
    eprintln!(
        "ended after {:.1} s:\n{said}",
        started.elapsed().as_secs_f64()
    );
    let lines: Vec<&str> = said.lines().collect();
    let probe_said: Vec<&str> = lines
        .iter()
        .copied()
        .skip_while(|line| !line.starts_with("argument "))
        .take_while(|line| *line != "probe started")
        .collect();
    let expected = [
        "argument run".to_owned(),
        format!("argument {}", win(&joined.exe)),
        "argument --execute".to_owned(),
        format!(
            "variable LARP_CACHE_DIR={}",
            win(&data.join("game/cache/larp"))
        ),
        format!(
            "variable LARP_CONTROLS_INI={}",
            win(&data.join("game/data/00000000/controls.ini"))
        ),
        format!("variable LARP_DATA_DIR={}", win(&data.join("game/data"))),
        "variable LARP_DSTORAGE_CACHE_GB=64".to_owned(),
        "variable LARP_DSTORAGE_STAGING_MB=128".to_owned(),
        "variable LARP_DSTORAGE_WORKERS=8".to_owned(),
        "variable LARP_SAFE_MODE=0".to_owned(),
    ];
    assert_eq!(probe_said, expected, "{said}");
    assert!(
        lines.contains(&"[larp exited with code 3] "),
        "larp's exit code is not in the log: {said}"
    );
    assert_eq!(
        outcome.ending.verdict,
        Verdict::Crashed(Crash {
            code: Some(3),
            line: None,
            known: None,
        })
    );
    assert_eq!(outcome.log, log);
}

/// The bench's route reaches larp in the sandbox: a Windows program reads `LARP_INPUT_SCRIPT` and
/// the file it names, through Proton's own container.
#[test]
#[ignore = "starts Proton and a Windows program of the test's own in the sandbox"]
fn real_route_reaches_larp_in_the_sandbox() {
    let data = data();
    let mut ready = prepare(&data);
    ready.larp_exe = probe(&ready.game.join("probe"));
    let joined = game(&ready, "the game exit-0.exe");
    let log = data.join("logs/sixstar-run-real-route.log");
    fs::write(&log, "").expect("empty the log");
    let wayland = wayland(&data);
    let mut settings = Settings::default();
    settings.sound = false;
    let mut start = launch::plan(&Inputs {
        settings: &settings,
        card: None,
        preset: &[],
        ready: &ready,
        game: &joined,
        data_folder: &data,
        log: &log,
        wayland: Some(&wayland),
        processors: 12,
        build: None,
    })
    .expect("a start");
    start
        .follow("# idle\n20s press A\n26s press A\n".to_owned())
        .expect("the route");
    assert!(matches!(start.isolation, Isolation::Sandbox(_)));
    let desktop = launch::Desktop {
        host: host(&data),
        environment: BTreeMap::default(),
        session_bus: None,
    };
    let started = Instant::now();
    let game = launch::start(&start, &desktop, |_| {}).expect("the start");
    let benched = launch::bench(
        game,
        launch::Timing {
            seconds: None,
            limit: Duration::from_secs(120),
        },
        None,
        |_| {},
    );
    let said = fs::read_to_string(&log).expect("read the log");
    eprintln!(
        "ended after {:.1} s:\n{said}",
        started.elapsed().as_secs_f64()
    );
    let probe_said: Vec<&str> = said
        .lines()
        .filter(|line| {
            line.starts_with("variable LARP_INPUT_SCRIPT=") || line.starts_with("script ")
        })
        .collect();
    let expected = [
        format!(
            "variable LARP_INPUT_SCRIPT={}",
            win(&ready.game.join("sixstar-route.txt"))
        ),
        "script # idle".to_owned(),
        "script 20s press A".to_owned(),
        "script 26s press A".to_owned(),
    ];
    assert_eq!(probe_said, expected, "{said}");
    assert_eq!(benched.outcome.ending.verdict, Verdict::Ended);
}
