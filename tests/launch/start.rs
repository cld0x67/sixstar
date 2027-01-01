//! Starts, stops and verdicts, with a shell script in place of umu: in the sandbox, without it, and
//! from a launcher that is killed.

use std::collections::BTreeMap;
use std::env;
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};
use sixstar::engine::launch::{self, Isolation, Outcome, StartError};
use sixstar::engine::list::{Destination, Overrides, Setting};
use sixstar::engine::sandbox;
use sixstar::engine::state::history;
use sixstar::engine::state::{ExtraFolder as PickedFolder, Settings};
use sixstar::engine::watch::{Crash, Verdict};

use crate::clock::FakeClock;
use crate::fixture::{Fixture, environment, wait_until};

/// Set for the launcher that the tests start and kill: the fixture's folder.
const LAUNCHER_ROOT: &str = "SIXSTAR_TEST_LAUNCHER_ROOT";

/// Runs the game to its end, asking for its status as the window does.
fn run_to_end(mut game: launch::Game) -> Outcome {
    let started = Instant::now();
    while !game.has_ended() {
        assert!(started.elapsed() < Duration::from_secs(60), "no end");
        game.status();
        thread::sleep(Duration::from_millis(20));
    }
    game.wait()
}

fn crash(code: i32) -> Verdict {
    Verdict::Crashed(Crash {
        code: Some(code),
        line: None,
        known: None,
    })
}

/// Every process of this computer whose command line holds `piece`.
fn processes_with(piece: &str) -> Vec<u32> {
    numbers()
        .into_iter()
        .filter(|process| {
            fs::read(format!("/proc/{process}/cmdline")).is_ok_and(|line| {
                line.windows(piece.len())
                    .any(|window| window == piece.as_bytes())
            })
        })
        .collect()
}

/// Every process in the process namespace `namespace`: everything a sandboxed game started, which
/// none of them can leave.
pub(crate) fn in_namespace(namespace: &PathBuf) -> Vec<u32> {
    numbers()
        .into_iter()
        .filter(|process| {
            fs::read_link(format!("/proc/{process}/ns/pid")).is_ok_and(|found| found == *namespace)
        })
        .collect()
}

pub(crate) fn numbers() -> Vec<u32> {
    fs::read_dir("/proc")
        .expect("read /proc")
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .collect()
}

/// The namespace of the sandbox that runs this fixture's umu, once umu runs. Bubblewrap, which
/// names umu too, stays in the computer's own.
pub(crate) fn sandbox_of(fixture: &Fixture) -> PathBuf {
    sandbox_of_program(&fixture.path("data/tools/umu/1/umu-run"))
}

/// The namespace of the sandbox that runs `program`, once it runs.
pub(crate) fn sandbox_of_program(program: &std::path::Path) -> PathBuf {
    let umu = program.to_str().expect("Unicode");
    let own = fs::read_link("/proc/self/ns/pid").expect("the test's own namespace");
    let mut namespace = None;
    wait_until("umu runs", || {
        namespace = processes_with(umu)
            .into_iter()
            .filter_map(|process| fs::read_link(format!("/proc/{process}/ns/pid")).ok())
            .find(|found| *found != own);
        namespace.is_some()
    });
    namespace.expect("found")
}

#[test]
fn game_that_ends_comes_back_with_larps_exit_code_and_the_log() {
    for (umu, verdict) in [
        ("echo '[larp exited with code 0]'; exit 0", Verdict::Ended),
        // umu passes no code of a Windows program on: larp's own line counts.
        ("echo '[larp exited with code 5]'; exit 1", crash(5)),
        // No line of larp: the process's code counts.
        ("exit 9", crash(9)),
    ] {
        let fixture = Fixture::new();
        fixture.umu(umu);
        let game = launch::start(&fixture.silent(), &fixture.desktop(), |_| {}).expect("the start");
        let outcome = run_to_end(game);
        assert_eq!(outcome.ending.verdict, verdict, "{umu}");
        assert_eq!(outcome.log, fixture.log(), "{umu}");
    }
}

#[test]
fn sandboxed_game_gets_the_variables_and_starts_in_the_game_folder() {
    let fixture = Fixture::new();
    fixture.umu("pwd; echo \"$@\"; echo \"$SIXSTAR_GAME\"; echo \"$HOME\"; cat sixstar-start.cmd");
    let start = fixture.silent();
    let game = launch::start(&start, &fixture.desktop(), |_| {}).expect("the start");
    let outcome = run_to_end(game);
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    let expected = format!(
        "{}\ncmd /c sixstar-start.cmd\n{}\n{}\n{}",
        fixture.path("data/game").display(),
        crate::fixture::win(&fixture.path("data/game/joined/game.exe")),
        fixture.path("data/game/home").display(),
        start.batch_text,
    );
    assert_eq!(fixture.log_text(), expected);
}

#[test]
fn stop_ends_a_sandboxed_game_and_everything_it_started_within_5_s() {
    let fixture = Fixture::new();
    // Children that ignore the polite signals, and one that left its parent behind.
    fixture.umu(
        "trap '' TERM INT HUP; (trap '' TERM; sleep 1000) & sh -c 'sleep 1000 &' ; sleep 1000",
    );
    let game = launch::start(&fixture.silent(), &fixture.desktop(), |_| {}).expect("the start");
    let namespace = sandbox_of(&fixture);
    wait_until("the game's children run", || {
        in_namespace(&namespace).len() >= 4
    });
    let stopper = game.stopper();
    let asked = Instant::now();
    stopper.stop().expect("the stop");
    let outcome = game.wait();
    let took = asked.elapsed();
    assert_eq!(in_namespace(&namespace), Vec::<u32>::new());
    assert!(took < Duration::from_secs(5), "{took:?}");
    assert_eq!(outcome.ending.verdict, Verdict::Stopped);
}

#[test]
fn second_start_while_a_game_runs_is_refused() {
    let fixture = Fixture::new();
    fixture.umu("sleep 1000");
    let start = fixture.silent();
    let game = launch::start(&start, &fixture.desktop(), |_| {}).expect("the start");
    assert!(launch::is_running(&fixture.data()).expect("ask the lock"));
    let second = launch::start(&start, &fixture.desktop(), |_| {});
    assert!(
        matches!(second, Err(StartError::AlreadyRunning)),
        "{second:?}"
    );

    game.stop().expect("the stop");
    drop(game.wait());
    lock_frees(&fixture);
    fixture.umu("exit 0");
    // The first game wrote larp's files, so the next start is planned anew, as every caller does.
    let again = launch::start(&fixture.silent(), &fixture.desktop(), |_| {})
        .expect("a start after the end");
    assert_eq!(run_to_end(again).ending.verdict, Verdict::Ended);
}

#[test]
fn start_that_cannot_give_the_protection_set_starts_nothing() {
    let fixture = Fixture::new();
    let ran = fixture.path("data/game/umu-ran");
    fixture.umu(&format!("touch '{}'", ran.display()));

    // The person's home as an extra folder would show the game everything.
    let mut settings = Settings::default();
    settings.sound = false;
    settings.extra_folders = vec![PickedFolder::new(fixture.path("home"), false)];
    let start = fixture.plan(&settings, None, &[]).expect("a start");
    let refused = launch::start(&start, &fixture.desktop(), |_| {});
    assert!(
        matches!(
            refused,
            Err(StartError::Sandbox(sandbox::Error::Protected { .. }))
        ),
        "{refused:?}"
    );

    // The Wayland session went away after the plan.
    let mut start = fixture.silent();
    let Isolation::Sandbox(fence) = &mut start.isolation else {
        panic!("a sandbox");
    };
    fence.wayland = fixture.path("run/gone");
    let refused = launch::start(&start, &fixture.desktop(), |_| {});
    assert!(
        matches!(
            refused,
            Err(StartError::Sandbox(sandbox::Error::NoWaylandSocket(_)))
        ),
        "{refused:?}"
    );

    assert!(!ran.exists(), "umu ran");
    lock_frees(&fixture);
}

/// Waits until the data folder's lock is free. A process that another test of this program forks
/// holds a copy of each open file until it starts its own program, the lock's file too.
fn lock_frees(fixture: &Fixture) {
    wait_until("the lock is free", || {
        !launch::is_running(&fixture.data()).expect("ask the lock")
    });
}

fn sandbox_off(fixture: &Fixture) -> launch::Start {
    let mut settings = Settings::default();
    settings.sandbox_off = true;
    fixture.plan(&settings, None, &[]).expect("a start")
}

/// An environment entry every process of this fixture's game carries, which no other process has:
/// its prefix folder, on the list SixStar's own variables are.
fn game_entry(fixture: &Fixture) -> String {
    format!("WINEPREFIX={}", fixture.path("data/game/prefix").display())
}

pub(crate) fn with_environment(entry: &str) -> Vec<u32> {
    numbers()
        .into_iter()
        .filter(|process| {
            fs::read(format!("/proc/{process}/environ")).is_ok_and(|environment| {
                environment
                    .split(|&byte| byte == 0)
                    .any(|found| found == entry.as_bytes())
            })
        })
        .collect()
}

#[test]
fn sandbox_off_starts_with_the_launchers_home_and_the_prefix_folders() {
    let fixture = Fixture::new();
    fixture.umu(
        "echo \"HOME=$HOME\"; echo \"WINEPREFIX=$WINEPREFIX\"; echo \"$SIXSTAR_LARP\"; \
         echo \"$SIXSTAR_GAME\"; echo \"$SIXSTAR_LOG\"; pwd; echo '[larp exited with code 0]'",
    );
    let game =
        launch::start(&sandbox_off(&fixture), &fixture.desktop(), |_| {}).expect("the start");
    let outcome = run_to_end(game);
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    let expected = format!(
        "HOME={}\nWINEPREFIX={}\n{}\n{}\n{}\n{}\n[larp exited with code 0]\n",
        fixture.path("home").display(),
        fixture.path("data/game/prefix").display(),
        crate::fixture::win(&fixture.path("data/tools/.setup/larp/1/bin/larp.exe")),
        crate::fixture::win(&fixture.path("data/game/joined/game.exe")),
        crate::fixture::win(&fixture.log()),
        fixture.path("data/game").display(),
    );
    assert_eq!(fixture.log_text(), expected);
}

