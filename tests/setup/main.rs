//! Drives `engine::setup` on the makers' real files. These tests download about 1 GB once into the
//! folder `SIXSTAR_REAL_DATA` names and start Proton in the sandbox, so they run only by name.

#![cfg(target_os = "linux")]

use std::fs::{self, File};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use sixstar::engine::fetch::Cancel;
use sixstar::engine::list::Lists;
use sixstar::engine::setup::{self, Event, Files, Host, Ready};
use sixstar::engine::state;
use sixstar::engine::update::Updates;

/// The data folder of these runs, kept between them; a folder beside it stands in for the home.
const REAL_DATA: &str = "SIXSTAR_REAL_DATA";

fn data() -> PathBuf {
    PathBuf::from(std::env::var_os(REAL_DATA).expect("SIXSTAR_REAL_DATA names a folder"))
}

/// What a start needs from the list the program is built with, as `--play` reads it.
fn files(host: &Host) -> Files {
    let lists = Lists::open(&host.config);
    let updates =
        Updates::start(lists, &host.config, None, false, |_| {}).expect("the update thread");
    Files::for_start(
        &updates,
        None,
        &state::Proton::tested(),
        &state::Sources::default(),
    )
    .expect("the files of the list")
}

/// The data folder as the launcher judges it before writing into it, against a stand-in game
/// beside it.
fn judged(data: &Path, host: &Host) -> state::DataFolder {
    let game = data.with_extension("game");
    fs::create_dir_all(&game).expect("make the stand-in game folder");
    let exe = game.join("game.exe");
    fs::write(&exe, b"MZ").expect("write the stand-in exe");
    let mut settings = state::Settings::load(&host.config).settings;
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

fn host(data: &Path) -> Host {
    let home = data.with_extension("home");
    fs::create_dir_all(home.join(".config/sixstar")).expect("make the stand-in home");
    Host {
        config: home.join(".config/sixstar"),
        person_home: home,
    }
}

#[expect(
    clippy::use_debug,
    reason = "a run by hand reads what the setup reported, as the engine gives it"
)]
fn prepare(data: &Path) -> Ready {
    let started = Instant::now();
    let host = host(data);
    let judged = judged(data, &host);
    let ready = setup::prepare(
        &judged,
        &files(&host),
        &host,
        &Cancel::default(),
        &mut |event| {
            if !matches!(event, Event::Fetching { .. }) {
                eprintln!("{:.1} s {event:?}", started.elapsed().as_secs_f64());
            }
        },
    )
    .expect("the setup");
    eprintln!(
        "ready after {:.2} s: {ready:#?}",
        started.elapsed().as_secs_f64()
    );
    ready
}

#[test]
#[ignore = "downloads about 1 GB from the makers' hosts and starts Proton in the sandbox"]
fn the_real_files_are_set_up() {
    prepare(&data());
}

/// Builds the stand-in for larp, and a link to it as larp's folder of links holds `larp.exe`.
fn windows_probe(folder: &Path) -> PathBuf {
    fs::create_dir_all(folder.join("linked")).expect("make the probe's folder");
    let exe = folder.join("windows_probe.exe");
    let built = Command::new("rustc")
        .args([
            "--edition",
            "2024",
            "--target",
            "x86_64-pc-windows-gnu",
            "-o",
        ])
        .arg(&exe)
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/setup/windows_probe.rs"))
        .status()
        .expect("start rustc");
    assert!(built.success(), "rustc: {built}");
    let linked = folder.join("linked/windows_probe.exe");
    if fs::symlink_metadata(&linked).is_err() {
        symlink("../windows_probe.exe", &linked).expect("link the probe");
    }
    linked
}

fn windows_path(path: &Path) -> String {
    format!(
        "Z:{}",
        path.to_str().expect("a Unicode path").replace('/', "\\")
    )
}

/// umu's real release on the placed runtime, with the sandbox's network off: the probe for the
/// network fails at once, the runtime is taken as set up, and the program starts.
#[test]
#[ignore = "starts Proton and a Windows program of the test's own in the sandbox"]
fn a_start_without_network_reaches_the_program_without_waiting() {
    let data = data();
    let ready = prepare(&data);
    let probe = windows_probe(&ready.game.join("probe"));
    let answer = ready.game.join("probe/answer.txt");
    if let Err(error) = fs::remove_file(&answer) {
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound, "{error}");
    }
    // larp's release starts larp the same way: `umu-run cmd /c <batch file>`.
    let batch = ready.game.join("probe/start.cmd");
    fs::write(
        &batch,
        format!(
            "@echo off\r\n\"{}\" \"{}\" \"a b\"\r\nexit /b %errorlevel%\r\n",
            windows_path(&probe),
            windows_path(&answer)
        ),
    )
    .expect("write the batch file");
    let log = data.with_extension("probe.log");
    let mut sandbox = ready.sandbox(
        &host(&data),
        vec!["cmd".into(), "/c".into(), windows_path(&batch).into()],
    );
    sandbox.environment.push(("UMU_LOG".into(), "debug".into()));
    let started = Instant::now();
    let running = sandbox
        .start(File::create(&log).expect("make the log"))
        .expect("start the sandbox");
    let status = loop {
        if let Some(status) = running.try_wait() {
            break status.expect("the end of the sandbox");
        }
        if started.elapsed() > Duration::from_secs(120) {
            running.stop().expect("stop the sandbox");
            panic!(
                "no end after 120 s: {}",
                fs::read_to_string(&log).unwrap_or_default()
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let elapsed = started.elapsed();
    let said = fs::read_to_string(&log).expect("read the log");
    eprintln!("ended after {:.2} s with {status}", elapsed.as_secs_f64());
    assert!(status.success(), "{status}: {said}");
    let answer = fs::read_to_string(&answer).expect("the probe's answer");
    eprintln!("{answer}");
    assert!(
        answer.contains(&format!("exe {}", windows_path(&probe))),
        "{answer}"
    );
    assert!(answer.contains("arguments a b"), "{answer}");
    assert!(said.contains("Network is unreachable"), "{said}");
    assert!(!said.contains("Request timed out"), "{said}");
    assert!(elapsed < Duration::from_secs(30), "{elapsed:?}");
}
