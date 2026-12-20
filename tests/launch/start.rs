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
use sixstar::engine::list::Setting;
use sixstar::engine::sandbox;
use sixstar::engine::state::{ExtraFolder as PickedFolder, Settings};
use sixstar::engine::watch::{Crash, Verdict};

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
    let again = launch::start(&start, &fixture.desktop(), |_| {}).expect("a start after the end");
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
    assert_eq!(start.larp_arguments, ["--console", "series-s"]);
    assert!(
        !start.batch_text.contains("default"),
        "{}",
        start.batch_text
    );
    for (name, value) in &start.variables {
        for hidden in ["gamma", "style", "LARP_RESOLUTION", "LARP_FRAME_GENERATION"] {
            assert_ne!(name.to_str(), Some(hidden), "{name:?}");
        }
        assert_ne!(value.to_str(), Some("default"), "{name:?}");
    }
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    let game = environment(&fixture.log_text());
    for hidden in ["gamma", "style", "LARP_RESOLUTION", "LARP_FRAME_GENERATION"] {
        assert_eq!(game.get(hidden), None, "{hidden}");
    }
    assert_eq!(game.get("PROTON_LOG").map(String::as_str), Some("1"));
    assert_eq!(game.get("LARP_FRAME_RATE").map(String::as_str), Some("60"));
    assert!(game.values().all(|value| value.as_str() != "default"));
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
    // The person ends the game that lost its launcher.
    for &process in &left {
        if let Some(pid) = i32::try_from(process).ok().and_then(Pid::from_raw) {
            // One that ended meanwhile is no matter.
            let _ = kill_process(pid, Signal::KILL);
        }
    }
    wait_until("the game ends", || with_environment(&name).is_empty());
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
        ("LARP_FRAME_RATE", "40"),
        ("WAYLANDDRV_RAWINPUT", "1"),
        ("PROTON_ENABLE_HDR", "1"),
        ("DXVK_HDR", "1"),
        ("LARP_HDR", "1"),
    ] {
        assert_eq!(game.get(name).map(String::as_str), Some(value), "{name}");
    }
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