#[test]
fn start_without_sandbox_refuses_a_variable_off_the_list_and_starts_nothing() {
    let fixture = Fixture::new();
    let ran = fixture.path("data/game/umu-ran");
    fixture.umu(&format!("touch '{}'", ran.display()));
    let mut start = sandbox_off(&fixture);
    start
        .variables
        .insert(OsString::from("LD_PRELOAD"), OsString::from("/tmp/x.so"));
    let refused = launch::start(&start, &fixture.desktop(), |_| {});
    match &refused {
        Err(StartError::Sandbox(sandbox::Error::Variable(name)))
            if name.to_str() == Some("LD_PRELOAD") => {}
        other => panic!("{other:?}"),
    }
    assert!(!ran.exists(), "umu ran");
    lock_frees(&fixture);
}

#[test]
fn stop_ends_a_game_without_sandbox_and_what_left_its_group_within_5_s() {
    let fixture = Fixture::new();
    fixture
        .umu("trap '' TERM INT HUP; setsid sleep 1000 & (trap '' TERM; sleep 1000) & sleep 1000");
    let desktop = fixture.desktop();
    let name = game_entry(&fixture);
    // A process of the person's beside the game, which the stop must leave alone.
    let mut bystander = Command::new("sleep")
        .arg("1000")
        .spawn()
        .expect("start a bystander");
    let game = launch::start(&sandbox_off(&fixture), &desktop, |_| {}).expect("the start");
    wait_until("the game's children run", || {
        with_environment(&name).len() >= 4
    });
    let asked = Instant::now();
    game.stop().expect("the stop");
    let outcome = game.wait();
    let took = asked.elapsed();
    let bystander_ended = bystander.try_wait().expect("ask the bystander");
    bystander.kill().expect("end the bystander");
    drop(bystander.wait());
    assert_eq!(with_environment(&name), Vec::<u32>::new());
    assert!(took < Duration::from_secs(5), "{took:?}");
    assert_eq!(outcome.ending.verdict, Verdict::Stopped);
    assert_eq!(
        bystander_ended, None,
        "the stop ended a process of the person's"
    );
}

#[test]
fn game_cannot_keep_its_folder_from_taking_the_batch_file() {
    let fixture = Fixture::new();
    // What a game could leave where the batch file and its draft go.
    fs::create_dir_all(fixture.path("data/game/sixstar-start.cmd/inside")).expect("make a folder");
    fs::create_dir_all(fixture.path("data/game/sixstar-start.cmd.tmp")).expect("make a folder");
    fixture.umu("cat sixstar-start.cmd >/dev/null && echo '[larp exited with code 0]'");
    let start = fixture.silent();
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    assert_eq!(
        fs::read_to_string(&start.batch).expect("read the batch file"),
        start.batch_text
    );
}

#[test]
fn every_variable_of_the_table_of_settings_reaches_a_sandboxed_game() {
    let fixture = Fixture::new();
    let mut settings = Settings::default();
    settings.sound = false;
    let mut expected = String::new();
    let mut echo = String::new();
    let mut names = Vec::new();
    for allowed in sixstar::engine::list::ALLOWED {
        if allowed.place != sixstar::engine::list::Place::Variable {
            continue;
        }
        names.push(allowed.name);
        let value = match allowed.values {
            sixstar::engine::list::Values::OneOf(values) => values[0].to_owned(),
            sixstar::engine::list::Values::Whole { least, .. } => least.to_string(),
            sixstar::engine::list::Values::Pathless => "1".to_owned(),
        };
        settings
            .extra_variables
            .insert(allowed.name.to_owned(), value.clone());
        write!(echo, "printenv {} || echo missing; ", allowed.name).expect("a string takes it");
        writeln!(expected, "{value}").expect("a string takes it");
    }
    names.sort_unstable();
    let mut closed = [
        "LARP_RESOLUTION",
        "LARP_UPSCALER",
        "LARP_UPSCALER_SCALE",
        "LARP_SHARPENING",
        "LARP_TEXTURE_DETAIL",
        "LARP_DLSS_PRESET",
        "LARP_FRAME_GENERATION",
        "LARP_FRAME_GENERATOR",
        "LARP_FRAME_RATE",
        "LARP_REFLEX",
        "LARP_DISPLAY_MODE",
        "LARP_HDR",
        "LARP_HDR_MAX_NITS",
        "LARP_HDR_PAPER_WHITE",
        "LARP_PRELOAD_THREADS",
        "LARP_KEEP_DRAWN_PIPELINES",
        "LARP_KEEP_WORLD_LOAD",
        "LARP_PIPELINE_WAIT_MS",
        "LARP_PIPELINE_BLOBS",
        "LARP_KEPT_MIPS_MB",
        "LARP_AMD_GLASS_PREPASS",
        "LARP_FAST_DEFAULTS",
        "LARP_KILLS_BY_DEPTH",
        "LARP_GUARD_HOT",
        "LARP_WAIT_SPIN_US",
        "LARP_TITLE_WATCHDOG",
        "RADV_DEBUG",
        "RADV_EXPERIMENTAL",
        "radv_disable_dcc_stores",
        "PROTON_NO_NTSYNC",
        "PROTON_ENABLE_HDR",
        "PROTON_FORCE_HDR",
        "PROTON_NO_WM_DECORATION",
        "WAYLANDDRV_RAWINPUT",
        "PROTON_LOG",
        "PROTON_FSR4_INDICATOR",
        "PROTON_DLSS_INDICATOR",
        "DXVK_HUD",
        "DXVK_LOG_LEVEL",
        "DXVK_DEBUG",
        "VKD3D_DEBUG",
        "VKD3D_SHADER_DEBUG",
        "VKD3D_DISABLE_EXTENSIONS",
        "WINEDEBUG",
    ];
    closed.sort_unstable();
    assert_eq!(names, closed);
    fixture.umu(&echo);
    let start = fixture.plan(&settings, None, &[]).expect("a start");
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    assert_eq!(fixture.log_text(), expected);
}

#[test]
fn file_only_settings_and_default_sentinels_never_reach_a_sandboxed_game() {
    let fixture = Fixture::new();
    fixture.umu("env | sort");
    let mut settings = Settings::default();
    settings.sound = false;
    for (name, value) in [
        ("gamma", "15"),
        ("style", "new"),
        ("LARP_RESOLUTION", "default"),
        ("PROTON_LOG", "1"),
    ] {
        settings
            .extra_variables
            .insert(name.to_owned(), value.to_owned());
    }
    let preset = [
        Setting::new("gamma", "15").expect("on the table"),
        Setting::new("style", "new").expect("on the table"),
        Setting::new("LARP_RESOLUTION", "default").expect("on the table"),
        Setting::new("LARP_FRAME_GENERATION", "default").expect("on the table"),
        Setting::new("--console", "series-s").expect("on the table"),
    ];
    let start = fixture.plan(&settings, None, &preset).expect("a start");
    assert_eq!(start.larp_arguments, Vec::<String>::new());
    assert!(
        !start.batch_text.contains("default"),
        "{}",
        start.batch_text
    );
    for (name, value) in &start.variables {
        for hidden in [
            "gamma",
            "style",
            "LARP_RESOLUTION",
            "LARP_FRAME_GENERATION",
            "LARP_FRAME_RATE",
        ] {
            assert_ne!(name.to_str(), Some(hidden), "{name:?}");
        }
        assert_ne!(value.to_str(), Some("default"), "{name:?}");
    }
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    let game = environment(&fixture.log_text());
    for hidden in [
        "gamma",
        "style",
        "LARP_RESOLUTION",
        "LARP_FRAME_GENERATION",
        "LARP_FRAME_RATE",
    ] {
        assert_eq!(game.get(hidden), None, "{hidden}");
    }
    assert_eq!(game.get("PROTON_LOG").map(String::as_str), Some("1"));
    assert!(game.values().all(|value| value.as_str() != "default"));
    // The file-route values and SixStar's own frame rate cap went by the files.
    let settings_file =
        std::fs::read_to_string(fixture.path("data/game/data/00000000/settings.ini"))
            .expect("read the settings file");
    assert!(settings_file.contains("gamma = 15\n"), "{settings_file}");
    assert!(
        settings_file.contains("resolution = default\n"),
        "{settings_file}"
    );
    assert!(
        settings_file.contains("frame_generation = default\n"),
        "{settings_file}"
    );
    assert!(
        settings_file.contains("frame_rate = 60\n"),
        "{settings_file}"
    );
    let menu = std::fs::read_to_string(fixture.path("data/game/data/00000000/menu_style.ini"))
        .expect("read the menu style file");
    assert!(menu.contains("style = new\n"), "{menu}");
    assert!(menu.contains("console = series-s\n"), "{menu}");
}

#[test]
fn literal_default_on_debug_variables_reaches_a_sandboxed_game() {
    let fixture = Fixture::new();
    fixture.umu("env | sort");
    let mut settings = Settings::default();
    settings.sound = false;
    settings
        .extra_variables
        .insert("DXVK_HUD".to_owned(), "default".to_owned());
    settings
        .extra_variables
        .insert("WINEDEBUG".to_owned(), "default".to_owned());
    let preset = [
        Setting::new("PROTON_LOG", "default").expect("on the table"),
        Setting::new("LARP_RESOLUTION", "default").expect("on the table"),
    ];
    let start = fixture.plan(&settings, None, &preset).expect("a start");
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    let game = environment(&fixture.log_text());
    for name in ["PROTON_LOG", "DXVK_HUD", "WINEDEBUG"] {
        assert_eq!(
            game.get(name).map(String::as_str),
            Some("default"),
            "{name}"
        );
    }
    assert_eq!(game.get("LARP_RESOLUTION"), None);
}

#[test]
fn debug_variables_of_the_proton_page_reach_the_game_with_and_without_the_sandbox() {
    let debug = [
        ("PROTON_LOG", "1"),
        ("PROTON_FSR4_INDICATOR", "1"),
        ("PROTON_DLSS_INDICATOR", "1"),
        ("DXVK_HUD", "fps,gpuload"),
        ("DXVK_LOG_LEVEL", "debug"),
        ("DXVK_DEBUG", "markers"),
        ("VKD3D_DEBUG", "warn"),
        ("VKD3D_SHADER_DEBUG", "fixme"),
        ("WINEDEBUG", "+seh,+tid"),
    ];
    for sandbox_off in [false, true] {
        let fixture = Fixture::new();
        fixture.umu("env | sort");
        let mut settings = Settings::default();
        settings.sound = false;
        settings.sandbox_off = sandbox_off;
        for (name, value) in debug {
            settings
                .extra_variables
                .insert(name.to_owned(), value.to_owned());
        }
        let start = fixture.plan(&settings, None, &[]).expect("a start");
        let outcome =
            run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
        assert_eq!(
            outcome.ending.verdict,
            Verdict::Ended,
            "sandbox off: {sandbox_off}"
        );
        let game = environment(&fixture.log_text());
        for (name, value) in debug {
            assert_eq!(
                game.get(name).map(String::as_str),
                Some(value),
                "{name}, sandbox off: {sandbox_off}"
            );
        }
    }
}

#[test]
fn game_without_sandbox_that_ends_takes_what_it_left_running_with_it() {
    let fixture = Fixture::new();
    fixture.umu("setsid sleep 1000 & echo '[larp exited with code 0]'");
    let desktop = fixture.desktop();
    let name = game_entry(&fixture);
    let game = launch::start(&sandbox_off(&fixture), &desktop, |_| {}).expect("the start");
    let outcome = run_to_end(game);
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    assert_eq!(with_environment(&name), Vec::<u32>::new());
}

#[test]
#[ignore = "the launcher that the next test starts and kills"]
fn launcher() {
    let root = PathBuf::from(env::var_os(LAUNCHER_ROOT).expect("only a test starts this"));
    let fixture = Fixture::at(root);
    fixture.umu("sleep 1000");
    let game = launch::start(&fixture.silent(), &fixture.desktop(), |_| {}).expect("the start");
    thread::sleep(Duration::from_secs(600));
    drop(game);
}

#[test]
fn killed_launcher_takes_its_sandboxed_game_with_it() {
    let fixture = Fixture::new();
    let mut launcher = Command::new(env::current_exe().expect("the test knows its own file"))
        .args(["--exact", "start::launcher", "--ignored", "--nocapture"])
        .env(LAUNCHER_ROOT, &fixture.root)
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DBUS_SESSION_BUS_ADDRESS")
        .spawn()
        .expect("start the launcher");
    let namespace = sandbox_of(&fixture);
    let pid = Pid::from_raw(i32::try_from(launcher.id()).expect("a number")).expect("not 0");
    kill_process(pid, Signal::KILL).expect("kill the launcher");
    drop(launcher.wait());
    let killed = Instant::now();
    wait_until("the game ends", || in_namespace(&namespace).is_empty());
    assert!(
        killed.elapsed() < Duration::from_secs(5),
        "{:?}",
        killed.elapsed()
    );
    lock_frees(&fixture);
}

#[test]
#[ignore = "the launcher without the sandbox that the next test starts and kills"]
fn launcher_without_sandbox() {
    let root = PathBuf::from(env::var_os(LAUNCHER_ROOT).expect("only a test starts this"));
    let fixture = Fixture::at(root);
    fixture.umu("sleep 1000");
    let game =
        launch::start(&sandbox_off(&fixture), &fixture.desktop(), |_| {}).expect("the start");
    fs::write(fixture.path("run/started"), "").expect("say so");
    thread::sleep(Duration::from_secs(600));
    drop(game);
}

/// A game without the sandbox outlives a launcher that is killed; the next start must not put a
/// second game beside it on the same prefix and saves.
#[test]
fn killed_launcher_leaves_its_game_without_sandbox_the_only_one() {
    let fixture = Fixture::new();
    let mut launcher = Command::new(env::current_exe().expect("the test knows its own file"))
        .args(["--exact", "start::launcher_without_sandbox", "--ignored"])
        .env(LAUNCHER_ROOT, &fixture.root)
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DBUS_SESSION_BUS_ADDRESS")
        .spawn()
        .expect("start the launcher");
    wait_until("the game runs", || fixture.path("run/started").exists());
    let pid = Pid::from_raw(i32::try_from(launcher.id()).expect("a number")).expect("not 0");
    kill_process(pid, Signal::KILL).expect("kill the launcher");
    drop(launcher.wait());
    let name = game_entry(&fixture);
    let left = with_environment(&name);
    let holder = launch::holder(&fixture.data()).expect("ask the locks");
    let second = launch::start(&sandbox_off(&fixture), &fixture.desktop(), |_| {});
    let second_started = second.is_ok();
    if let Ok(game) = second {
        game.stop().expect("the stop");
        drop(game.wait());
    }
    // The person ends the game that lost its launcher, with what it starts meanwhile.
    wait_until("the game ends", || {
        let running = with_environment(&name);
        for &process in &running {
            if let Some(pid) = i32::try_from(process).ok().and_then(Pid::from_raw) {
                // One that ended meanwhile is no matter.
                let _ = kill_process(pid, Signal::KILL);
            }
        }
        running.is_empty()
    });
    assert!(!left.is_empty(), "the game outlives its killed launcher");
    assert!(!second_started, "a second game started beside the first");
    assert_eq!(holder, Some(launch::Holder::Game));
    lock_frees(&fixture);
}

#[test]
fn the_game_reads_sdl3_beside_larp_and_never_writes_it() {
    let fixture = Fixture::new();
    let dll = fixture.path("data/tools/.setup/larp/1/bin/SDL3.dll");
    fixture.umu(&format!(
        "cat '{}'; echo; echo changed >> '{}' 2>&1; echo '[larp exited with code 0]'",
        dll.display(),
        dll.display()
    ));
    let start = fixture.silent();
    let Isolation::Sandbox(fence) = &start.isolation else {
        panic!("a sandbox");
    };
    assert!(
        fence.read_only.contains(&fixture.path("data/tools")),
        "{:?}",
        fence.read_only
    );
    let ro = start
        .variables
        .get(OsStr::new("PRESSURE_VESSEL_FILESYSTEMS_RO"))
        .and_then(|value| value.to_str())
        .expect("the read-only folders");
    assert!(
        ro.split(':')
            .any(|folder| Path::new(folder) == fixture.path("data/tools")),
        "{ro}"
    );

    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    let log = fixture.log_text();
    assert!(log.starts_with("SDL3 controllers\n"), "{log}");
    assert!(log.contains("Read-only file system"), "{log}");
    assert_eq!(
        fs::read_to_string(&dll).expect("read SDL3.dll"),
        "SDL3 controllers"
    );
}

/// The desktop's variables and the start's own, and nothing else of the launcher's: the switches
/// and the Proton page's extra variables reach a start without the sandbox as they reach a
/// sandboxed one.
#[test]
fn a_start_without_sandbox_gets_the_desktops_and_the_starts_variables_alone() {
    let fixture = Fixture::new();
    fixture.umu("env | sort");
    let mut settings = Settings::default();
    settings.sandbox_off = true;
    settings.sound = false;
    settings.hdr = true;
    settings
        .extra_variables
        .insert("WAYLANDDRV_RAWINPUT".to_owned(), "1".to_owned());
    let preset = [Setting::new("LARP_FRAME_RATE", "40").expect("on the table")];
    let start = fixture.plan(&settings, None, &preset).expect("a start");
    let home = fixture.path("home");
    let runtime = fixture.path("run");
    let mut desktop = fixture.desktop();
    desktop.environment = [
        ("HOME", home.to_str().expect("Unicode")),
        ("PATH", "/usr/bin:/bin"),
        ("USER", "person"),
        ("LOGNAME", "person"),
        ("DISPLAY", ":77"),
        ("XAUTHORITY", "/run/user/1000/xauth"),
        ("XDG_RUNTIME_DIR", runtime.to_str().expect("Unicode")),
        ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/user/1000/bus"),
        ("WAYLAND_DISPLAY", "wayland-0"),
        // The folder of the sound server, as PulseAudio's own programs look for it.
        ("PULSE_RUNTIME_PATH", "/run/user/1000/pulse"),
        ("LANG", "de_DE.UTF-8"),
        ("LC_TIME", "de_DE.UTF-8"),
        ("TZ", ":Europe/Berlin"),
        // None of these is on a list of SixStar's.
        ("PROTON_ENABLE_HDR", "0"),
        (
            "VK_ICD_FILENAMES",
            "/usr/share/vulkan/icd.d/radeon_icd.json",
        ),
        ("LARP_INPUT_SCRIPT", "Z:\\route-from-the-shell.txt"),
        ("DXVK_HUD", "fps"),
        ("LD_PRELOAD", "/tmp/x.so"),
        ("API_TOKEN", "a secret"),
    ]
    .into_iter()
    .map(|(name, value)| (OsString::from(name), OsString::from(value)))
    .collect();
    let outcome = run_to_end(launch::start(&start, &desktop, |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    let mut expected: BTreeMap<String, String> = start
        .variables
        .iter()
        .map(|(name, value)| {
            (
                name.to_str().expect("a Unicode name").to_owned(),
                value.to_str().expect("a Unicode value").to_owned(),
            )
        })
        .collect();
    for (name, value) in [
        ("HOME", home.to_str().expect("Unicode")),
        ("PATH", "/usr/bin:/bin"),
        ("USER", "person"),
        ("LOGNAME", "person"),
        ("DISPLAY", ":77"),
        ("XAUTHORITY", "/run/user/1000/xauth"),
        ("XDG_RUNTIME_DIR", runtime.to_str().expect("Unicode")),
        ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/user/1000/bus"),
        ("WAYLAND_DISPLAY", "wayland-0"),
        ("PULSE_RUNTIME_PATH", "/run/user/1000/pulse"),
        ("LANG", "de_DE.UTF-8"),
        ("LC_TIME", "de_DE.UTF-8"),
        ("TZ", ":Europe/Berlin"),
    ] {
        expected.insert(name.to_owned(), value.to_owned());
    }
    let mut game = environment(&fixture.log_text());
    assert!(
        game.remove("SIXSTAR_RUN")
            .is_some_and(|value| !value.is_empty()),
        "the launcher's mark"
    );
    for (name, value) in [
        ("WAYLANDDRV_RAWINPUT", "1"),
        ("PROTON_ENABLE_HDR", "1"),
        ("DXVK_HDR", "1"),
        ("LARP_HDR", "1"),
    ] {
        assert_eq!(game.get(name).map(String::as_str), Some(value), "{name}");
    }
    assert_eq!(game.get("LARP_FRAME_RATE"), None, "the cap goes by file");
    let settings_file =
        std::fs::read_to_string(fixture.path("data/game/data/00000000/settings.ini"))
            .expect("read the settings file");
    assert!(
        settings_file.contains("frame_rate = 40\n"),
        "{settings_file}"
    );
    assert_eq!(game, expected);
    for name in [
        "VK_ICD_FILENAMES",
        "LARP_INPUT_SCRIPT",
        "DXVK_HUD",
        "LD_PRELOAD",
        "API_TOKEN",
    ] {
        assert!(!game.contains_key(name), "{name} crossed");
    }
}

/// Steam Input's flag and pad-hiding lists reach a game without the sandbox too, other `SDL_*`
/// names stay out, and a value the start itself sets wins over the launcher's.
#[test]
fn steam_pad_hiding_variables_reach_a_start_without_the_sandbox_and_a_start_value_wins() {
    let fixture = Fixture::new();
    fixture.umu("env | sort");
    let mut settings = Settings::default();
    settings.sandbox_off = true;
    settings.sound = false;
    let mut start = fixture.plan(&settings, None, &[]).expect("a start");
    start.variables.insert(
        OsString::from("SDL_GAMECONTROLLER_IGNORE_DEVICES"),
        OsString::from("0x1234/0x5678"),
    );
    let home = fixture.path("home");
    let mut desktop = fixture.desktop();
    desktop.environment = [
        ("HOME", home.to_str().expect("Unicode")),
        ("PATH", "/usr/bin:/bin"),
        ("LANG", "de_DE.UTF-8"),
        ("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", "1"),
        ("SDL_GAMECONTROLLER_IGNORE_DEVICES", "0x045e/0x02ea"),
        ("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT", "0x28de/0x11ff"),
        ("SDL_VIDEODRIVER", "wayland"),
        (
            "SDL_GAMECONTROLLERCONFIG",
            "03000000000000000000000000000000,pad,a:b0,",
        ),
        ("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXTRA", "0x1111/0x2222"),
    ]
    .into_iter()
    .map(|(name, value)| (OsString::from(name), OsString::from(value)))
    .collect();
    let outcome = run_to_end(launch::start(&start, &desktop, |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    let mut expected: BTreeMap<String, String> = start
        .variables
        .iter()
        .map(|(name, value)| {
            (
                name.to_str().expect("a Unicode name").to_owned(),
                value.to_str().expect("a Unicode value").to_owned(),
            )
        })
        .collect();
    for (name, value) in [
        ("HOME", home.to_str().expect("Unicode").to_owned()),
        ("PATH", "/usr/bin:/bin".to_owned()),
        ("LANG", "de_DE.UTF-8".to_owned()),
        (
            "SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD",
            "1".to_owned(),
        ),
        (
            "SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT",
            "0x28de/0x11ff".to_owned(),
        ),
    ] {
        expected.insert(name.to_owned(), value);
    }
    let mut game = environment(&fixture.log_text());
    assert!(
        game.remove("SIXSTAR_RUN")
            .is_some_and(|value| !value.is_empty()),
        "the launcher's mark"
    );
    assert_eq!(game, expected);
}

/// Steam Input's flag reaches a game without the sandbox whenever the launcher holds it, and its
/// two pad-hiding lists reach it only while the flag is set; every other `SDL_*` name stays out.
#[test]
fn steam_pad_lists_reach_a_start_without_the_sandbox_only_while_the_flag_is_set() {
    let lists = [
        ("SDL_GAMECONTROLLER_IGNORE_DEVICES", "0x045e/0x02ea"),
        ("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT", "0x28de/0x11ff"),
    ];
    for flag in [None, Some("0"), Some(""), Some("1")] {
        let fixture = Fixture::new();
        fixture.umu("env | sort");
        let mut settings = Settings::default();
        settings.sandbox_off = true;
        settings.sound = false;
        let start = fixture.plan(&settings, None, &[]).expect("a start");
        let home = fixture.path("home");
        let mut desktop = fixture.desktop();
        let mut launcher = vec![
            ("HOME", home.to_str().expect("Unicode")),
            ("PATH", "/usr/bin:/bin"),
            ("LANG", "de_DE.UTF-8"),
            ("SDL_VIDEODRIVER", "wayland"),
            lists[0],
            lists[1],
        ];
        if let Some(flag) = flag {
            launcher.push(("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", flag));
        }
        desktop.environment = launcher
            .into_iter()
            .map(|(name, value)| (OsString::from(name), OsString::from(value)))
            .collect();
        let outcome = run_to_end(launch::start(&start, &desktop, |_| {}).expect("the start"));
        assert_eq!(outcome.ending.verdict, Verdict::Ended);
        let mut expected: BTreeMap<String, String> = start
            .variables
            .iter()
            .map(|(name, value)| {
                (
                    name.to_str().expect("a Unicode name").to_owned(),
                    value.to_str().expect("a Unicode value").to_owned(),
                )
            })
            .collect();
        for (name, value) in [
            ("HOME", home.to_str().expect("Unicode").to_owned()),
            ("PATH", "/usr/bin:/bin".to_owned()),
            ("LANG", "de_DE.UTF-8".to_owned()),
        ] {
            expected.insert(name.to_owned(), value);
        }
        if let Some(flag) = flag {
            expected.insert(
                "SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD".to_owned(),
                flag.to_owned(),
            );
            if !flag.is_empty() && flag != "0" {
                for (name, value) in lists {
                    expected.insert(name.to_owned(), value.to_owned());
                }
            }
        }
        let mut game = environment(&fixture.log_text());
        assert!(
            game.remove("SIXSTAR_RUN")
                .is_some_and(|value| !value.is_empty()),
            "the launcher's mark"
        );
        assert_eq!(game, expected, "{flag:?}");
    }
}

/// On X11 a start without the sandbox keeps the display it needs, asks for no Wayland driver and
/// needs no session bus.
#[test]
fn x11_start_without_sandbox_keeps_the_display_and_runs_without_a_session_bus() {
    let fixture = Fixture::new();
    fixture.umu("env | sort");
    let mut settings = Settings::default();
    settings.sandbox_off = true;
    settings.sound = false;
    let ready = fixture.ready();
    let joined = fixture.joined();
    let log = fixture.log();
    let start = launch::plan(&launch::Inputs {
        settings: &settings,
        card: None,
        preset: &[],
        ready: &ready,
        game: &joined,
        data_folder: &fixture.data(),
        log: &log,
        wayland: None,
        processors: crate::fixture::PROCESSORS,
        build: None,
    })
    .expect("a start");
    let home = fixture.path("home");
    let runtime = fixture.path("run");
    let mut desktop = fixture.desktop();
    desktop.environment = [
        ("HOME", home.to_str().expect("Unicode")),
        ("PATH", "/usr/bin:/bin"),
        ("DISPLAY", ":0"),
        ("XAUTHORITY", "/run/user/1000/xauth"),
        ("XDG_RUNTIME_DIR", runtime.to_str().expect("Unicode")),
        ("LC_ALL", "de_DE.UTF-8"),
        ("TZ", "Europe/Berlin"),
        ("PULSE_SERVER", "unix:/opt/pulse/native"),
        ("PROTON_ENABLE_HDR", "1"),
        (
            "VK_ICD_FILENAMES",
            "/usr/share/vulkan/icd.d/radeon_icd.json",
        ),
        ("LARP_INPUT_SCRIPT", "Z:\\route-from-the-shell.txt"),
    ]
    .into_iter()
    .map(|(name, value)| (OsString::from(name), OsString::from(value)))
    .collect();
    let outcome = run_to_end(launch::start(&start, &desktop, |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    let game = environment(&fixture.log_text());
    for (name, value) in [
        ("HOME", home.to_str().expect("Unicode")),
        ("PATH", "/usr/bin:/bin"),
        ("DISPLAY", ":0"),
        ("XAUTHORITY", "/run/user/1000/xauth"),
        ("XDG_RUNTIME_DIR", runtime.to_str().expect("Unicode")),
        ("LC_ALL", "de_DE.UTF-8"),
        ("TZ", "Europe/Berlin"),
        ("PULSE_SERVER", "unix:/opt/pulse/native"),
    ] {
        assert_eq!(game.get(name).map(String::as_str), Some(value), "{name}");
    }
    for name in [
        "DBUS_SESSION_BUS_ADDRESS",
        "WAYLAND_DISPLAY",
        "PROTON_ENABLE_WAYLAND",
        "PROTON_ENABLE_HDR",
        "VK_ICD_FILENAMES",
        "LARP_INPUT_SCRIPT",
    ] {
        assert!(!game.contains_key(name), "{name} crossed");
    }
}

fn quiet_settings() -> Settings {
    let mut settings = Settings::default();
    settings.sound = false;
    settings.sandbox_off = true;
    settings
}

/// G-f10: with the built-in Balanced preset and no person's change, larp gets no variable or
/// argument for any F10 option, and the three files hold the preset's values, so F10 can change
/// every one of them.
#[test]
fn g_f10_the_balanced_preset_goes_by_file_and_leaves_no_f10_variable() {
    use sixstar::engine::list::{CardMaker, Lists, Size};
    use sixstar::engine::preset::{Card as PresetCard, Computer, Launch};

    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let lists = Lists::open(&fixture.path("home/.config/sixstar"));
    let balanced = lists
        .current()
        .presets
        .iter()
        .find(|preset| preset.id == "balanced")
        .expect("the built-in list has Balanced");
    let computer = Computer {
        card: Some(PresetCard {
            name: "NVIDIA GeForce RTX 4070".into(),
            maker: Some(CardMaker::Nvidia),
            video_memory: Some(12 << 30),
        }),
        ram: Some(32 << 30),
        threads: Some(16),
        display: Some(Size {
            width: 1920,
            height: 1080,
        }),
    };
    let launch = Launch::new(
        Overrides::strict(),
        Some(balanced),
        &computer,
        &BTreeMap::new(),
    );
    assert_eq!(launch.unusable, []);
    let preset: Vec<Setting> = launch.settings.into_iter().map(|a| a.setting).collect();
    let start = fixture
        .plan(&quiet_settings(), None, &preset)
        .expect("a start");
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);

    assert_eq!(start.larp_arguments, Vec::<String>::new());
    for allowed in sixstar::engine::list::ALLOWED {
        if let Some(f10) = &allowed.f10 {
            assert!(
                !start.variables.contains_key(OsStr::new(allowed.name)),
                "{} must go by file",
                allowed.name
            );
            assert!(
                !start
                    .larp_arguments
                    .iter()
                    .any(|arg| arg.as_str() == allowed.name || arg.as_str() == f10.key),
                "{} must go by file",
                allowed.name
            );
        }
    }
    let title = fixture.path("data/game/data/00000000");
    assert_eq!(
        fs::read(title.join("settings.ini")).expect("read settings.ini"),
        b"[picture]\nresolution = 1920x1080\nframe_rate = 30\nupscaler = dlss\n\
          upscaler_mode = balanced\ntexture_detail = 1 level down\nframe_generation = off\n\
          reflex = boost\n"
    );
    assert_eq!(
        fs::read(title.join("menu_style.ini")).expect("read menu_style.ini"),
        b"console = series-s\ndisplay_mode = borderless\n"
    );
    assert!(
        !title.join("controls.ini").exists(),
        "a file that would be empty is not created"
    );
}

fn utf16le(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xFE];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

/// G-bytes: only the lines SixStar sets change. Comments, a comment behind a value, an unknown
/// key, CRLF line ends, a repeated key's earlier line and a UTF-16 `controls.ini` with its
/// bindings keep every byte.
#[test]
fn g_bytes_the_other_bytes_of_the_files_stay_as_they_were() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let title = fixture.path("data/game/data/00000000");
    fs::create_dir_all(&title).expect("make the title's folder");
    let settings_before = b"; my comment\r\n[picture]\r\ngamma = 5 ; behind a value\r\n\
        unknown_key = keep me\r\ngamma = 20\r\n";
    fs::write(title.join("settings.ini"), settings_before).expect("write settings.ini");
    let menu_before = b"; my note\r\nunknown = x\r\nstyle = classic\r\n";
    fs::write(title.join("menu_style.ini"), menu_before).expect("write menu_style.ini");
    let controls_before = "; my binds\r\njump = B\r\nsensitivity = 1 ; mine\r\n";
    fs::write(title.join("controls.ini"), utf16le(controls_before)).expect("write controls.ini");
    let record = fixture.path("data/save-store/00000000/graphics.json");
    fs::create_dir_all(record.parent().expect("a folder")).expect("make the record's folder");
    fs::write(
        &record,
        r#"{"version":1,"folders":{"game/data/00000000":{"gamma":"20","style":"classic"}}}"#,
    )
    .expect("write the record");
    let preset = [
        Setting::new("gamma", "12").expect("on the table"),
        Setting::new("LARP_RESOLUTION", "1920x1080").expect("on the table"),
        Setting::new("LARP_FRAME_RATE", "30").expect("on the table"),
        Setting::new("style", "new").expect("on the table"),
        Setting::new("sensitivity", "1.5").expect("on the table"),
    ];
    let start = fixture
        .plan(&quiet_settings(), None, &preset)
        .expect("a start");
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    assert_eq!(
        fs::read(title.join("settings.ini")).expect("read settings.ini"),
        b"; my comment\r\n[picture]\r\ngamma = 5 ; behind a value\r\n\
          unknown_key = keep me\r\ngamma = 12\r\nresolution = 1920x1080\r\n\
          frame_rate = 30\r\n"
    );
    assert_eq!(
        fs::read(title.join("menu_style.ini")).expect("read menu_style.ini"),
        b"; my note\r\nunknown = x\r\nstyle = new\r\n"
    );
    assert_eq!(
        fs::read(title.join("controls.ini")).expect("read controls.ini"),
        utf16le("; my binds\r\njump = B\r\nsensitivity = 1.50 ; mine\r\n")
    );
}

fn refused_link_start(fixture: &Fixture) -> String {
    let ran = fixture.path("data/game/umu-ran");
    fixture.umu(&format!("touch '{}'", ran.display()));
    let preset = [Setting::new("gamma", "12").expect("on the table")];
    let start = fixture
        .plan(&quiet_settings(), None, &preset)
        .expect("a start");
    let reason = match launch::start(&start, &fixture.desktop(), |_| {}) {
        Err(StartError::File { source, .. }) => source.to_string(),
        Err(other) => panic!("the start must refuse a link: {other:?}"),
        Ok(_) => panic!("the start succeeded over a link"),
    };
    assert!(!ran.exists(), "the game started");
    assert!(reason.to_lowercase().contains("link"), "{reason}");
    reason
}

fn outside_with_marker(fixture: &Fixture) -> PathBuf {
    let outside = fixture.path("outside");
    fs::create_dir_all(&outside).expect("make the outside folder");
    fs::write(outside.join("marker"), "untouched").expect("write the marker");
    outside
}

/// G-links: a link at the saves root, at the title's folder, at each of the three files or at each
/// temporary name refuses the start with a reason of its own, and its target is left as it was.
#[test]
fn g_links_a_link_left_by_the_game_refuses_the_start_and_leaves_its_target() {
    // A link at the save set's root, `game/data`.
    let fixture = Fixture::new();
    let outside = outside_with_marker(&fixture);
    let saves = fixture.path("data/game/data");
    fs::remove_dir_all(&saves).expect("take the saves root away");
    std::os::unix::fs::symlink(&outside, &saves).expect("link the saves root");
    refused_link_start(&fixture);
    assert_eq!(
        fs::read_to_string(outside.join("marker")).unwrap(),
        "untouched"
    );
    assert!(!outside.join("00000000").exists());

    // A link at the title's folder.
    let fixture = Fixture::new();
    let title = fixture.path("data/game/data/00000000");
    let outside = outside_with_marker(&fixture);
    fs::write(outside.join("settings.ini"), "outside").expect("write outside's file");
    std::os::unix::fs::symlink(&outside, &title).expect("link the title's folder");
    refused_link_start(&fixture);
    assert_eq!(
        fs::read_to_string(outside.join("settings.ini")).unwrap(),
        "outside"
    );
    assert_eq!(
        fs::read_to_string(outside.join("marker")).unwrap(),
        "untouched"
    );
    assert!(!outside.join("menu_style.ini").exists());
    assert!(!outside.join("controls.ini").exists());

    // A link at each of the three files.
    for name in ["settings.ini", "menu_style.ini", "controls.ini"] {
        let fixture = Fixture::new();
        let title = fixture.path("data/game/data/00000000");
        fs::create_dir_all(&title).expect("make the title's folder");
        let outside = outside_with_marker(&fixture);
        let target = outside.join(name);
        fs::write(&target, "outside").expect("write outside's file");
        std::os::unix::fs::symlink(&target, title.join(name)).expect("link the file");
        refused_link_start(&fixture);
        assert_eq!(fs::read_to_string(&target).unwrap(), "outside", "{name}");
        for other in ["settings.ini", "menu_style.ini", "controls.ini"] {
            if other != name {
                assert!(!title.join(other).exists(), "{other}");
            }
        }
        assert!(
            fs::symlink_metadata(title.join(name))
                .expect("the link stays")
                .file_type()
                .is_symlink(),
            "{name}"
        );
    }

    // A link at each temporary name.
    for temp in ["settings.ini.new", "menu_style.ini.new", "controls.ini.new"] {
        let fixture = Fixture::new();
        let title = fixture.path("data/game/data/00000000");
        fs::create_dir_all(&title).expect("make the title's folder");
        let outside = outside_with_marker(&fixture);
        let target = outside.join("target");
        fs::write(&target, "outside").expect("write outside's file");
        std::os::unix::fs::symlink(&target, title.join(temp)).expect("link the temporary name");
        refused_link_start(&fixture);
        assert_eq!(fs::read_to_string(&target).unwrap(), "outside", "{temp}");
        for name in ["settings.ini", "menu_style.ini", "controls.ini"] {
            assert!(!title.join(name).exists(), "{name}");
        }
        assert!(
            fs::symlink_metadata(title.join(temp))
                .expect("the link stays")
                .file_type()
                .is_symlink(),
            "{temp}"
        );
    }
}

/// G-cut: a temporary file a cut start leaves is replaced whole by the next, and a start that
/// stops between two files leaves each file whole; the next start loses no value.
#[test]
fn g_cut_a_cut_start_leaves_whole_files_and_the_next_loses_no_value() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let title = fixture.path("data/game/data/00000000");
    fs::create_dir_all(&title).expect("make the title's folder");
    // A start killed after making its first temporary file leaves a plain file there.
    fs::write(title.join("settings.ini.new"), b"cut off").expect("leave a temporary file");
    let first_preset = [Setting::new("gamma", "12").expect("on the table")];
    let first = fixture
        .plan(&quiet_settings(), None, &first_preset)
        .expect("a start");
    let outcome = run_to_end(launch::start(&first, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    let before = fs::read(title.join("settings.ini")).expect("read settings.ini");
    assert_eq!(before, b"[picture]\nframe_rate = 60\ngamma = 12\n");
    assert!(!title.join("settings.ini.new").exists());

    // A folder where a later temporary name belongs refuses the start before any file is
    // replaced; the file already there stays whole, and the next start writes it whole.
    let second_preset = [Setting::new("gamma", "15").expect("on the table")];
    let second = fixture
        .plan(&quiet_settings(), None, &second_preset)
        .expect("a start");
    fs::create_dir_all(title.join("menu_style.ini.new")).expect("block the second file");
    let refused = launch::start(&second, &fixture.desktop(), |_| {});
    assert!(
        matches!(refused, Err(StartError::File { .. })),
        "{refused:?}"
    );
    assert_eq!(
        fs::read(title.join("settings.ini")).expect("read settings.ini"),
        before
    );
    fs::remove_dir(title.join("menu_style.ini.new")).expect("clear the way");
    let third = fixture
        .plan(&quiet_settings(), None, &second_preset)
        .expect("a start");
    let outcome = run_to_end(launch::start(&third, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    assert_eq!(
        fs::read(title.join("settings.ini")).expect("read settings.ini"),
        b"[picture]\nframe_rate = 60\ngamma = 15\n"
    );
    assert!(!title.join("menu_style.ini").exists());
    assert!(!title.join("controls.ini").exists());
}

/// A file that cannot be read, or is over 1 MiB, refuses the start with its reason and stays as
/// it was; no new file replaces it.
#[test]
fn a_file_that_cannot_be_read_or_is_too_large_refuses_the_start_and_stays() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let ran = fixture.path("data/game/umu-ran");
    fixture.umu(&format!("touch '{}'", ran.display()));
    let title = fixture.path("data/game/data/00000000");
    fs::create_dir_all(&title).expect("make the title's folder");
    let big = vec![b';'; (1 << 20) + 1];
    fs::write(title.join("settings.ini"), &big).expect("write the big file");
    let start = fixture.plan(&quiet_settings(), None, &[]).expect("a start");
    let reason = match launch::start(&start, &fixture.desktop(), |_| {}) {
        Err(StartError::File { source, .. }) => source.to_string(),
        Err(other) => panic!("{other:?}"),
        Ok(_) => panic!("the start read an oversized file"),
    };
    assert!(reason.contains("larger than 1 MiB"), "{reason}");
    assert_eq!(
        fs::read(title.join("settings.ini")).expect("read the big file"),
        big
    );
    assert!(!ran.exists());

    if rustix::process::geteuid().is_root() {
        eprintln!("skipped: a root user reads any file");
        return;
    }
    let fixture = Fixture::new();
    let ran = fixture.path("data/game/umu-ran");
    fixture.umu(&format!("touch '{}'", ran.display()));
    let title = fixture.path("data/game/data/00000000");
    fs::create_dir_all(&title).expect("make the title's folder");
    let file = title.join("settings.ini");
    fs::write(&file, b"gamma = 5\n").expect("write the settings file");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).expect("lock the file");
    let start = fixture.plan(&quiet_settings(), None, &[]).expect("a start");
    let reason = match launch::start(&start, &fixture.desktop(), |_| {}) {
        Err(StartError::File { source, .. }) => source.to_string(),
        Err(other) => panic!("{other:?}"),
        Ok(_) => panic!("the start read a locked file"),
    };
    assert!(reason.contains("cannot be read"), "{reason}");
    assert!(!ran.exists());
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("unlock the file");
    assert_eq!(
        fs::read(&file).expect("read the settings file"),
        b"gamma = 5\n"
    );
    assert!(!title.join("menu_style.ini").exists());
    assert!(!title.join("controls.ini").exists());
}

/// U18-c: a preset that sets a file option leaves that option's line when the next preset sets
/// it no more; the line goes back to larp's default, or is removed from the other two files, and
/// nothing is left to ask about.
#[test]
fn changing_the_preset_returns_a_line_sixstar_wrote_to_larps_default() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let first_preset = [
        Setting::new("gamma", "12").expect("on the table"),
        Setting::new("LARP_RESOLUTION", "1920x1080").expect("on the table"),
        Setting::new("style", "new").expect("on the table"),
    ];
    let first = fixture
        .plan(&quiet_settings(), None, &first_preset)
        .expect("a start");
    let outcome = run_to_end(launch::start(&first, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    let title = fixture.path("data/game/data/00000000");
    assert_eq!(
        fs::read(title.join("settings.ini")).expect("read settings.ini"),
        b"[picture]\nresolution = 1920x1080\nframe_rate = 60\ngamma = 12\n"
    );
    assert_eq!(
        fs::read(title.join("menu_style.ini")).expect("read menu_style.ini"),
        b"style = new\n"
    );

    let second = fixture.plan(&quiet_settings(), None, &[]).expect("a start");
    let outcome =
        run_to_end(launch::start(&second, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    assert_eq!(
        fs::read(title.join("settings.ini")).expect("read settings.ini"),
        b"[picture]\nresolution = default\nframe_rate = 60\ngamma = default\n"
    );
    assert_eq!(
        fs::read(title.join("menu_style.ini")).expect("read menu_style.ini"),
        b""
    );
    let data_folder = fixture.data();
    let saves_root = fixture.path("data/game/data");
    let settings = quiet_settings();
    let target = launch::graphics::Target::new(&data_folder, &saves_root, 0, &settings, &[]);
    assert_eq!(target.open_changes().expect("open"), Vec::new());
}

/// U18-d: a file or the record changed after the plan read it refuses the start with its own
/// reason and nothing is written over it.
#[test]
fn a_file_or_record_changed_after_the_plan_refuses_the_start_before_writing() {
    let fixture = Fixture::new();
    let ran = fixture.path("data/game/umu-ran");
    fixture.umu(&format!("touch '{}'", ran.display()));
    let title = fixture.path("data/game/data/00000000");
    fs::create_dir_all(&title).expect("make the title's folder");
    fs::write(title.join("settings.ini"), b"gamma = 5\n").expect("write settings.ini");
    let preset = [Setting::new("gamma", "12").expect("on the table")];
    let start = fixture
        .plan(&quiet_settings(), None, &preset)
        .expect("a start");
    fs::write(title.join("settings.ini"), b"gamma = 6\n").expect("change the file after the plan");
    let reason = match launch::start(&start, &fixture.desktop(), |_| {}) {
        Err(StartError::File { source, .. }) => source.to_string(),
        other => panic!("the start must refuse a changed file: {other:?}"),
    };
    assert!(
        reason.contains("changed after the start was planned"),
        "{reason}"
    );
    assert_eq!(
        fs::read(title.join("settings.ini")).expect("read the changed settings.ini"),
        b"gamma = 6\n"
    );
    assert!(!title.join("menu_style.ini").exists());
    assert!(!title.join("controls.ini").exists());
    assert!(!ran.exists());

    let fixture = Fixture::new();
    let ran = fixture.path("data/game/umu-ran");
    fixture.umu(&format!("touch '{}'", ran.display()));
    let start = fixture
        .plan(&quiet_settings(), None, &preset)
        .expect("a start");
    let record = fixture.path("data/save-store/00000000/graphics.json");
    fs::create_dir_all(record.parent().expect("a folder")).expect("make the record's folder");
    fs::write(&record, r#"{"version":1,"folders":{}}"#).expect("change the record after the plan");
    let reason = match launch::start(&start, &fixture.desktop(), |_| {}) {
        Err(StartError::File { source, .. }) => source.to_string(),
        other => panic!("the start must refuse a changed record: {other:?}"),
    };
    assert!(
        reason.contains("changed after the start was planned"),
        "{reason}"
    );
    assert_eq!(
        fs::read_to_string(&record).expect("read the record"),
        r#"{"version":1,"folders":{}}"#
    );
    assert!(
        !fixture
            .path("data/game/data/00000000/settings.ini")
            .exists()
    );
    assert!(!ran.exists());
}

/// U18-c: a file whose bytes would stay the same is not written, and a file that would be empty
/// is not created.
#[test]
fn an_unchanged_start_writes_nothing_and_an_empty_file_is_not_created() {
    use std::os::unix::fs::MetadataExt;

    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let preset = [Setting::new("gamma", "12").expect("on the table")];
    let first = fixture
        .plan(&quiet_settings(), None, &preset)
        .expect("a start");
    let outcome = run_to_end(launch::start(&first, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    let title = fixture.path("data/game/data/00000000");
    assert!(title.join("settings.ini").is_file());
    assert!(!title.join("menu_style.ini").exists());
    assert!(!title.join("controls.ini").exists());
    let settings = title.join("settings.ini");
    let record = fixture.path("data/save-store/00000000/graphics.json");
    let settings_before = fs::metadata(&settings).expect("settings.ini's metadata");
    let record_before = fs::metadata(&record).expect("the record's metadata");
    let second = fixture
        .plan(&quiet_settings(), None, &preset)
        .expect("a start");
    let outcome =
        run_to_end(launch::start(&second, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    assert_eq!(
        fs::metadata(&settings)
            .expect("settings.ini's metadata")
            .ino(),
        settings_before.ino(),
        "settings.ini was written again"
    );
    assert_eq!(
        fs::metadata(&record).expect("the record's metadata").ino(),
        record_before.ino(),
        "the record was written again"
    );
    assert!(!title.join("menu_style.ini").exists());
    assert!(!title.join("controls.ini").exists());
}

/// larp's lines of a game in its world: 10 s at 60 and 40 frames a second, and the most of the
/// card's memory it used.
const WORLD_LINES: &str = "cat <<'LINE'
2026-12-14T21:00:00.000000Z  INFO larp_gpu::host: 61.0 fps, 16.4 ms/frame (1.0 ms), 520 draws/frame; dropped per frame: 0
2026-12-14T21:00:05.000000Z  INFO larp_gpu::host: 60.0 fps, 16.7 ms/frame (1.0 ms), 610 draws/frame; dropped per frame: 0
2026-12-14T21:00:05.000000Z  INFO larp_gpu::host: card memory, the system's count: the card's own in use 9626 MB of a budget of 20000 MB, 1
2026-12-14T21:00:10.000000Z  INFO larp_gpu::host: 40.0 fps, 25.0 ms/frame (1.0 ms), 610 draws/frame; dropped per frame: 0
[larp exited with code 0]
LINE";

fn recorded_larp(preset: Option<(&str, &str)>) -> history::Played {
    history::Played {
        build: history::BuildInfo {
            id: None,
            name: "larp".to_owned(),
            version: "v1.3.1".to_owned(),
        },
        preset: preset.map(|(id, name)| history::PresetInfo {
            id: Some(id.to_owned()),
            name: name.to_owned(),
        }),
        log: None,
    }
}

/// PA1-b: a game that ends by itself, one ended by Stop and one that crashes each keep their
/// full length in the history, none dropped or shortened.
#[test]
fn a_game_that_ends_by_itself_stopped_or_crashed_keeps_its_full_length_in_the_history() {
    let fixture = Fixture::new();
    let data = fixture.data_folder();
    let clock = FakeClock::new(1_700_000_000, true);
    let played = recorded_larp(Some(("high", "High")));
    let cases = [
        (
            "echo '[larp exited with code 0]'",
            history::Ending::ByItself,
        ),
        ("sleep 1000", history::Ending::Stopped),
        (
            "echo '[larp exited with code 5]'; exit 1",
            history::Ending::Crashed,
        ),
    ];
    for (index, (body, expected)) in cases.into_iter().enumerate() {
        fixture.umu(body);
        let mut game =
            launch::start(&fixture.silent(), &fixture.desktop(), |_| {}).expect("the start");
        let (run, error) = history::begin(&data, played.clone(), Box::new(clock.clone()));
        assert!(error.is_none(), "{error:?}");
        game.record(run);
        clock.advance(90);
        if expected == history::Ending::Stopped {
            game.stop().expect("the stop");
            drop(game.wait());
        } else {
            drop(run_to_end(game));
        }
        lock_frees(&fixture);
        let record = history::Record::open(&data).expect("open the history");
        let run = record.last().expect("the run");
        assert_eq!(run.ending, expected);
        assert_eq!(run.length, 90);
        assert_eq!(
            run.started,
            1_700_000_000 + 90 * u64::try_from(index).expect("a small index")
        );
        assert_eq!(run.build, played.build);
        assert_eq!(run.preset, played.preset);
        assert_eq!(run.average, None);
        fixture.remove_latest_log();
    }
    let record = history::Record::open(&data).expect("open the history");
    assert_eq!(record.runs().len(), 3);
    let lengths: Vec<u64> = record.runs().iter().map(|run| run.length).collect();
    assert_eq!(lengths, [90, 90, 90]);
    assert_eq!(record.total(), 270);
    assert_eq!(
        record.sessions().count(),
        0,
        "a run without larp's world figures stays out of the sessions"
    );
}

/// A run that reached its world keeps larp's average and lowest frames and video memory from the
/// same summary the after-game line shows, and counts as a session.
#[test]
fn a_history_run_that_reached_the_world_keeps_the_frames_and_video_memory() {
    let fixture = Fixture::new();
    let data = fixture.data_folder();
    fixture.umu(WORLD_LINES);
    let clock = FakeClock::new(1_700_100_000, true);
    let played = recorded_larp(Some(("very-high", "Very High")));
    let mut game = launch::start(&fixture.silent(), &fixture.desktop(), |_| {}).expect("the start");
    let (run, error) = history::begin(&data, played, Box::new(clock.clone()));
    assert!(error.is_none(), "{error:?}");
    game.record(run);
    clock.advance(45);
    let outcome = run_to_end(game);
    let summary = outcome.ran.as_ref().expect("larp's summary");
    assert_eq!(
        (summary.average, summary.lowest, summary.video_memory),
        (50.0, 40.0, Some(9626))
    );
    lock_frees(&fixture);
    let record = history::Record::open(&data).expect("open the history");
    let run = record.last().expect("the run");
    assert_eq!(run.length, 45);
    assert_eq!(run.ending, history::Ending::ByItself);
    assert_eq!(
        (run.average, run.lowest, run.video_memory),
        (Some(50.0), Some(40.0), Some(9626))
    );
    let sessions: Vec<&history::Run> = record.sessions().collect();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].length, 45);
    assert_eq!(record.total(), 45);
}

/// The launcher that [`a_killed_launcher_leaves_one_history_run_at_least_its_last_written_length`]
/// starts and kills: a game without the sandbox, with its history run kept by a clock handed in
/// that moves a minute on at once.
#[test]
#[ignore = "the launcher that the next history test starts and kills"]
fn history_launcher() {
    let root = PathBuf::from(env::var_os(LAUNCHER_ROOT).expect("only a test starts this"));
    let fixture = Fixture::at(root);
    let data = fixture.data_folder();
    fixture.umu("sleep 1000");
    let clock = FakeClock::new(1_700_200_000, true);
    let played = recorded_larp(Some(("high", "High")));
    let mut game =
        launch::start(&sandbox_off(&fixture), &fixture.desktop(), |_| {}).expect("the start");
    let (run, error) = history::begin(&data, played, Box::new(clock.clone()));
    assert!(error.is_none(), "the history's start: {error:?}");
    game.record(run);
    clock.advance(65);
    game.status();
    fs::write(fixture.path("run/started"), "").expect("say the entry is written");
    thread::sleep(Duration::from_secs(600));
    drop(game);
}

/// PA1-c: a game runs and its launcher is killed with SIGKILL after the first minute's entry was
/// written. The next opening shows one run at least its last written length, and the opening
/// after that still one.
#[test]
fn a_killed_launcher_leaves_one_history_run_at_least_its_last_written_length() {
    let fixture = Fixture::new();
    let mut launcher = Command::new(env::current_exe().expect("the test knows its own file"))
        .args([
            "--exact",
            "start::history_launcher",
            "--ignored",
            "--nocapture",
        ])
        .env(LAUNCHER_ROOT, &fixture.root)
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DBUS_SESSION_BUS_ADDRESS")
        .spawn()
        .expect("start the launcher");
    wait_until("the run's entry is written", || {
        fixture.path("run/started").exists()
    });
    let pid = Pid::from_raw(i32::try_from(launcher.id()).expect("a number")).expect("not 0");
    kill_process(pid, Signal::KILL).expect("kill the launcher");
    drop(launcher.wait());
    let data = fixture.data_folder();

    // The game lives on holding the lock: the next opening shows the one run, still running, at
    // its last written length.
    let name = game_entry(&fixture);
    let record = history::Record::open(&data).expect("open while the game runs");
    assert_eq!(record.runs().len(), 1);
    assert_eq!(
        record.last().map(|run| (run.length, run.ending)),
        Some((65, history::Ending::Running))
    );
    assert_eq!(record.total(), 65);

    // The game ends without its launcher; the next opening closes the run as cut off, once.
    let left = with_environment(&name);
    assert!(!left.is_empty(), "the game outlives its killed launcher");
    for &process in &left {
        if let Some(pid) = i32::try_from(process).ok().and_then(Pid::from_raw) {
            let _ = kill_process(pid, Signal::KILL);
        }
    }
    wait_until("the game ends", || with_environment(&name).is_empty());
    lock_frees(&fixture);
    let record = history::Record::open(&data).expect("open after the game ends");
    assert_eq!(record.runs().len(), 1);
    assert_eq!(
        record.last().map(|run| (run.length, run.ending)),
        Some((65, history::Ending::CutOff))
    );
    assert_eq!(record.total(), 65);
    let closed = fs::read(fixture.path("data/logs/sixstar-history.json")).expect("read the record");

    let again = history::Record::open(&data).expect("open again");
    assert_eq!(again.runs().len(), 1);
    assert_eq!(
        again.last().map(|run| (run.length, run.ending)),
        Some((65, history::Ending::CutOff))
    );
    assert_eq!(again.total(), 65);
    assert_eq!(
        fs::read(fixture.path("data/logs/sixstar-history.json")).expect("read the record"),
        closed
    );
}

/// With the lists off, a typed variable reaches the game inside the sandbox and without it, and
/// SixStar's own value stands for the variables it gives the game itself.
#[test]
fn with_the_lists_off_typed_variables_reach_the_game_inside_and_outside_the_sandbox() {
    for sandboxed in [true, false] {
        let fixture = Fixture::new();
        fixture.umu("env | sort");
        let mut settings = Settings::default();
        settings.sound = false;
        settings.lists_off = true;
        settings.sandbox_off = !sandboxed;
        for (name, value) in [
            ("EXTRA_FLAG", "on"),
            ("MANGOHUD", "1"),
            ("VK_ICD_FILENAMES", "/tmp/icd.json"),
            ("HOME", "/tmp/fake-home"),
            ("WAYLAND_DISPLAY", "wayland-99"),
            ("XDG_RUNTIME_DIR", "/tmp/fake-run"),
            ("WINEPREFIX", "/tmp/fake-prefix"),
            ("LARP_DATA_DIR", "Z:\\tmp\\fake-data"),
            ("PRESSURE_VESSEL_FILESYSTEMS_RW", "/"),
        ] {
            settings
                .extra_variables
                .insert(name.to_owned(), value.to_owned());
        }
        let start = fixture.plan(&settings, None, &[]).expect("a start");
        let game = launch::start(&start, &fixture.desktop(), |_| {}).expect("the start");
        let outcome = run_to_end(game);
        assert_eq!(
            outcome.ending.verdict,
            Verdict::Ended,
            "sandboxed={sandboxed}"
        );
        let mut actual = environment(&fixture.log_text());
        actual.remove("SIXSTAR_RUN");
        assert_eq!(
            actual.get("EXTRA_FLAG").map(String::as_str),
            Some("on"),
            "sandboxed={sandboxed}"
        );
        assert_eq!(
            actual.get("MANGOHUD").map(String::as_str),
            Some("1"),
            "sandboxed={sandboxed}"
        );
        assert_eq!(
            actual.get("VK_ICD_FILENAMES").map(String::as_str),
            Some("/tmp/icd.json"),
            "sandboxed={sandboxed}"
        );
        // SixStar's own values stand where the typed ones name the same variable.
        let prefix = fixture.path("data/game/prefix").display().to_string();
        assert_eq!(
            actual.get("WINEPREFIX").map(String::as_str),
            Some(prefix.as_str()),
            "sandboxed={sandboxed}"
        );
        let data = crate::fixture::win(&fixture.path("data/game/data"));
        assert_eq!(
            actual.get("LARP_DATA_DIR").map(String::as_str),
            Some(data.as_str()),
            "sandboxed={sandboxed}"
        );
        let writable = actual
            .get("PRESSURE_VESSEL_FILESYSTEMS_RW")
            .expect("the writable folders");
        assert!(writable.contains(&fixture.path("data/game").display().to_string()));
        if sandboxed {
            let home = fixture.path("data/game/home").display().to_string();
            assert_eq!(actual.get("HOME").map(String::as_str), Some(home.as_str()));
            assert_eq!(
                actual.get("WAYLAND_DISPLAY").map(String::as_str),
                Some("wayland-0")
            );
            let runtime = format!("/run/user/{}", rustix::process::getuid().as_raw());
            assert_eq!(
                actual.get("XDG_RUNTIME_DIR").map(String::as_str),
                Some(runtime.as_str())
            );
        } else {
            let home = fixture.path("home").display().to_string();
            assert_eq!(actual.get("HOME").map(String::as_str), Some(home.as_str()));
            assert_eq!(actual.get("WAYLAND_DISPLAY"), None);
            assert_eq!(actual.get("XDG_RUNTIME_DIR"), None);
        }
        assert_eq!(
            start.let_through.variables,
            ["EXTRA_FLAG", "MANGOHUD", "VK_ICD_FILENAMES"]
        );
        for taken in [
            "HOME",
            "WAYLAND_DISPLAY",
            "XDG_RUNTIME_DIR",
            "WINEPREFIX",
            "LARP_DATA_DIR",
            "PRESSURE_VESSEL_FILESYSTEMS_RW",
        ] {
            assert!(
                start.let_through.taken.iter().any(|name| name == taken),
                "{taken} is not named as taken by SixStar"
            );
        }
        // The run log opens with the switch's line.
        let log = fixture.log_text();
        let first = log.lines().next().unwrap_or_default();
        assert!(
            first.starts_with("sixstar: lists off, let through: "),
            "{first}"
        );
        assert!(
            first.contains("variables EXTRA_FLAG, MANGOHUD, VK_ICD_FILENAMES"),
            "{first}"
        );
        assert!(first.contains("taken by SixStar"), "{first}");
    }
}

/// With the lists on, the same typed entry is left out of the start and named, and the start runs.
#[test]
fn with_the_lists_on_a_typed_variable_off_the_table_is_left_out_and_named() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let mut settings = Settings::default();
    settings.sound = false;
    settings
        .extra_variables
        .insert("EXTRA_FLAG".to_owned(), "on".to_owned());
    let start = fixture.plan(&settings, None, &[]).expect("a start");
    assert!(
        !start
            .variables
            .contains_key(std::ffi::OsStr::new("EXTRA_FLAG"))
    );
    assert_eq!(start.left_out.len(), 1, "{:?}", start.left_out);
    assert_eq!(start.left_out[0].name, "EXTRA_FLAG");
    assert_eq!(
        start.left_out[0].why,
        sixstar::engine::list::Fault::UnknownSetting("EXTRA_FLAG".to_owned()).to_string()
    );
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    assert!(
        !fixture
            .log_text()
            .starts_with("sixstar: lists off, let through:"),
        "{}",
        fixture.log_text()
    );
}

/// With the lists off, a key the table lacks reaches larp's files under its section, a known key
/// takes a value outside the table, and with the lists back on the line SixStar wrote goes away.
#[test]
fn with_the_lists_off_custom_settings_reach_larps_files_and_come_back_out() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let mut settings = quiet_settings();
    settings.sandbox_off = false;
    settings.lists_off = true;
    let overrides = Overrides::of(&settings);
    // A line the person's own file already holds with the custom row's value.
    let title = fixture.path("data/game/data/00000000");
    fs::create_dir_all(&title).expect("make the title folder");
    fs::write(
        title.join("settings.ini"),
        "[picture]\nperson_key = 7\nreplaced_key = old\n",
    )
    .expect("write the person's settings");
    let preset = [
        overrides
            .setting("foo_picture", "1", Some(Destination::Picture))
            .expect("a custom picture key"),
        overrides
            .setting("person_key", "7", Some(Destination::Picture))
            .expect("a key the person's file has"),
        overrides
            .setting("replaced_key", "new", Some(Destination::Picture))
            .expect("a key the person's file has another value for"),
        overrides
            .setting("foo_semi", "a;b", Some(Destination::Picture))
            .expect("a quoted custom picture key"),
        overrides
            .setting("foo_untested", "two words", Some(Destination::Untested))
            .expect("a custom untested key"),
        overrides
            .setting("foo_menu", "new", Some(Destination::MenuStyle))
            .expect("a custom menu key"),
        overrides
            .setting("foo_controls", "5", Some(Destination::Controls))
            .expect("a custom controls key"),
        overrides.setting("gamma", "999", None).expect("any value"),
    ];
    let start = fixture.plan(&settings, None, &preset).expect("a start");
    assert_eq!(
        start.let_through.settings,
        [
            "picture/foo_picture",
            "picture/person_key",
            "picture/replaced_key",
            "picture/foo_semi",
            "untested/foo_untested",
            "menu/foo_menu",
            "controls/foo_controls",
            "gamma",
        ]
    );
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    let settings_ini = fs::read_to_string(title.join("settings.ini")).expect("settings.ini");
    assert!(settings_ini.contains("[picture]\n"), "{settings_ini}");
    assert_eq!(
        settings_ini
            .lines()
            .filter(|line| *line == "person_key = 7")
            .count(),
        1,
        "the person's line was duplicated or changed: {settings_ini}"
    );
    assert!(
        settings_ini
            .lines()
            .any(|line| line == "replaced_key = new"),
        "{settings_ini}"
    );
    assert!(
        settings_ini.lines().any(|line| line == "foo_picture = 1"),
        "{settings_ini}"
    );
    assert!(
        settings_ini
            .lines()
            .any(|line| line == "foo_semi = \"a;b\""),
        "{settings_ini}"
    );
    assert!(
        settings_ini
            .lines()
            .any(|line| line == "foo_untested = two words"),
        "{settings_ini}"
    );
    assert!(
        settings_ini.lines().any(|line| line == "gamma = 999"),
        "{settings_ini}"
    );
    // The untested key sits under its own section.
    let untested = settings_ini
        .find("[untested]")
        .expect("an untested section");
    let untested_line = settings_ini
        .find("foo_untested = two words")
        .expect("the untested line");
    assert!(untested_line > untested, "{settings_ini}");
    let menu = fs::read_to_string(title.join("menu_style.ini")).expect("menu_style.ini");
    assert!(menu.lines().any(|line| line == "foo_menu = new"), "{menu}");
    let controls = fs::read_to_string(title.join("controls.ini")).expect("controls.ini");
    assert!(
        controls.lines().any(|line| line == "foo_controls = 5"),
        "{controls}"
    );

    // With the lists back on, the custom lines SixStar wrote go back and the table's own value
    // stays where it was left alone; nothing custom is written anew.
    settings.lists_off = false;
    let start = fixture.plan(&settings, None, &[]).expect("a start");
    assert_eq!(start.let_through.settings, [] as [String; 0]);
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    let settings_ini = fs::read_to_string(title.join("settings.ini")).expect("settings.ini");
    assert!(!settings_ini.contains("foo_picture"), "{settings_ini}");
    assert!(!settings_ini.contains("foo_semi"), "{settings_ini}");
    assert!(!settings_ini.contains("foo_untested"), "{settings_ini}");
    assert!(
        settings_ini.lines().any(|line| line == "gamma = default"),
        "an out-of-table value SixStar wrote goes back to larp's default: {settings_ini}"
    );
    assert!(
        !settings_ini.lines().any(|line| line == "gamma = 999"),
        "the switch-off start left SixStar's out-of-table value behind: {settings_ini}"
    );
    assert!(
        settings_ini.lines().any(|line| line == "person_key = 7"),
        "a line SixStar never wrote stays: {settings_ini}"
    );
    assert!(
        settings_ini
            .lines()
            .any(|line| line == "replaced_key = old"),
        "the value larp's file held before SixStar wrote it is put back: {settings_ini}"
    );
    assert!(
        !settings_ini
            .lines()
            .any(|line| line == "replaced_key = new"),
        "{settings_ini}"
    );
    let menu = fs::read_to_string(title.join("menu_style.ini")).unwrap_or_default();
    assert!(!menu.contains("foo_menu"), "{menu}");
    let controls = fs::read_to_string(title.join("controls.ini")).unwrap_or_default();
    assert!(!controls.contains("foo_controls"), "{controls}");
}
