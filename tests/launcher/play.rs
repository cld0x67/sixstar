//! Play gets the game ready, starts it and Stop ends it, all beside the window. A test hands in a
//! setup of its own, which brings nothing over a network and lays out a finished data folder whose
//! umu is a script of the test's: the stand-in for larp. What the setup and the stand-in do lies in
//! the person's home of the test, `setup.txt` and `stand-in.sh`.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use sixstar::engine::audio::{Reach, Way};
use sixstar::engine::builds;
use sixstar::engine::fetch::{Cancel, FetchError, Progress as Fetched, Step as FetchStep};
use sixstar::engine::hardware::Maker;
use sixstar::engine::launch::{self, Desktop, Game, Isolation, Start};
use sixstar::engine::list::{Accepted, Fault, Lists};
use sixstar::engine::mods::Tools;
use sixstar::engine::sandbox::Devices;
use sixstar::engine::setup::{
    Event as Setup, Files, Host, Kept, Part, Planned, Proton, Ready, Reset, SetupError,
};
use sixstar::engine::state::history;
use sixstar::engine::state::{DataFolder, Profile, Section, Settings, SourcePart, State};
use sixstar::engine::update::{self, Checked, Updates};
use sixstar::ui::{Access, Event, Getting, Page, Phase, Progress, Running, Screen, Stage, Step};

#[path = "saves.rs"]
mod saves;

use crate::trees::{Kind, Trees};
use crate::{FakeCheck, Home, Run, Setup as Parts};

const R15: &str = "The game is already running. Stop it first.";
const D9: &str = "The game was started outside this window. Close the game first.";
const G7: &str = "Stopped. Press Play to resume.";
const A5: &str = "Game sound can't reach your speakers.";
const B12: &str = "Your desktop can't restrict the game's window, so the game can read the \
                   clipboard or record the screen.";
const BREACH_TAKEN: &str = "The game was stopped because a keyboard, mouse or \
                            other new device took a controller's place.";
const PADS_UNWATCHED: &str = "The game started without controllers because \
                              they couldn't be watched.";
const JOYSTICK: [&str; 1] = ["ID_INPUT_JOYSTICK=1"];
const PAD: &str = "pci0000:00/usb1/1-2/1-2:1.0/input/input20";
const PAD_ID: (&str, &str) = ("045e", "02ea");
const KEYBOARD_DEVICE: &str = "pci0000:00/usb1/1-3/1-3:1.0/input/input31";
const KEYBOARD_ID: (&str, &str) = ("046d", "c31c");
const R21: &str = "Can't give the game the network in this version yet.";
const D3: &str = "The data folder can't be in or around the game folder. Choose a different one \
                  in Settings.";
const J5: &str = "The game files are inside SixStar's data folder. Move the game somewhere else, \
                  or choose a different data folder in Settings.";
const D12: &str = "Can't write the game's log. Free some space, or choose a different data folder \
                   in Settings.";
const WINECFG_OPEN: &str = "winecfg is open. Close it to play.";
const C12: &str = "The sandbox needs a Wayland session. Log in to one, or turn the sandbox off in \
                   Settings > Proton.";
const A6: &str = "Can't open your microphone, so the game can't hear you.";
const FAULT: &str = "Internal error. Send the report from Logs.";
const DATA_FOLDER_FILE: &str = "The data folder is a file. Choose a different one in Settings.";
const DATA_FOLDER_UNOPENED: &str =
    "Can't open the data folder. Choose a different one in Settings.";
/// What an empty data folder needs for the built-in list's files, downloaded and unpacked:
/// 919963378 B of downloads (910467743 B of five archives and the 9495635 B cabinet), five times
/// the five archives' 910467743 B unpacked, and the shader compiler's 4753904 B taken out of its
/// cabinet.
const SPACE_FOR_THE_FIRST_START: u64 = 919_963_378 + 5 * 910_467_743 + 4_753_904;

/// larp's lines as its log holds them, after `tests/watch/larp.rs`.
const QUEUED_200: &str = "2026-12-13T09:00:00.000000Z  INFO larp_gpu::pipeline::make: pipelines: \
                          those of the title's creations in earlier runs are queued listed=200 \
                          queued=200";
const MAKING_118: &str = "2026-12-13T09:00:01.000000Z  INFO larp_gpu::host: 59.8 fps, 16.7 \
                          ms/frame, 3 draws/frame; dropped per frame: 0 without a host pipeline \
                          (118 being made), 0 indirect executions";
const ALL_MADE: &str = "2026-12-13T09:00:02.000000Z  INFO larp_gpu::pipeline::make: pipelines: \
                        every queued one is made, the title gets its input made=200";
const PRESENTING: &str = "2026-12-13T09:00:02.000000Z  INFO larp_gpu::host: swap chain: \
                          presenting to a window width=1920 height=1080";

/// A stand-in that prepares 200 shaders, holds the queued count until the test has seen it in
/// `seen`, then says 82 of them are made, then makes the rest and shows pictures once the test
/// allows it in `go`, and runs until it is stopped.
fn shaders_then_pictures(home: &Home) -> String {
    let seen = home.root.join("seen");
    let go = home.root.join("go");
    format!(
        "cat <<'LINE'\n{QUEUED_200}\nLINE\nwhile [ ! -e '{}' ]; do sleep 0.05; done\ncat \
         <<'LINE'\n{MAKING_118}\nLINE\nwhile [ ! -e '{}' ]; do sleep 0.05; done\ncat \
         <<'LINE'\n{ALL_MADE}\n{PRESENTING}\nLINE\nexec sleep 600",
        seen.display(),
        go.display()
    )
}

pub(crate) fn say(home: &Home, file: &str, text: &str) {
    fs::write(home.root.join(file), text).expect("write what the stand-ins do");
}

fn heard(host_home: &Path, file: &str) -> String {
    fs::read_to_string(host_home.join(file))
        .unwrap_or_default()
        .trim()
        .to_owned()
}

/// The fake setup: a plan of two downloads and the Windows folder, larp at 41% first, then what
/// `setup.txt` says, then a finished data folder as `tests/launch/fixture.rs` lays one out.
fn prepared(
    data: &DataFolder,
    files: &Files,
    host: &Host,
    cancel: &Cancel,
    report: &mut dyn FnMut(Setup),
) -> Result<Ready, SetupError> {
    fs::write(
        host.person_home.join("prepared"),
        data.path().as_os_str().as_encoded_bytes(),
    )
    .expect("note the setup");
    fs::write(
        host.person_home.join("larp-addresses"),
        files.larp.addresses.join("\n"),
    )
    .expect("note the larp addresses");
    fs::write(
        host.person_home.join("sdl3-addresses"),
        files.sdl3.addresses.join("\n"),
    )
    .expect("note the sdl3 addresses");
    fs::write(
        host.person_home.join("larp-size"),
        files.larp.size.to_string(),
    )
    .expect("note the larp size");
    fs::write(
        host.person_home.join("sdl3-size"),
        files.sdl3.size.to_string(),
    )
    .expect("note the sdl3 size");
    report(Setup::Plan(vec![
        Planned {
            part: Part::Larp,
            version: "v1.3.1".to_owned(),
            is_here: false,
            download: 2_000_000,
            size: 2_000_000,
        },
        Planned {
            part: Part::Proton,
            version: "GE-Proton11-17".to_owned(),
            is_here: false,
            download: 1_000_000,
            size: 1_000_000,
        },
        Planned {
            part: Part::WindowsFolder,
            version: String::new(),
            is_here: false,
            download: 0,
            size: 0,
        },
    ]));
    let larp = |done| Setup::Fetching {
        part: Part::Larp,
        progress: Fetched {
            step: FetchStep::Downloading,
            done,
            total: 2_000_000,
        },
    };
    report(larp(820_000));
    let offline = || FetchError::NoConnection {
        address: "https://mirror.example/list/x".to_owned(),
        detail: "no route".to_owned(),
    };
    match heard(&host.person_home, "setup.txt").as_str() {
        "wait" => {
            while !cancel.is_cancelled() {
                thread::sleep(Duration::from_millis(20));
            }
            return Err(SetupError::Cancelled);
        }
        "offline" => {
            return Err(SetupError::Offline {
                missing: 3_000_000,
                source: offline(),
            });
        }
        "unreachable" => {
            return Err(SetupError::Fetch {
                part: Part::Proton,
                version: "GE-Proton11-17".to_owned(),
                source: offline(),
            });
        }
        "proton-failed" => {
            return Err(SetupError::ProtonFailed {
                log: data.path().join("logs/sixstar-setup.log"),
                status: Some(1),
                last_lines: Vec::new(),
            });
        }
        _ => {}
    }
    report(Setup::Done { part: Part::Larp });
    report(Setup::Done { part: Part::Proton });
    report(Setup::Preparing {
        part: Part::WindowsFolder,
    });
    report(Setup::Done {
        part: Part::WindowsFolder,
    });
    let ready = lay_out(data.path(), host);
    if heard(&host.person_home, "setup.txt") == "no-logs" {
        let logs = data.path().join("logs");
        fs::remove_dir_all(&logs).expect("clear the logs folder");
        fs::write(&logs, "in the way").expect("put a file where the logs go");
    }
    Ok(ready)
}

/// The larp folder the fake setup lays out, named as the real setup names it for the built-in
/// list's larp and `SDL3.dll`.
pub(crate) const LARP_SETUP: &str = "tools/.setup/larp/v1.3.1+3.4.22";

/// A finished data folder, with umu the stand-in of `stand-in.sh`.
fn lay_out(data: &Path, host: &Host) -> Ready {
    for folder in [
        "game/prefix",
        "game/data",
        "game/cache/larp",
        "game/umu",
        "logs",
    ] {
        fs::create_dir_all(data.join(folder)).expect("make a folder of the setup");
    }
    for folder in [
        format!("{LARP_SETUP}/bin/shader-replace"),
        format!("{LARP_SETUP}/bin/fsr"),
        "tools/proton/P/files/lib/wine/x86_64-windows".to_owned(),
        "tools/umu/1".to_owned(),
    ] {
        fs::create_dir_all(data.join(folder)).expect("make a folder of the setup");
    }
    for (file, content) in [
        (format!("{LARP_SETUP}/bin/larp.exe"), "MZ".to_owned()),
        (format!("{LARP_SETUP}/bin/SDL3.dll"), "SDL3".to_owned()),
        ("tools/proton/P/proton".to_owned(), "#!/bin/sh\n".to_owned()),
    ] {
        fs::write(data.join(file), content).expect("write a file of the setup");
    }
    let body = match heard(&host.person_home, "stand-in.sh") {
        body if body.is_empty() => "exit 0".to_owned(),
        body => body,
    };
    let umu = data.join("tools/umu/1/umu-run");
    fs::write(&umu, format!("#!/bin/sh\n{body}\n")).expect("write the stand-in");
    fs::set_permissions(&umu, fs::Permissions::from_mode(0o755)).expect("make it a program");
    Ready {
        game: data.join("game"),
        read_only: vec![data.join("tools")],
        larp_exe: data.join(format!("{LARP_SETUP}/bin/larp.exe")),
        proton: data.join("tools/proton/P"),
        umu_run: umu,
        umu_folders: data.join("game/umu"),
        prefix: data.join("game/prefix"),
        saves: data.join("game/data"),
        caches: data.join("game/cache/larp"),
        tools: Tools::find(data).expect("the tools folder"),
    }
}

/// The game's start as the window makes it, with a sound that `reach.txt` in the home says is
/// lost until it says `back`, or a microphone that says `mic-lost` until `mic-back`.
fn started(
    start: &Start,
    desktop: &Desktop,
    mut told: Box<dyn FnMut(Reach) + Send>,
) -> Result<Game, launch::StartError> {
    let home = desktop.host.person_home.clone();
    let lost = heard(&home, "reach.txt");
    let reach = match lost.as_str() {
        "lost" => Some((Way::Speakers, "back")),
        "mic-lost" => Some((Way::Microphone, "mic-back")),
        _ => None,
    };
    if let Some((way, back)) = reach {
        thread::spawn(move || {
            told(Reach {
                way,
                reached: false,
            });
            while heard(&home, "reach.txt") != back {
                thread::sleep(Duration::from_millis(20));
            }
            told(Reach { way, reached: true });
        });
        return launch::start(start, desktop, |_| {});
    }
    launch::start(start, desktop, told)
}

/// Starts the game and checks the stored resolution the settings table refuses is left out and
/// named, and reaches no environment.
fn started_without_a_refused_resolution(
    start: &Start,
    desktop: &Desktop,
    told: Box<dyn FnMut(Reach) + Send>,
) -> Result<Game, launch::StartError> {
    assert!(!start.variables.contains_key(OsStr::new("LARP_RESOLUTION")));
    assert_eq!(start.left_out.len(), 1, "{:?}", start.left_out);
    assert_eq!(start.left_out[0].name, "LARP_RESOLUTION");
    assert_eq!(
        start.left_out[0].why,
        Fault::Value {
            name: "LARP_RESOLUTION",
            value: "1x1".to_owned(),
        }
        .to_string()
    );
    started(start, desktop, told)
}

/// The device trees a start takes its pads from, in the person's home.
fn devices_in(home: &Path) -> Devices {
    let root = home.join("devices");
    Devices {
        dev: root.join("dev"),
        udev: root.join("udev/data"),
        sys: root.join("sys"),
    }
}

/// Starts as `started` does, with the pads from the fake device trees in the person's home.
fn started_with_trees(
    start: &Start,
    desktop: &Desktop,
    told: Box<dyn FnMut(Reach) + Send>,
) -> Result<Game, launch::StartError> {
    let mut start = start.clone();
    if let Isolation::Sandbox(fence) = &mut start.isolation
        && fence.controllers.is_some()
    {
        fence.controllers = Some(devices_in(&desktop.host.person_home));
    }
    started(&start, desktop, told)
}

/// A reset that lays the Windows folder out anew, or waits for `go` when `setup.txt` says `wait`.
fn reset(
    data: &DataFolder,
    files: &Files,
    host: &Host,
    cancel: &Cancel,
    report: &mut dyn FnMut(Setup),
) -> Result<Reset, SetupError> {
    fs::write(host.person_home.join("reset"), b"asked").expect("note the reset");
    if heard(&host.person_home, "setup.txt") == "wait" {
        while !host.person_home.join("go").exists() && !cancel.is_cancelled() {
            thread::sleep(Duration::from_millis(20));
        }
    }
    let ready = prepared(data, files, host, cancel, report)?;
    Ok(Reset {
        kept: vec![
            (Kept::Saves, ready.saves.clone()),
            (Kept::GameSettings, ready.saves.clone()),
            (Kept::ShaderCaches, ready.caches.clone()),
        ],
        ready,
    })
}

/// [`reset`], with the Proton it was given noted in `reset-proton`.
fn reset_noting_the_proton(
    data: &DataFolder,
    files: &Files,
    host: &Host,
    cancel: &Cancel,
    report: &mut dyn FnMut(Setup),
) -> Result<Reset, SetupError> {
    let proton = match &files.proton {
        Proton::Installed(path) => path.display().to_string(),
        Proton::Download(_) => "the tested one".to_owned(),
    };
    fs::write(host.person_home.join("reset-proton"), proton).expect("note the Proton");
    reset(data, files, host, cancel, report)
}

/// winecfg's window, open until `go` lies in the home.
#[expect(
    clippy::unnecessary_wraps,
    reason = "it stands in for `setup::winecfg`, whose signature it takes"
)]
fn winecfg(
    data: &DataFolder,
    _files: &Files,
    host: &Host,
    wayland: Option<&Path>,
    cancel: &Cancel,
    report: &mut dyn FnMut(Setup),
) -> Result<(), SetupError> {
    fs::write(
        host.person_home.join("winecfg"),
        wayland.map_or_else(
            || b"none".to_vec(),
            |wayland| wayland.as_os_str().as_encoded_bytes().to_vec(),
        ),
    )
    .expect("note winecfg");
    lay_out(data.path(), host);
    report(Setup::Done {
        part: Part::WindowsFolder,
    });
    while !host.person_home.join("go").exists() && !cancel.is_cancelled() {
        thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

pub(crate) fn parts() -> Parts {
    Parts {
        prepare: prepared,
        reset,
        winecfg,
        start: started,
        ..Parts::default()
    }
}

/// A person who picked a game folder and its exe, with the sandbox off so that the stand-in runs
/// without one, and nothing of the computer's sound used.
pub(crate) fn picked(home: &Home) -> Settings {
    let mut settings = Settings::default();
    settings.game_folder = Some(home.game_folder("my-game"));
    settings.game_exe = Some(home.exe("my-game/game.exe"));
    settings.sandbox_off = true;
    settings.sound = false;
    settings.daily_update_check = false;
    settings
}

pub(crate) fn keep(home: &Home, settings: &Settings) {
    settings
        .save(&home.folders().config)
        .expect("save the settings");
}

pub(crate) fn ready(run: &mut Run) -> Screen {
    run.until("ready to play", |screen| screen.stage == Stage::Ready)
}

/// What a running game's screen says, without the moment it started.
fn now(screen: &Screen) -> (Phase, Vec<String>) {
    match &screen.stage {
        Stage::Running(running) => (running.phase, running.lines.clone()),
        other => panic!("no game runs: {other:?}"),
    }
}

pub(crate) fn running(run: &mut Run, phase: Phase) -> Screen {
    run.until(
        &format!("running, {phase:?}"),
        |screen| matches!(&screen.stage, Stage::Running(running) if running.phase == phase),
    )
}

fn run_log(home: &Home) -> String {
    fs::read_to_string(home.folders().data.join("logs/sixstar-run-000001.log")).unwrap_or_default()
}

/// A compositor that hangs up on everyone, as `tests/launch/fixture.rs` has one.
fn wayland(home: &Home) -> PathBuf {
    fs::create_dir_all(home.root.join("run")).expect("make the session's folder");
    let socket = home.root.join("run/wayland-0");
    let listener = UnixListener::bind(&socket).expect("listen");
    thread::spawn(move || while listener.accept().is_ok() {});
    socket
}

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

fn add_personal_sources(settings: &mut Settings) {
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
}

/// Runs the window's Play once and reads the files the preparation got.
fn prepared_notes(home: &Home) -> (Vec<String>, Vec<String>, u64, u64) {
    let text =
        |file: &str| fs::read_to_string(home.root.join(file)).expect("the preparation's file");
    (
        text("larp-addresses").lines().map(str::to_owned).collect(),
        text("sdl3-addresses").lines().map(str::to_owned).collect(),
        text("larp-size").parse().expect("the larp size"),
        text("sdl3-size").parse().expect("the sdl3 size"),
    )
}

#[test]
fn play_gets_ready_with_the_persons_source_addresses_before_the_lists() {
    let home = Home::new("play-sources");
    let mut settings = picked(&home);
    add_personal_sources(&mut settings);
    keep(&home, &settings);
    say(&home, "setup.txt", "");
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    run.until("the game ended", |screen| screen.stage == Stage::Closed);

    let list = Lists::open(&home.folders().config).current().clone();
    let larp = list.larp.first().expect("a larp").file.clone();
    let sdl3 = list.sdl3.files.first().expect("an sdl3").clone();
    let addresses =
        fs::read_to_string(home.root.join("larp-addresses")).expect("the larp addresses");
    let mut lines = addresses.lines();
    for address in PERSONAL_LARP {
        assert_eq!(lines.next(), Some(address));
    }
    let rest: Vec<&str> = lines.collect();
    assert_eq!(
        rest,
        larp.addresses
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
    );
    assert!(
        rest.iter().any(|address| address
            .starts_with("https://git.larpcity.xyz/larpcity/larp/releases/download/v1.3.1/")),
        "{addresses}"
    );
    let sdl3_addresses =
        fs::read_to_string(home.root.join("sdl3-addresses")).expect("the sdl3 addresses");
    let mut sdl3_lines = sdl3_addresses.lines();
    for address in PERSONAL_SDL3 {
        assert_eq!(sdl3_lines.next(), Some(address));
    }
    assert_eq!(
        sdl3_lines.collect::<Vec<_>>(),
        sdl3.addresses
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        fs::read_to_string(home.root.join("larp-size"))
            .expect("the larp size")
            .parse::<u64>()
            .expect("a number"),
        larp.size
    );
    assert_eq!(
        fs::read_to_string(home.root.join("sdl3-size"))
            .expect("the sdl3 size")
            .parse::<u64>()
            .expect("a number"),
        sdl3.size
    );
}

#[test]
fn clearing_personal_sources_changes_the_plans_play_gets_ready_with_not_the_sizes() {
    let home = Home::new("play-sources-cleared");
    let mut settings = picked(&home);
    add_personal_sources(&mut settings);
    keep(&home, &settings);
    say(&home, "setup.txt", "");
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    run.until("the game ended", |screen| screen.stage == Stage::Closed);
    let (with_larp, with_sdl3, larp_size, sdl3_size) = prepared_notes(&home);
    drop(run);

    let mut cleared = Settings::load(&home.folders().config).settings;
    cleared.reset(Section::Sources);
    cleared
        .save(&home.folders().config)
        .expect("save the cleared settings");
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    run.until("the game ended", |screen| screen.stage == Stage::Closed);
    let (without_larp, without_sdl3, larp_size_without, sdl3_size_without) = prepared_notes(&home);
    assert_eq!(
        (larp_size, sdl3_size),
        (larp_size_without, sdl3_size_without)
    );
    assert_eq!(
        with_larp[..2]
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        PERSONAL_LARP
    );
    assert_eq!(
        with_sdl3[..2]
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        PERSONAL_SDL3
    );
    assert_eq!(
        with_larp[PERSONAL_LARP.len()..],
        without_larp[..],
        "{with_larp:?}"
    );
    assert_eq!(
        with_sdl3[PERSONAL_SDL3.len()..],
        without_sdl3[..],
        "{with_sdl3:?}"
    );
    assert_ne!(with_larp, without_larp);
    assert_ne!(with_sdl3, without_sdl3);
}

/// C3-a: the list names each part with its version and its share, G0 says what the first start
/// downloads, and the system check judged the space for the downloads still to come.
#[test]
fn play_gets_each_part_ready_with_its_version_and_share() {
    let home = Home::new("play-getting");
    keep(&home, &picked(&home));
    say(&home, "setup.txt", "wait");
    let check = FakeCheck::default();
    let mut run = Run::start_with(&home, &check, parts());
    ready(&mut run);
    assert_eq!(
        check.asked().last().map(|needs| needs.to_download),
        Some(SPACE_FOR_THE_FIRST_START)
    );

    run.handle(Event::Play);
    let shown = run.until("larp under way", |screen| {
        matches!(&screen.stage, Stage::Getting(getting)
            if getting.steps.first().is_some_and(|step| step.progress != Progress::Waiting))
    });
    let step = |name: &str, progress| Step {
        name: name.to_owned(),
        progress,
    };
    let Stage::Getting(Getting { share, left, steps }) = &shown.stage else {
        panic!("{:?}", shown.stage);
    };
    assert_eq!(
        *steps,
        [
            step(
                "larp v1.3.1",
                Progress::Active {
                    done: 820_000,
                    total: 2_000_000
                }
            ),
            step("Proton GE-Proton11-17", Progress::Waiting),
            step("Windows folder", Progress::Waiting),
        ]
    );
    // 0.82 of the 3 MB are there.
    assert!((150..300).contains(share), "{share}");
    assert!(left.is_some(), "how long it takes until the game shows");
    run.handle(Event::CancelGetting);
    run.until("stopped", |screen| {
        screen.stage == Stage::Failed(G7.to_owned())
    });
}

/// A first setup in the order the engine works: each part is fetched on its own, larp's folder is
/// only finished once `SDL3.dll` is there, and the Windows folder comes last.
#[expect(
    clippy::unnecessary_wraps,
    reason = "`Parts::prepare` takes a setup that can fail"
)]
fn prepared_part_by_part(
    data: &DataFolder,
    _files: &Files,
    host: &Host,
    _cancel: &Cancel,
    report: &mut dyn FnMut(Setup),
) -> Result<Ready, SetupError> {
    const PARTS: [(Part, u64); 3] = [
        (Part::Larp, 2_000_000),
        (Part::Proton, 90_000_000),
        (Part::ControllerSupport, 1_000_000),
    ];
    let planned = |part, download| Planned {
        part,
        version: "1".to_owned(),
        is_here: false,
        download,
        size: download,
    };
    report(Setup::Plan(
        PARTS
            .into_iter()
            .chain([(Part::WindowsFolder, 0)])
            .map(|(part, bytes)| planned(part, bytes))
            .collect(),
    ));
    // Slow enough for the window to show every one of them.
    let pause = || thread::sleep(Duration::from_millis(60));
    for (part, bytes) in PARTS {
        for (step, done, total) in [
            (FetchStep::Downloading, bytes / 2, bytes),
            (FetchStep::Downloading, bytes, bytes),
            (FetchStep::Checking, bytes, bytes),
            (FetchStep::Unpacking, bytes, 3 * bytes),
            (FetchStep::Unpacking, 3 * bytes, 3 * bytes),
        ] {
            report(Setup::Fetching {
                part,
                progress: Fetched { step, done, total },
            });
            pause();
        }
        report(Setup::Fetched { part });
        pause();
    }
    for part in [Part::Larp, Part::Proton, Part::ControllerSupport] {
        report(Setup::Done { part });
        pause();
    }
    report(Setup::Preparing {
        part: Part::WindowsFolder,
    });
    pause();
    report(Setup::Done {
        part: Part::WindowsFolder,
    });
    pause();
    Ok(lay_out(data.path(), host))
}

/// The bar shows the whole work: over several downloads it only grows and is full only once
/// nothing is left. The one part under way is the one that is worked on, never one that waits for
/// the others with its files in place.
#[test]
fn the_bar_fills_once_and_names_the_part_that_is_worked_on() {
    let home = Home::new("play-whole-share");
    keep(&home, &picked(&home));
    let setup = Parts {
        prepare: prepared_part_by_part,
        ..parts()
    };
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    ready(&mut run);
    let seen = std::cell::RefCell::new(Vec::<Getting>::new());
    run.handle(Event::Play);
    run.until("the game's processes run", |screen| {
        if let Stage::Getting(getting) = &screen.stage {
            seen.borrow_mut().push(getting.clone());
        }
        matches!(screen.stage, Stage::Running(_))
    });
    let seen = seen.into_inner();

    let mut last = 0;
    let mut worked_on: Vec<String> = Vec::new();
    for getting in &seen {
        assert!(getting.share >= last, "{} after {last}", getting.share);
        last = getting.share;
        let something_left = getting
            .steps
            .iter()
            .any(|step| step.progress != Progress::Done);
        assert!(
            !something_left || getting.share < Getting::ALL_DONE,
            "full with work left: {getting:?}"
        );
        let under_way: Vec<&Step> = getting
            .steps
            .iter()
            .filter(|step| !matches!(step.progress, Progress::Waiting | Progress::Done))
            .collect();
        assert!(under_way.len() <= 1, "{:?}", getting.steps);
        if let [step] = under_way.as_slice()
            && worked_on.last() != Some(&step.name)
        {
            worked_on.push(step.name.clone());
        }
    }
    assert_eq!(
        worked_on,
        ["larp 1", "Proton 1", "Controller support", "Windows folder"]
    );
    assert_eq!(last, Getting::ALL_DONE);
    // Proton is nearly all of it: its download alone moves the bar most of the way.
    let share_at = |part: &str| {
        seen.iter()
            .find(|getting| {
                getting
                    .steps
                    .iter()
                    .any(|step| step.name == part && step.progress != Progress::Waiting)
            })
            .map(|getting| getting.share)
            .expect("the part was worked on")
    };
    assert!(share_at("Proton 1") < 600 && share_at("Controller support") > 850);
}

/// The setup after a cancel: larp is there from the first try, Proton's download goes on.
#[expect(
    clippy::unnecessary_wraps,
    reason = "`Parts::prepare` takes a setup that can fail"
)]
fn prepared_from_an_earlier_try(
    data: &DataFolder,
    _files: &Files,
    host: &Host,
    _cancel: &Cancel,
    report: &mut dyn FnMut(Setup),
) -> Result<Ready, SetupError> {
    let planned = |part, download, size| Planned {
        part,
        version: "1".to_owned(),
        is_here: part == Part::Larp,
        download,
        size,
    };
    report(Setup::Plan(vec![
        planned(Part::Larp, 0, 2_000_000),
        planned(Part::Proton, 90_000_000, 90_000_000),
        planned(Part::WindowsFolder, 0, 0),
    ]));
    thread::sleep(Duration::from_millis(60));
    report(Setup::Fetching {
        part: Part::Proton,
        progress: Fetched {
            step: FetchStep::Downloading,
            done: 55_000_000,
            total: 90_000_000,
        },
    });
    thread::sleep(Duration::from_millis(60));
    for part in [Part::Larp, Part::Proton, Part::WindowsFolder] {
        report(Setup::Done { part });
    }
    Ok(lay_out(data.path(), host))
}

/// A part an earlier, cancelled setup installed counts as done from the first moment; what is made
/// at the end, and never downloaded, does not.
#[test]
fn a_part_that_is_installed_shows_as_done_from_the_start() {
    let home = Home::new("play-after-cancel");
    keep(&home, &picked(&home));
    let setup = Parts {
        prepare: prepared_from_an_earlier_try,
        ..parts()
    };
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    ready(&mut run);
    run.handle(Event::Play);
    let shown = run.until(
        "the parts are listed",
        |screen| matches!(&screen.stage, Stage::Getting(getting) if !getting.steps.is_empty()),
    );
    let Stage::Getting(getting) = &shown.stage else {
        panic!("{:?}", shown.stage);
    };
    let progress: Vec<Progress> = getting.steps.iter().map(|step| step.progress).collect();
    let [larp, proton, folder] = progress.as_slice() else {
        panic!("{progress:?}");
    };
    assert_eq!(*larp, Progress::Done);
    // The window may see the plan alone, or Proton's download with it.
    assert!(
        matches!(proton, Progress::Waiting | Progress::Active { .. }),
        "{proton:?}"
    );
    assert_eq!(*folder, Progress::Waiting);
    // Proton's 55 of 90 MB are here at most, and larp is none of this setup's work.
    assert!(getting.share < 600, "{}", getting.share);
    run.until("the game's processes run", |screen| {
        matches!(screen.stage, Stage::Running(_))
    });
}

/// C3-b: Cancel ends the downloads within a second and Play goes on; each failure says its
/// sentence.
#[test]
fn cancel_stops_the_downloads_within_a_second_and_play_goes_on() {
    let home = Home::new("play-cancel");
    keep(&home, &picked(&home));
    say(&home, "setup.txt", "wait");
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    run.until("getting ready", |screen| {
        matches!(screen.stage, Stage::Getting(_))
    });
    let asked = Instant::now();
    run.handle(Event::CancelGetting);
    run.until("stopped", |screen| {
        screen.stage == Stage::Failed(G7.to_owned())
    });
    assert!(
        asked.elapsed() < Duration::from_secs(1),
        "{:?}",
        asked.elapsed()
    );

    // Play again goes on: the setup is asked again and the game starts.
    say(&home, "setup.txt", "");
    fs::remove_file(home.root.join("prepared")).expect("forget the first setup");
    run.handle(Event::Play);
    run.until("the game ended", |screen| screen.stage == Stage::Closed);
    assert!(home.root.join("prepared").exists());

    for (setup, sentence) in [
        (
            "offline",
            "You're offline. The game needs a 3\u{a0}MB download first.",
        ),
        (
            "unreachable",
            "mirror.example is unreachable. Check your network.",
        ),
        (
            "proton-failed",
            "Proton didn't start. Open Logs to see why, or pick a different Proton in Settings.",
        ),
        ("no-logs", D12),
    ] {
        say(&home, "setup.txt", setup);
        run.saves_read();
        run.handle(Event::Play);
        let shown = run.until(sentence, |screen| {
            screen.stage == Stage::Failed(sentence.to_owned())
        });
        assert_eq!(shown.stage, Stage::Failed(sentence.to_owned()), "{setup}");
        if setup == "no-logs" {
            let logs = home.folders().data.join("logs");
            fs::remove_file(&logs).expect("take the file away");
            fs::create_dir_all(&logs).expect("give the logs their folder back");
        }
    }
}

/// C3-c, C3-d, C3-e, C3-m: Play joins the game folder, starts the game with the preset the person
/// chose for this display, says R1, then the shaders as a share of the most seen, then R4, A5 while
/// the sound is lost; Stop says R7 until the game has ended, then R8. The start is recorded once
/// the game has started.
#[test]
fn play_starts_the_game_and_stop_ends_it() {
    let home = Home::new("play-stop");
    let mut settings = picked(&home);
    settings.profile = sixstar::engine::state::Profile::named("high".to_owned());
    keep(&home, &settings);
    say(
        &home,
        "stand-in.sh",
        &format!("env | sort\n{}", shaders_then_pictures(&home)),
    );
    say(&home, "reach.txt", "lost");
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.launcher.shown_on(2560, 1440);
    run.handle(Event::Play);
    let shown = run.until("the game's processes run", |screen| {
        matches!(screen.stage, Stage::Running(_))
    });
    assert!(
        matches!(
            &shown.stage,
            Stage::Running(Running {
                phase: Phase::Starting | Phase::Shaders { .. },
                ..
            })
        ),
        "{:?}",
        shown.stage
    );
    // larp wrote the queued count; let it write the count of those being made.
    run.until("the queued shaders", |screen| {
        matches!(
            &screen.stage,
            Stage::Running(Running {
                phase: Phase::Shaders {
                    left: 200,
                    all: Some(200)
                },
                ..
            })
        )
    });
    fs::write(home.root.join("seen"), "").expect("let the making count be written");
    // 200 queued, then 118 left.
    let making = Phase::Shaders {
        left: 118,
        all: Some(200),
    };
    let shown = running(&mut run, making);
    // Nobody has played in this data folder, so this start compiles everything and says how long.
    assert_eq!(
        now(&shown),
        (
            making,
            vec![
                "The first start takes 10 to 30 minutes.".to_owned(),
                A5.to_owned()
            ]
        )
    );
    // As `--play` does: the versions that started are the ones kept.
    let record = home.folders().config.join("updates.json");
    assert!(record.exists(), "the start was not recorded");

    say(&home, "reach.txt", "back");
    fs::write(home.root.join("go"), "").expect("let the pictures come");
    let shown = run.until("pictures, and the sound back", |screen| {
        matches!(&screen.stage, Stage::Running(running)
            if running.phase == Phase::Playing && running.lines.is_empty())
    });
    let Stage::Running(running_now) = &shown.stage else {
        unreachable!("the screen waited for")
    };
    assert!(
        running_now
            .since
            .is_some_and(|since| since.elapsed().is_ok()),
        "the window counts from the game's start: {:?}",
        running_now.since
    );
    let settings_ini =
        fs::read_to_string(home.folders().data.join("game/data/00000000/settings.ini"))
            .expect("read settings.ini");
    assert!(
        settings_ini.contains("resolution = 2560x1440\n"),
        "{settings_ini}"
    );

    // This game keeps what it was started with, whatever the switches say since: the window says so
    // beside them.
    run.handle(Event::Allow(Access::Controller, false));
    let shown = run.until("the controller switch off", |screen| {
        !screen.allowed.contains(&Access::Controller)
    });
    let given = shown.given.expect("what the game was started with");
    assert!(given.allowed.contains(&Access::Controller), "{given:?}");

    run.handle(Event::Stop);
    running(&mut run, Phase::Stopping);
    let ended = run.until("stopped", |screen| screen.stage == Stage::Stopped);
    assert_eq!(ended.given, None);
}

#[path = "../list/bench.rs"]
#[expect(
    dead_code,
    reason = "only the signed list fixture's key is needed here"
)]
pub(crate) mod signed;

fn play_at(
    home: &Home,
    mib: u64,
    settings: &Settings,
    updates: Option<Arc<Updates>>,
) -> (Screen, String) {
    keep(home, settings);
    say(
        home,
        "stand-in.sh",
        "res=\"${LARP_RESOLUTION:-}\"\n\
         if [ -z \"$res\" ] && [ -f data/00000000/settings.ini ]; then\n\
         \x20 while IFS= read -r line; do\n\
         \x20   case \"$line\" in\n\
         \x20     \"resolution = \"*) res=\"${line#resolution = }\" ;;\n\
         \x20   esac\n\
         \x20 done < data/00000000/settings.ini\n\
         fi\n\
         printf 'LARP_RESOLUTION=%s\\n' \"$res\"\n\
         echo '[larp exited with code 0]'",
    );
    let check = FakeCheck::four_k(Maker::Amd, mib);
    let setup = Parts {
        updates,
        start: |start, desktop, told| {
            let private = Desktop {
                host: desktop.host.clone(),
                environment: BTreeMap::new(),
                session_bus: None,
            };
            launch::start(start, &private, told)
        },
        ..parts()
    };
    let mut run = Run::start_with(home, &check, setup);
    let screen = run.play_on_small_display();
    run.until("closed normally", |screen| screen.stage == Stage::Closed);
    (screen, run_log(home))
}

fn assert_output(log: &str, resolution: &str, label: &str) {
    let values: Vec<_> = log
        .lines()
        .filter_map(|line| line.strip_prefix("LARP_RESOLUTION="))
        .collect();
    assert_eq!(values, [resolution], "{label}");
}

#[test]
fn play_and_the_warning_follow_the_last_conflicting_resolution() {
    const FULL: &str = "1920x1080";
    const QHD: &str = "2560x1440";
    const UHD: &str = "3840x2160";
    const SHORT_QHD: Option<[&str; 2]> = Some(["7.3", "7.4"]);
    const SHORT_UHD: Option<[&str; 2]> = Some(["8.3", "8.4"]);
    for (mib, profile, wayland, extra, output, advice) in [
        (19_999, None, None, None, QHD, None),
        (20_000, None, None, None, UHD, None),
        (7518, Some(FULL), Some(QHD), None, QHD, SHORT_QHD),
        (7519, Some(UHD), Some(QHD), None, QHD, None),
        (8593, Some(FULL), Some(UHD), None, UHD, SHORT_UHD),
        (8594, Some(FULL), Some(UHD), None, UHD, None),
        (7518, Some(UHD), Some(FULL), None, FULL, None),
        (7518, None, Some(FULL), Some(QHD), QHD, SHORT_QHD),
        (7519, None, Some(UHD), Some(QHD), QHD, None),
        (8593, None, Some(QHD), Some(UHD), UHD, SHORT_UHD),
        (8594, None, Some(QHD), Some(UHD), UHD, None),
        (7518, Some(UHD), Some(QHD), Some(FULL), FULL, None),
        (8593, Some(QHD), Some(FULL), Some(UHD), UHD, SHORT_UHD),
    ] {
        let home = Home::new("output");
        let mut settings = picked(&home);
        settings.profile = Profile::named("very-high".to_owned());
        for (map, value) in [
            (&mut settings.profile_switches, profile),
            (&mut settings.wayland_driver_options, wayland),
            (&mut settings.extra_variables, extra),
        ] {
            if let Some(value) = value {
                map.insert("LARP_RESOLUTION".to_owned(), value.to_owned());
            }
        }
        let (screen, log) = play_at(&home, mib, &settings, None);
        assert_output(
            &log,
            output,
            &format!("{mib}: {profile:?} {wayland:?} {extra:?}"),
        );
        crate::harness::assert_memory_warning(&screen, advice);
    }
}

#[test]
fn an_extra_resolution_counts_when_the_signed_preset_sets_none() {
    let key = signed::Key::new();
    let built_in = include_str!("../../src/engine/list/built-in.json");
    let mut list: Value = serde_json::from_str(built_in).expect("the built-in list");
    list["serial"] = 1.into();
    list["presets"] = serde_json::json!([{
        "id": "custom", "name": "Custom", "line": "No fixed size.",
        "memory_from": 0, "ram_from": 8192, "cores_from": 4,
        "settings": [],
        "needs": [{
            "output": {"width": 3840, "height": 2160},
            "video_memory": 8594, "source": "test"
        }]
    }]);
    let text = list.to_string();
    let signature = key.sign(text.as_bytes());
    for (profile, mib, advice) in [
        (Profile::automatic(), 8593, Some(["8.3", "8.4"])),
        (Profile::automatic(), 8594, None),
        (
            Profile::named("gone".to_owned()),
            8593,
            Some(["8.3", "8.4"]),
        ),
    ] {
        let home = Home::new("signed-output");
        let config = home.folders().config;
        let mut settings = picked(&home);
        settings.profile = profile;
        settings.extra_variables = map(&[("LARP_RESOLUTION", "3840x2160")]);
        let mut lists = Lists::open_from(&config, &key.public, built_in).expect("the test list");
        assert_eq!(
            lists.accept(text.as_bytes(), &signature).unwrap(),
            Accepted::New
        );
        let [preset] = lists.current().presets.as_slice() else {
            panic!("the list must offer the test preset alone")
        };
        assert_eq!(preset.id, "custom");
        assert_eq!(preset.settings, []);
        let updates =
            Updates::start(lists, &config, None, false, |_| {}).expect("the update thread");
        let (screen, log) = play_at(&home, mib, &settings, Some(Arc::new(updates)));
        assert_output(&log, "3840x2160", "the accepted preset");
        crate::harness::assert_memory_warning(&screen, advice);
    }
}

type Pairs = &'static [(&'static str, &'static str)];
type ResolutionCase = (
    &'static str,
    u64,
    Pairs,
    Pairs,
    Pairs,
    &'static str,
    Option<&'static str>,
);

fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

/// The warning under the preset and Play both follow the effective resolution after the last
/// writer the start uses: the preset's, then profile switches, then Wayland driver options, then
/// extra variables. Each case checks the box under the preset and the resolution the started
/// stand-in receives.
#[test]
fn play_and_its_warning_use_the_final_output() {
    let short_1440 = "7.3\u{a0}GB of video memory, 7.4\u{a0}GB needed. The game may run poorly or \
                      not at all.";
    let short_4k = "8.3\u{a0}GB of video memory, 8.4\u{a0}GB needed. The game may run poorly or \
                    not at all.";
    let cases: [ResolutionCase; 21] = [
        ("automatic-4k", 24_576, &[], &[], &[], "3840x2160", None),
        ("automatic-1440", 8192, &[], &[], &[], "2560x1440", None),
        (
            "automatic-short-1440",
            7518,
            &[],
            &[],
            &[],
            "2560x1440",
            Some(short_1440),
        ),
        (
            "automatic-exact-1440",
            7519,
            &[],
            &[],
            &[],
            "2560x1440",
            None,
        ),
        (
            "profile-4k-short",
            8593,
            &[("LARP_RESOLUTION", "3840x2160")],
            &[],
            &[],
            "3840x2160",
            Some(short_4k),
        ),
        (
            "profile-4k-exact",
            8594,
            &[("LARP_RESOLUTION", "3840x2160")],
            &[],
            &[],
            "3840x2160",
            None,
        ),
        (
            "profile-1080-enough",
            7518,
            &[("LARP_RESOLUTION", "1920x1080")],
            &[],
            &[],
            "1920x1080",
            None,
        ),
        (
            "wayland-4k-short",
            8593,
            &[],
            &[("LARP_RESOLUTION", "3840x2160")],
            &[],
            "3840x2160",
            Some(short_4k),
        ),
        (
            "wayland-4k-exact",
            8594,
            &[],
            &[("LARP_RESOLUTION", "3840x2160")],
            &[],
            "3840x2160",
            None,
        ),
        (
            "wayland-1080-enough",
            7518,
            &[],
            &[("LARP_RESOLUTION", "1920x1080")],
            &[],
            "1920x1080",
            None,
        ),
        (
            "extra-4k-short",
            8593,
            &[],
            &[],
            &[("LARP_RESOLUTION", "3840x2160")],
            "3840x2160",
            Some(short_4k),
        ),
        (
            "extra-4k-exact",
            8594,
            &[],
            &[],
            &[("LARP_RESOLUTION", "3840x2160")],
            "3840x2160",
            None,
        ),
        (
            "extra-1080-enough",
            7518,
            &[],
            &[],
            &[("LARP_RESOLUTION", "1920x1080")],
            "1920x1080",
            None,
        ),
        (
            "wayland-4k-extra-1080",
            7518,
            &[],
            &[("LARP_RESOLUTION", "3840x2160")],
            &[("LARP_RESOLUTION", "1920x1080")],
            "1920x1080",
            None,
        ),
        (
            "wayland-1080-extra-4k",
            8593,
            &[],
            &[("LARP_RESOLUTION", "1920x1080")],
            &[("LARP_RESOLUTION", "3840x2160")],
            "3840x2160",
            Some(short_4k),
        ),
        (
            "profile-4k-extra-1080",
            7518,
            &[("LARP_RESOLUTION", "3840x2160")],
            &[],
            &[("LARP_RESOLUTION", "1920x1080")],
            "1920x1080",
            None,
        ),
        (
            "profile-1080-extra-4k",
            8593,
            &[("LARP_RESOLUTION", "1920x1080")],
            &[],
            &[("LARP_RESOLUTION", "3840x2160")],
            "3840x2160",
            Some(short_4k),
        ),
        (
            "same-size-short",
            7518,
            &[],
            &[],
            &[("LARP_RESOLUTION", "2560x1440")],
            "2560x1440",
            Some(short_1440),
        ),
        (
            "same-size-exact",
            7519,
            &[],
            &[],
            &[("LARP_RESOLUTION", "2560x1440")],
            "2560x1440",
            None,
        ),
        (
            "invalid-profile-switch",
            7518,
            &[("LARP_RESOLUTION", "1x1")],
            &[],
            &[],
            "2560x1440",
            Some(short_1440),
        ),
        (
            "no-need-size",
            8192,
            &[],
            &[],
            &[("LARP_RESOLUTION", "3440x1440")],
            "3440x1440",
            None,
        ),
    ];
    for (
        label,
        mib,
        profile_switches,
        wayland_driver_options,
        extra_variables,
        resolution,
        warning,
    ) in cases
    {
        let home = Home::new(label);
        let mut settings = picked(&home);
        settings.profile = Profile::named("very-high".to_owned());
        settings.profile_switches = map(profile_switches);
        settings.wayland_driver_options = map(wayland_driver_options);
        settings.extra_variables = map(extra_variables);
        let (screen, log) = play_at(&home, mib, &settings, None);
        assert_output(&log, resolution, label);
        assert_eq!(screen.stage, Stage::Ready, "{label}");
        assert_eq!(screen.picture.short.as_deref(), warning, "{label}");
    }
}

/// A stored resolution the settings table refuses is left out of the warning and of the start,
/// named among what was left out, and reaches no environment when the game starts.
#[test]
fn an_invalid_stored_resolution_is_left_out_of_the_warning_and_the_start() {
    let short = "7.3\u{a0}GB of video memory, 7.4\u{a0}GB needed. The game may run poorly or not \
                 at all.";
    for (label, wayland) in [("extra", false), ("wayland", true)] {
        let home = Home::new(&format!("play-invalid-resolution-{label}"));
        let mut settings = picked(&home);
        settings.profile = Profile::named("very-high".to_owned());
        if wayland {
            settings
                .wayland_driver_options
                .insert("LARP_RESOLUTION".to_owned(), "1x1".to_owned());
        } else {
            settings
                .extra_variables
                .insert("LARP_RESOLUTION".to_owned(), "1x1".to_owned());
        }
        keep(&home, &settings);
        let check = FakeCheck::four_k(Maker::Amd, 7518);
        let setup = Parts {
            start: started_without_a_refused_resolution,
            ..parts()
        };
        let mut run = Run::start_with(&home, &check, setup);
        let screen = run.play_on_small_display();
        assert_eq!(screen.stage, Stage::Ready, "{label}");
        assert_eq!(screen.picture.short.as_deref(), Some(short), "{label}");
        run.until("closed normally", |screen| screen.stage == Stage::Closed);
        assert!(
            !run_log(&home).contains("LARP_RESOLUTION="),
            "{label}: a game started with an invalid stored setting"
        );
    }
}

/// The switch over SixStar's lists holds for the window's own Play and Reset: with it on, a setting
/// the table lacks reaches larp's file and an older GE-Proton is tried. BACK TO RECOMMENDED turns
/// it off for good; then both are left out, and the run log and the line on the last game name them.
#[test]
fn plays_and_resets_of_the_window_follow_the_lists_switch() {
    let home = Home::new("play-lists-off");
    let older = home.root.join("GE-Proton9-27");
    crate::more::proton(&older, Some(crate::more::STEAM_RUNTIME_3));
    let mut settings = picked(&home);
    settings.lists_off = true;
    settings.proton = sixstar::engine::state::Proton::installed(older.clone());
    settings.profile_switches = BTreeMap::from([("picture/my_key".to_owned(), "7".to_owned())]);
    settings.extra_variables = BTreeMap::from([("MY_FLAG".to_owned(), "1".to_owned())]);
    keep(&home, &settings);
    let noted = || fs::read_to_string(home.root.join("reset-proton")).expect("the reset's Proton");
    let larps_file = home.folders().data.join("game/data/00000000/settings.ini");
    let has_the_line = || {
        fs::read_to_string(&larps_file)
            .expect("larp's file")
            .lines()
            .any(|line| line == "my_key = 7")
    };
    let setup = Parts {
        reset: reset_noting_the_proton,
        ..parts()
    };
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    ready(&mut run);

    run.handle(Event::ResetWindowsFolder);
    run.until("reset", |screen| screen.more.proton.reset_done.is_some());
    assert_eq!(noted(), older.display().to_string());
    ready(&mut run);
    run.handle(Event::Play);
    let shown = run.until("closed", |screen| screen.stage == Stage::Closed);
    assert!(has_the_line(), "the window's start left the setting out");
    assert_eq!(shown.left_out, None);

    run.handle(Event::Recommended(sixstar::ui::Section::Safety));
    run.until("recommended", |screen| !screen.more.advanced.changed);
    assert!(!home.settings().lists_off, "the switch is still saved");

    // The same button turned the sandbox on, which the stand-in cannot run in.
    run.handle(Event::SandboxOff(true));
    run.until("without the sandbox", |screen| {
        screen.more.advanced.sandbox_off && screen.stage == Stage::Closed
    });
    run.saves_read();
    run.handle(Event::Play);
    run.until("starting again", |screen| {
        matches!(screen.stage, Stage::Getting(_) | Stage::Running(_))
    });
    let shown = run.until("closed again", |screen| screen.stage == Stage::Closed);
    assert!(!has_the_line(), "the setting still reaches larp");
    assert_eq!(
        shown.left_out.as_deref(),
        Some("Settings left out: picture/my_key, MY_FLAG, GE-Proton9-27.")
    );
    let log = fs::read_to_string(home.folders().data.join("logs/sixstar-run-000002.log"))
        .expect("the second run's log");
    let named: Vec<&str> = log
        .lines()
        .filter_map(|line| line.strip_prefix("sixstar: left out: "))
        .filter_map(|line| line.split_once(": ").map(|(name, _)| name))
        .collect();
    let older_name = older.display().to_string();
    assert_eq!(named, ["picture/my_key", "MY_FLAG", older_name.as_str()]);

    run.saves_read();
    fs::remove_file(home.root.join("reset")).expect("forget the first reset");
    run.handle(Event::ResetWindowsFolder);
    let end = Instant::now() + Duration::from_secs(60);
    while !home.root.join("reset").exists() {
        assert!(Instant::now() < end, "no second reset");
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(noted(), "the tested one");
}

/// C3-e: a game that ends by itself says R9, one that crashes R10 with its last lines; a start
/// beside a game of the same data folder says R15; a window opened while such a game runs says D9.
#[test]
fn how_the_game_ended_and_a_second_start_are_said() {
    let home = Home::new("play-endings");
    keep(&home, &picked(&home));
    say(&home, "stand-in.sh", "echo '[larp exited with code 0]'");
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    run.until("closed normally", |screen| screen.stage == Stage::Closed);

    say(
        &home,
        "stand-in.sh",
        "echo 'the last line'\necho '[larp exited with code 3]'\nexit 3",
    );
    run.saves_read();
    run.handle(Event::Play);
    let shown = run.until("crashed", |screen| {
        matches!(screen.stage, Stage::Crashed(_))
    });
    let Stage::Crashed(lines) = &shown.stage else {
        unreachable!()
    };
    assert_eq!(
        lines.as_slice(),
        ["the last line", "[larp exited with code 3]"],
        "{lines:?}"
    );

    // A game of another start holds both locks of this data folder. Reading the saves takes the
    // first one too.
    run.saves_read();
    let locks = ["game.lock", "playing.lock"].map(|name| {
        let lock = fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(home.folders().data.join(name))
            .expect("open a game's lock");
        lock.lock().expect("hold a game's lock");
        lock
    });
    run.handle(Event::Play);
    run.until("refused", |screen| {
        screen.stage == Stage::Failed(R15.to_owned())
    });
    drop(run);

    let mut window = Run::start_with(&home, &FakeCheck::default(), parts());
    window.until("running elsewhere", |screen| {
        screen.stage == Stage::Blocked(D9.to_owned())
    });
    drop(locks);
}

/// C3-f: closing while the game runs and choosing to stop stops it as Stop does, then closes.
#[test]
fn stop_and_close_stops_the_game_and_then_closes() {
    let home = Home::new("play-close");
    keep(&home, &picked(&home));
    say(&home, "stand-in.sh", "exec sleep 600");
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    running(&mut run, Phase::Starting);
    run.handle(Event::StopAndClose);
    let shown = run.until("stopping", |screen| {
        matches!(&screen.stage, Stage::Running(running) if running.phase == Phase::Stopping)
    });
    assert!(!shown.close, "closed before the game ended");
    let shown = run.until("closed", |screen| screen.close);
    assert_eq!(shown.stage, Stage::Stopped);
}

/// How long this process's Linux task `tid` has spent runnable and waiting for a processor, from
/// the kernel's own `schedstat`, in nanoseconds.
fn run_queue_wait(tid: i32) -> u64 {
    let path = format!("/proc/self/task/{tid}/schedstat");
    let text = fs::read_to_string(&path).unwrap_or_else(|error| panic!("read {path}: {error}"));
    text.split_whitespace()
        .nth(1)
        .and_then(|wait| wait.parse().ok())
        .unwrap_or_else(|| panic!("no wait time in {path}: {text}"))
}

/// C3-g: through getting ready, running and stopping, the window answers a click within 100 ms.
///
/// It measures what the code decides: the wall time from the click to its screen, less the time
/// the kernel says either thread spent runnable and waiting for a processor. The runner's
/// scheduling of the window's thread and the launcher's own thread is not measured.
#[test]
fn the_window_answers_a_click_within_100_ms_from_play_to_stop() {
    let home = Home::new("play-responsive");
    keep(&home, &picked(&home));
    say(&home, "setup.txt", "wait");
    say(&home, "stand-in.sh", "trap '' TERM\nexec sleep 600");
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    let me = crate::harness::current_tid();
    let mut on = false;
    let mut click = |run: &mut Run, when: &str| {
        on = !on;
        let wanted = on;
        let worker = run.worker_tid();
        assert_ne!(worker, 0, "{when}: no screen was shown yet");
        assert_ne!(
            worker, me,
            "{when}: the screen was shown on the window's thread"
        );
        let worker_wait = run_queue_wait(worker);
        let window_wait = run_queue_wait(me);
        let asked = Instant::now();
        run.handle(Event::Allow(Access::Microphone, wanted));
        run.until(when, |screen| {
            screen.allowed.contains(&Access::Microphone) == wanted
        });
        let took = asked.elapsed();
        let waited = run_queue_wait(worker)
            .saturating_sub(worker_wait)
            .saturating_add(run_queue_wait(me).saturating_sub(window_wait));
        let code = took.saturating_sub(Duration::from_nanos(waited));
        assert_eq!(
            run.worker_tid(),
            worker,
            "{when}: the screen was shown on another thread"
        );
        assert!(
            code < Duration::from_millis(100),
            "{when}: the code's own time was {code:?} ({took:?} elapsed less {waited} ns waiting for a processor)"
        );
    };
    run.handle(Event::Play);
    run.until("getting ready", |screen| {
        matches!(screen.stage, Stage::Getting(_))
    });
    click(&mut run, "getting ready");
    say(&home, "setup.txt", "");
    run.handle(Event::CancelGetting);
    run.until("stopped", |screen| {
        screen.stage == Stage::Failed(G7.to_owned())
    });
    run.handle(Event::Play);
    running(&mut run, Phase::Starting);
    click(&mut run, "running");
    run.handle(Event::Stop);
    running(&mut run, Phase::Stopping);
    click(&mut run, "stopping");
    run.until("stopped", |screen| screen.stage == Stage::Stopped);
    click(&mut run, "stopped");
}

/// C3-h: while the game runs no update is looked for; once it has ended, the check asked for meanwhile
/// begins.
#[test]
fn the_update_check_waits_while_the_game_runs() {
    let home = Home::new("play-updates");
    keep(&home, &picked(&home));
    say(&home, "stand-in.sh", "exec sleep 600");
    let config = home.folders().config;
    let told = Arc::new(Mutex::new(Vec::new()));
    let updates = {
        let told = Arc::clone(&told);
        Updates::start(Lists::open(&config), &config, None, false, move |event| {
            let checking = matches!(event, update::Event::Checking);
            told.lock().expect("what was told").push(match event {
                update::Event::Checking => "checking",
                update::Event::Checked(Checked::AfterTheGame) => "after the game",
                update::Event::Checked(_) => "checked",
            });
            // The check would ask the hosts next: this test asks none, and the thread waits here
            // until the test binary ends.
            if checking {
                loop {
                    thread::park();
                }
            }
        })
        .expect("the update thread")
    };
    let updates = Arc::new(updates);
    let mut run = Run::start_with(
        &home,
        &FakeCheck::default(),
        Parts {
            updates: Some(Arc::clone(&updates)),
            ..parts()
        },
    );
    ready(&mut run);
    run.handle(Event::Play);
    running(&mut run, Phase::Starting);
    updates.check_now();
    let wait = Instant::now() + Duration::from_secs(20);
    while told.lock().expect("what was told").is_empty() && Instant::now() < wait {
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(*told.lock().expect("what was told"), ["after the game"]);

    run.handle(Event::Stop);
    run.until("stopped", |screen| screen.stage == Stage::Stopped);
    while told.lock().expect("what was told").len() < 2 && Instant::now() < wait {
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        *told.lock().expect("what was told"),
        ["after the game", "checking"]
    );
}

/// C3-k: RESET makes the Windows folder anew and says what it kept; neither it nor winecfg runs
/// while the game runs, and the game does not start while either runs.
#[test]
fn reset_and_winecfg_run_beside_the_window_and_never_beside_the_game() {
    let home = Home::new("play-tools");
    keep(&home, &picked(&home));
    say(&home, "stand-in.sh", "exec sleep 600");
    let check = FakeCheck {
        wayland: Some(wayland(&home)),
        ..FakeCheck::default()
    };
    let mut run = Run::start_with(&home, &check, parts());
    ready(&mut run);

    run.handle(Event::ResetWindowsFolder);
    let shown = run.until("reset", |screen| {
        screen.more.proton.reset_done.is_some() && screen.stage == Stage::Ready
    });
    assert_eq!(
        shown.more.proton.reset_done.as_deref(),
        Some("Windows folder reset. Kept: saves, game settings and shader caches.")
    );

    // winecfg's window is open: the game does not start.
    run.handle(Event::OpenWinecfg);
    run.until("winecfg open", |screen| {
        screen.stage == Stage::Blocked(WINECFG_OPEN.to_owned())
    });
    assert_eq!(
        fs::read(home.root.join("winecfg")).expect("winecfg was opened"),
        b"none",
        "with the sandbox off winecfg runs without a Wayland session"
    );
    run.handle(Event::OpenMods);
    let shown = run.until("the Mods page", |screen| screen.page == Page::Mods);
    assert_eq!(shown.mods.status.as_deref(), Some(WINECFG_OPEN));
    run.handle(Event::Back);
    fs::remove_file(home.root.join("prepared")).expect("forget the reset's setup");
    run.handle(Event::Play);
    thread::sleep(Duration::from_millis(300));
    assert!(
        !home.root.join("prepared").exists(),
        "the game started beside winecfg"
    );
    fs::write(home.root.join("go"), "").expect("close winecfg");
    ready(&mut run);
    fs::remove_file(home.root.join("go")).expect("forget the go");

    // The game runs: neither starts.
    run.handle(Event::Play);
    let shown = running(&mut run, Phase::Starting);
    assert_eq!(shown.more.proton.unavailable.as_deref(), Some(R15));
    fs::remove_file(home.root.join("reset")).expect("forget the reset");
    fs::remove_file(home.root.join("winecfg")).expect("forget winecfg");
    run.handle(Event::ResetWindowsFolder);
    run.handle(Event::OpenWinecfg);
    thread::sleep(Duration::from_millis(300));
    assert!(
        !home.root.join("reset").exists(),
        "a reset ran beside the game"
    );
    assert!(
        !home.root.join("winecfg").exists(),
        "winecfg ran beside the game"
    );
    run.handle(Event::Stop);
    run.until("stopped", |screen| screen.stage == Stage::Stopped);
}

/// C3-k: with the sandbox on, winecfg runs inside the sandbox on the Wayland session's socket.
#[test]
fn winecfg_in_the_sandbox_uses_the_wayland_session() {
    let home = Home::new("play-winecfg-sandbox");
    let mut settings = picked(&home);
    settings.sandbox_off = false;
    keep(&home, &settings);
    let check = FakeCheck {
        wayland: Some(wayland(&home)),
        ..FakeCheck::default()
    };
    let mut run = Run::start_with(&home, &check, parts());
    ready(&mut run);
    run.handle(Event::OpenWinecfg);
    run.until("winecfg open", |screen| {
        screen.stage == Stage::Blocked(WINECFG_OPEN.to_owned())
    });
    assert_eq!(
        fs::read(home.root.join("winecfg")).expect("winecfg was opened"),
        home.root
            .join("run/wayland-0")
            .as_os_str()
            .as_encoded_bytes()
    );
    fs::write(home.root.join("go"), "").expect("close winecfg");
    run.until("winecfg closed", |screen| screen.stage == Stage::Ready);
}

/// C3-k, C12: with the sandbox on and no Wayland session, winecfg is refused and says why.
#[test]
fn winecfg_with_the_sandbox_on_needs_a_wayland_session() {
    let home = Home::new("play-winecfg-wayland");
    let mut settings = picked(&home);
    settings.sandbox_off = false;
    keep(&home, &settings);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::OpenWinecfg);
    let shown = run.until("winecfg refused", |screen| {
        screen.more.proton.winecfg_failure.is_some()
    });
    assert_eq!(shown.more.proton.winecfg_failure.as_deref(), Some(C12));
    assert_eq!(shown.more.proton.reset_failure, None);
    assert!(
        !home.root.join("winecfg").exists(),
        "winecfg ran without a session"
    );
}

/// C3-r: while a game path is missing the tools are off with the sentence that names it, and once
/// both are there and the data folder is judged they can be used.
#[test]
fn the_tools_name_the_missing_path_until_the_data_folder_is_judged() {
    let home = Home::new("play-tools-off");
    let mut settings = picked(&home);
    settings.game_exe = None;
    keep(&home, &settings);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    let shown = run.until("checked", |screen| screen.stage != Stage::Checking);
    assert_eq!(
        shown.more.proton.unavailable.as_deref(),
        Some("Choose the game exe.")
    );
    run.handle(Event::Typed(
        sixstar::ui::Which::Exe,
        home.games.join("my-game/game.exe"),
    ));
    let shown = run.until("judged", |screen| screen.more.proton.unavailable.is_none());
    assert_eq!(shown.stage, Stage::Ready);
    assert!(home.folders().data.join("instance.lock").exists());
}

/// C3-l: a data folder chosen while the game folder was empty, which the game folder chosen later
/// holds, is refused with D3 at that moment, and nothing of the launcher's is written among the
/// game's files.
#[test]
fn a_data_folder_the_game_folder_chosen_later_holds_is_refused_untouched() {
    let home = Home::new("play-later");
    let game = home.game_folder("my-game");
    let mut settings = Settings::default();
    settings.data_folder = Some(game.join("sixstar"));
    settings.sandbox_off = true;
    keep(&home, &settings);
    let before = tree(&game);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    run.until("checked", |screen| screen.stage != Stage::Checking);
    assert_eq!(tree(&game), before, "written before both paths were chosen");

    // The game folder chosen now finds its exe: both paths are there and judged.
    home.exe("my-game/game.exe");
    let before = tree(&game);
    run.handle(Event::Typed(sixstar::ui::Which::Folder, game.clone()));
    let shown = run.until("refused", |screen| {
        matches!(screen.stage, Stage::Blocked(_))
    });
    assert_eq!(shown.stage, Stage::Blocked(D3.to_owned()));
    run.handle(Event::Play);
    run.during(Duration::from_millis(200));
    assert_eq!(
        tree(&game),
        before,
        "the launcher wrote among the game's files"
    );
    assert!(!home.root.join("prepared").exists(), "the setup ran");
    drop(run);

    // An exe chosen inside the data folder, with the game folder elsewhere: J5, nothing written.
    let data = home.root.join("data-with-exe");
    let exe = data.join("game.exe");
    fs::create_dir_all(&data).expect("make the data folder");
    fs::write(&exe, crate::EXE).expect("write the exe");
    let mut settings = Settings::default();
    settings.data_folder = Some(data.clone());
    settings.game_folder = Some(game);
    settings.game_exe = Some(exe);
    settings.sandbox_off = true;
    keep(&home, &settings);
    let before = tree(&data);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    let shown = run.until("checked", |screen| screen.stage != Stage::Checking);
    assert_eq!(shown.stage, Stage::Blocked(J5.to_owned()));
    run.handle(Event::Play);
    run.during(Duration::from_millis(200));
    assert_eq!(tree(&data), before);
}

/// C3-o, C3-p: for Play, RESET, OPEN WINECFG and every save of the settings, with each choice of
/// game paths and a data folder at, in or around each, nothing is written into the data folder
/// until both paths are chosen and it is judged apart from both.
#[test]
fn no_entry_point_of_the_window_writes_into_a_data_folder_before_its_judgement() {
    let home = Home::new("play-gate");
    let game = home.game_folder("my-game");
    let exe = home.exe("my-game/game.exe");
    let loose = home.exe("loose/game.exe");
    let places = [
        ("at the game folder", game.clone(), exe.clone()),
        ("inside the game folder", game.join("sixstar"), exe.clone()),
        ("around the game folder", home.games.clone(), exe),
        ("at the exe", loose.clone(), loose.clone()),
        (
            "inside the exe's place",
            loose.join("sixstar"),
            loose.clone(),
        ),
        ("around the exe", home.games.join("loose"), loose.clone()),
    ];
    let events = [
        Event::Play,
        Event::ResetWindowsFolder,
        Event::OpenWinecfg,
        Event::Allow(Access::Network, true),
    ];
    for (place, data, place_exe) in &places {
        for (slots, folder, chosen_exe) in [
            ("none", None, None),
            ("the folder alone", Some(&game), None),
            ("the exe alone", None, Some(place_exe)),
            ("both", Some(&game), Some(place_exe)),
        ] {
            let mut settings = Settings::default();
            settings.data_folder = Some(data.clone());
            settings.game_folder = folder.cloned();
            settings.game_exe = chosen_exe.cloned();
            settings.sandbox_off = true;
            keep(&home, &settings);
            let before = tree(&home.games);
            let check = FakeCheck {
                wayland: Some(home.root.join("no-session")),
                ..FakeCheck::default()
            };
            let mut run = Run::start_with(&home, &check, parts());
            run.until("checked", |screen| screen.stage != Stage::Checking);
            for event in &events {
                run.handle(event.clone());
            }
            run.during(Duration::from_millis(200));
            drop(run);
            let case = format!("{slots}, the data folder {place}");
            assert_eq!(tree(&home.games), before, "{case}");
            assert!(
                !home.root.join("prepared").exists(),
                "{case}: the setup ran"
            );
            assert!(!home.root.join("reset").exists(), "{case}: the reset ran");
            assert!(!home.root.join("winecfg").exists(), "{case}: winecfg ran");
        }
    }
}

/// Every entry below `root`, with its kind and size.
fn tree(root: &Path) -> Vec<(PathBuf, bool, u64)> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries {
            let entry = entry.expect("an entry");
            let metadata = fs::symlink_metadata(entry.path()).expect("the entry's metadata");
            if metadata.is_dir() {
                folders.push(entry.path());
            }
            let size = if metadata.is_dir() { 0 } else { metadata.len() };
            found.push((entry.path(), metadata.is_dir(), size));
        }
    }
    found.sort();
    found
}

/// C3-d with the sandbox: the desktop that cannot limit the game's window says B12, Controllers
/// on says B16, and Network on, which this version cannot give, says R21.
#[test]
fn running_in_the_sandbox_says_what_holds_under_the_line() {
    let home = Home::new("play-sandbox");
    let mut settings = picked(&home);
    settings.sandbox_off = false;
    settings.network = true;
    settings.controllers = true;
    settings.microphone = false;
    keep(&home, &settings);
    say(&home, "stand-in.sh", "exec sleep 600");
    let check = FakeCheck {
        wayland: Some(wayland(&home)),
        ..FakeCheck::default()
    };
    let mut run = Run::start_with(&home, &check, parts());
    ready(&mut run);
    run.handle(Event::Play);
    let shown = running(&mut run, Phase::Starting);
    assert_eq!(
        now(&shown),
        (Phase::Starting, vec![B12.to_owned(), R21.to_owned()])
    );
    run.handle(Event::Stop);
    run.until("stopped", |screen| screen.stage == Stage::Stopped);
}

/// SB4-a: after the watch stopped the game, the window says why in place of R8.
#[test]
fn a_stop_by_the_controller_watch_says_why_in_the_window() {
    let home = Home::new("play-watch-stop");
    let mut settings = picked(&home);
    settings.sandbox_off = false;
    settings.controllers = true;
    settings.microphone = false;
    keep(&home, &settings);
    let trees = Trees::under(home.root.join("devices"));
    trees.arrive("event20", 80, PAD, PAD_ID, Kind::Pad);
    trees.entry(80, 1001, &JOYSTICK);
    say(&home, "stand-in.sh", "exec sleep 600");
    let check = FakeCheck {
        wayland: Some(wayland(&home)),
        ..FakeCheck::default()
    };
    let mut run = Run::start_with(
        &home,
        &check,
        Parts {
            start: started_with_trees,
            ..parts()
        },
    );
    ready(&mut run);
    run.handle(Event::Play);
    let shown = running(&mut run, Phase::Starting);
    assert_eq!(now(&shown), (Phase::Starting, vec![B12.to_owned()]));
    trees.leave("event20", 80);
    trees.arrive("event20", 80, KEYBOARD_DEVICE, KEYBOARD_ID, Kind::Keyboard);
    let shown = run.until("stopped by the watch", |screen| {
        screen.stage == Stage::Advised(BREACH_TAKEN.to_owned())
    });
    assert_eq!(shown.stage, Stage::Advised(BREACH_TAKEN.to_owned()));
}

/// SB4-c: while the watch cannot begin, the game runs without pads and the window says so in
/// place of B16.
#[test]
fn pads_withheld_because_the_watch_cannot_begin_are_said_in_the_window() {
    let home = Home::new("play-pads-unwatched");
    let mut settings = picked(&home);
    settings.sandbox_off = false;
    settings.controllers = true;
    settings.microphone = false;
    keep(&home, &settings);
    let trees = Trees::under(home.root.join("devices"));
    trees.arrive("event20", 80, PAD, PAD_ID, Kind::Pad);
    trees.entry(80, 1001, &JOYSTICK);
    let class = trees.sys.join("class/input");
    fs::set_permissions(&class, fs::Permissions::from_mode(0o100)).unwrap();
    say(&home, "stand-in.sh", "exec sleep 600");
    let check = FakeCheck {
        wayland: Some(wayland(&home)),
        ..FakeCheck::default()
    };
    let mut run = Run::start_with(
        &home,
        &check,
        Parts {
            start: started_with_trees,
            ..parts()
        },
    );
    ready(&mut run);
    run.handle(Event::Play);
    let shown = running(&mut run, Phase::Starting);
    assert_eq!(
        now(&shown),
        (
            Phase::Starting,
            vec![B12.to_owned(), PADS_UNWATCHED.to_owned()]
        )
    );
    run.handle(Event::Stop);
    run.until("stopped", |screen| screen.stage == Stage::Stopped);
    fs::set_permissions(&class, fs::Permissions::from_mode(0o755)).unwrap();
}

/// C3-m: once the system check names the card, the update check picks larp for its maker.
#[test]
fn the_update_check_learns_the_cards_maker_from_the_system_check() {
    let home = Home::new("play-maker");
    keep(&home, &picked(&home));
    let config = home.folders().config;
    let updates = Arc::new(
        Updates::start(Lists::open(&config), &config, None, false, |_| {})
            .expect("the update thread"),
    );
    let check = FakeCheck::default();
    *check.card.lock().expect("the card") = Some(crate::harness::card(
        sixstar::engine::hardware::Maker::Nvidia,
    ));
    let mut run = Run::start_with(
        &home,
        &check,
        Parts {
            updates: Some(Arc::clone(&updates)),
            ..parts()
        },
    );
    ready(&mut run);
    let larp = updates.for_start().larp.expect("a larp");
    assert_eq!(larp.maker, sixstar::engine::list::CardMaker::Nvidia);
}

/// C3-q: while a game runs from the data folder, changing the data folder away and back returns
/// to it: the running job's claim is this launcher's own, not another launcher's.
#[test]
fn changing_the_data_folder_away_and_back_while_the_game_runs_returns_to_it() {
    let home = Home::new("play-change-data");
    keep(&home, &picked(&home));
    say(&home, "stand-in.sh", "exec sleep 600");
    let other = home.root.join("other-data");
    fs::create_dir_all(&other).expect("make another data folder");
    let bus = crate::chooser::Bus::start(&home.root);
    let _asked = crate::chooser::portal(
        &bus,
        crate::chooser::Answer::InTurn(vec![
            format!("file://{}", other.display()),
            format!("file://{}", home.folders().data.display()),
        ]),
    );
    let mut run = Run::start_with(
        &home,
        &FakeCheck::default(),
        Parts {
            portal: sixstar::ui::Portal::at(bus.address.clone()),
            ..parts()
        },
    );
    ready(&mut run);
    run.handle(Event::Play);
    running(&mut run, Phase::Starting);
    run.handle(Event::ChooseDataFolder);
    let shown = run.until("the other data folder", |screen| {
        screen.more.folders.data_folder.as_deref() == Some(other.as_path())
    });
    assert_eq!(shown.more.folders.data_folder_problem, None);
    assert!(
        other.join("instance.lock").is_file(),
        "the new data folder was not claimed"
    );

    run.handle(Event::ChooseDataFolder);
    let shown = run.until("the first data folder back", |screen| {
        screen.more.folders.data_folder_problem.is_some()
            || screen.more.folders.data_folder.as_deref() == Some(home.folders().data.as_path())
    });
    assert_eq!(
        shown.more.folders.data_folder_problem, None,
        "the launcher refused its own running job's data folder"
    );
    assert_eq!(shown.more.folders.data_folder, Some(home.folders().data));
    assert!(matches!(shown.stage, Stage::Running(_)));

    run.handle(Event::Stop);
    run.until("stopped", |screen| screen.stage == Stage::Stopped);
}

/// C3-e: a data folder choice refused while the window's own game runs leaves the folder in use
/// and the launcher usable, not D9 for its own game, and the settings still save.
#[test]
fn a_refused_data_folder_while_the_game_runs_keeps_the_one_in_use() {
    let home = Home::new("play-refused-change");
    keep(&home, &picked(&home));
    let game = home.games.join("my-game");
    say(&home, "stand-in.sh", "exec sleep 600");
    let bus = crate::chooser::Bus::start(&home.root);
    let _asked = crate::chooser::portal(
        &bus,
        crate::chooser::Answer::InTurn(vec![format!("file://{}", game.display())]),
    );
    let mut run = Run::start_with(
        &home,
        &FakeCheck::default(),
        Parts {
            portal: sixstar::ui::Portal::at(bus.address.clone()),
            ..parts()
        },
    );
    ready(&mut run);
    run.handle(Event::Play);
    running(&mut run, Phase::Starting);
    run.handle(Event::ChooseDataFolder);
    let shown = run.until("the choice refused", |screen| {
        screen.more.folders.data_folder_problem.as_deref() == Some(D3)
    });
    assert_eq!(shown.more.folders.data_folder, Some(home.folders().data));
    assert!(matches!(shown.stage, Stage::Running(_)));

    run.handle(Event::Stop);
    run.until("stopped", |screen| screen.stage == Stage::Stopped);
    run.handle(Event::Allow(Access::Network, true));
    run.until("the switch moved", |screen| {
        screen.allowed.contains(&Access::Network)
    });
    assert!(home.settings().network, "the settings were not saved");
}

/// C3-d: the microphone line shows while the desktop's microphone does not reach the game, and
/// clears once it does.
#[test]
fn the_microphone_line_shows_until_the_microphone_is_back() {
    let home = Home::new("play-microphone");
    keep(&home, &picked(&home));
    say(&home, "stand-in.sh", "exec sleep 600");
    say(&home, "reach.txt", "mic-lost");
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    let shown = run.until("the microphone lost", |screen| {
        matches!(&screen.stage, Stage::Running(running) if running.lines == [A6.to_owned()])
    });
    assert_eq!(now(&shown), (Phase::Starting, vec![A6.to_owned()]));
    say(&home, "reach.txt", "mic-back");
    let shown = run.until(
        "the microphone back",
        |screen| matches!(&screen.stage, Stage::Running(running) if running.lines.is_empty()),
    );
    assert_eq!(now(&shown), (Phase::Starting, Vec::new()));
    run.handle(Event::Stop);
    run.until("stopped", |screen| screen.stage == Stage::Stopped);
}

/// C3-a: the system check is asked again once the report names the card, so the space it judges
/// is the larp for that card.
#[test]
fn the_check_asks_again_for_the_card_the_report_names() {
    let home = Home::new("check-card");
    keep(&home, &picked(&home));
    let config = home.folders().config;
    let key = Lists::open(&config).trusted_key().to_owned();
    let mut list: Value = serde_json::from_str(include_str!("../../src/engine/list/built-in.json"))
        .expect("the built-in list");
    for larp in list["larp"].as_array_mut().expect("the larps") {
        if larp["maker"] == "nvidia" {
            larp["file"]["size"] = 200_000_000.into();
        }
    }
    let lists = Lists::open_from(&config, &key, &list.to_string()).expect("the maker list");
    let updates =
        Arc::new(Updates::start(lists, &config, None, false, |_| {}).expect("the update thread"));
    let check = FakeCheck::default();
    *check.card.lock().expect("the card") = Some(crate::harness::card(
        sixstar::engine::hardware::Maker::Nvidia,
    ));
    let mut run = Run::start_with(
        &home,
        &check,
        Parts {
            updates: Some(updates),
            ..parts()
        },
    );
    ready(&mut run);
    let asked = check.wait_asked(2);
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert_eq!(
        asked[0].to_download, 0,
        "no larp is picked for an unknown card"
    );
    assert_eq!(
        asked[1].to_download,
        5_477_055_997 - 6 * 134_542_175 + 6 * 200_000_000
    );
}

/// C3-a: choosing another Proton asks the system check again, for that build's space.
#[test]
fn the_check_asks_again_for_another_proton_choice() {
    let home = Home::new("check-proton");
    keep(&home, &picked(&home));
    crate::more::proton(
        &home
            .root
            .join(".local/share/Steam/compatibilitytools.d/GE-Proton11-17"),
        Some(crate::more::STEAM_RUNTIME_4),
    );
    let check = FakeCheck::default();
    let mut run = Run::start_with(&home, &check, parts());
    ready(&mut run);
    let before = check.wait_asked(1);
    assert_eq!(before[0].to_download, SPACE_FOR_THE_FIRST_START);
    run.until("the builds listed", |screen| {
        screen.more.proton.builds.len() > 1
    });
    run.handle(Event::PickProton(1));
    let asked = check.wait_asked(2);
    assert_eq!(
        asked[1].to_download,
        before[0].to_download - 6 * 599_002_993
    );
}

/// C3-m: a later system check whose card query fails keeps the maker an earlier check learned.
#[test]
fn a_later_report_without_a_card_keeps_the_known_maker() {
    let home = Home::new("check-maker-kept");
    keep(&home, &picked(&home));
    let config = home.folders().config;
    let updates = Arc::new(
        Updates::start(Lists::open(&config), &config, None, false, |_| {})
            .expect("the update thread"),
    );
    let check = FakeCheck::default();
    *check.card.lock().expect("the card") = Some(crate::harness::card(
        sixstar::engine::hardware::Maker::Nvidia,
    ));
    let mut run = Run::start_with(
        &home,
        &check,
        Parts {
            updates: Some(Arc::clone(&updates)),
            ..parts()
        },
    );
    ready(&mut run);
    check.wait_asked(2);
    assert_eq!(
        updates.for_start().larp.expect("a larp").maker,
        sixstar::engine::list::CardMaker::Nvidia
    );
    // A later check that names no card keeps the maker learned before it.
    *check.card.lock().expect("the card") = None;
    *check.problems.lock().expect("the problems") =
        vec![sixstar::engine::hardware::Problem::CardsUnknown {
            reason: "no answer".to_owned(),
        }];
    run.launcher.came_to_front();
    run.until("the card unknown", |screen| {
        matches!(screen.stage, Stage::Advised(_))
    });
    assert_eq!(
        updates.for_start().larp.expect("a larp").maker,
        sixstar::engine::list::CardMaker::Nvidia
    );
}

/// C3-e, C3-h: a window opened while another program's game runs holds the update check until
/// that game ends; the daily check due then is not asked while the game runs.
#[test]
fn a_window_opened_while_a_game_runs_holds_the_update_check() {
    let home = Home::new("play-external-game");
    let mut settings = picked(&home);
    settings.daily_update_check = true;
    keep(&home, &settings);
    let config = home.folders().config;
    let (told_tx, told_rx) = mpsc::channel();
    let updates = Arc::new(
        Updates::start_held(Lists::open(&config), &config, None, true, move |event| {
            let line = match event {
                update::Event::Checking => "checking",
                update::Event::Checked(Checked::AfterTheGame) => "after the game",
                update::Event::Checked(_) => "checked",
            };
            if told_tx.send(line).is_err() {
                return;
            }
            // The check would ask the hosts next: this test asks none, and the thread waits here
            // until the test binary ends.
            if line == "checking" {
                loop {
                    thread::park();
                }
            }
        })
        .expect("the update thread"),
    );
    fs::create_dir_all(home.folders().data).expect("make the data folder");
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(home.folders().data.join("game.lock"))
        .expect("open the game's lock");
    lock.lock().expect("hold the game's lock");
    let mut run = Run::start_with(
        &home,
        &FakeCheck::default(),
        Parts {
            updates: Some(Arc::clone(&updates)),
            ..parts()
        },
    );
    run.until("running elsewhere", |screen| {
        screen.stage == Stage::Blocked(D9.to_owned())
    });
    // The daily check is due, but a game runs: nothing is asked.
    updates.check_now();
    assert_eq!(
        told_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the update thread was told"),
        "after the game"
    );
    // Once the game is gone, the window leaves D9 and lets the check go without a focus event.
    drop(lock);
    assert_eq!(
        told_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the update thread was told"),
        "checking"
    );
    ready(&mut run);
}

/// C3-p: a data folder chosen in Settings writes nothing into the chosen folder before it
/// is judged, for each slot combination and a folder at, in or around each game path.
#[test]
fn a_data_folder_change_writes_nothing_into_the_chosen_folder_before_its_judgement() {
    let home = Home::new("play-gate-change");
    let game = home.game_folder("my-game");
    let exe = home.exe("my-game/game.exe");
    let loose = home.exe("loose/game.exe");
    let places = [
        ("at the game folder", game.clone(), exe.clone()),
        ("inside the game folder", game.join("sixstar"), exe.clone()),
        ("around the game folder", home.games.clone(), exe),
        ("at the exe", loose.clone(), loose.clone()),
        (
            "inside the exe's place",
            loose.join("sixstar"),
            loose.clone(),
        ),
        ("around the exe", home.games.join("loose"), loose.clone()),
    ];
    let mut cases = Vec::new();
    for (place, data, place_exe) in &places {
        for (slots, folder, chosen_exe) in [
            ("none", None, None),
            ("the folder alone", Some(&game), None),
            ("the exe alone", None, Some(place_exe)),
            ("both", Some(&game), Some(place_exe)),
        ] {
            cases.push((
                *place,
                data.clone(),
                slots,
                folder.cloned(),
                chosen_exe.cloned(),
            ));
        }
    }
    let answers: Vec<String> = cases
        .iter()
        .map(|(_, data, ..)| format!("file://{}", data.display()))
        .collect();
    let bus = crate::chooser::Bus::start(&home.root);
    let _asked = crate::chooser::portal(&bus, crate::chooser::Answer::InTurn(answers));
    let expected = |place: &str, slots: &str| -> Option<&'static str> {
        match (place, slots) {
            (
                "at the game folder"
                | "inside the game folder"
                | "around the game folder"
                | "around the exe",
                "none",
            )
            | ("inside the game folder", "the exe alone")
            | ("around the exe", "the folder alone") => None,
            (
                "at the game folder" | "inside the game folder" | "around the game folder",
                "the folder alone" | "both",
            ) => Some(D3),
            (
                "at the game folder" | "around the game folder" | "around the exe",
                "the exe alone",
            )
            | ("around the exe", "both") => Some(J5),
            ("at the exe", "none" | "the folder alone") => Some(DATA_FOLDER_FILE),
            ("at the exe" | "inside the exe's place", "the exe alone" | "both") => Some(FAULT),
            ("inside the exe's place", "none" | "the folder alone") => Some(DATA_FOLDER_UNOPENED),
            _ => panic!("no expected outcome for {slots}, the data folder {place}"),
        }
    };
    for (place, data, slots, folder, chosen_exe) in cases {
        let mut settings = Settings::default();
        settings.game_folder = folder;
        settings.game_exe = chosen_exe;
        settings.sandbox_off = true;
        keep(&home, &settings);
        let before = tree(&home.games);
        let check = FakeCheck {
            wayland: Some(home.root.join("no-session")),
            ..FakeCheck::default()
        };
        let mut run = Run::start_with(
            &home,
            &check,
            Parts {
                portal: sixstar::ui::Portal::at(bus.address.clone()),
                ..parts()
            },
        );
        run.until("checked", |screen| screen.stage != Stage::Checking);
        run.handle(Event::ChooseDataFolder);
        let shown = run.until("the choice taken", |screen| {
            screen.more.folders.data_folder_problem.is_some()
                || screen.more.folders.data_folder.as_deref() == Some(data.as_path())
        });
        let case = format!("{slots}, the data folder {place}");
        assert_eq!(tree(&home.games), before, "{case}: {shown:?}");
        if let Some(sentence) = expected(place, slots) {
            assert_eq!(
                shown.more.folders.data_folder_problem.as_deref(),
                Some(sentence),
                "{case}: {shown:?}"
            );
            assert_eq!(
                shown.more.folders.data_folder,
                Some(home.folders().data),
                "{case}: {shown:?}"
            );
            assert_eq!(home.settings().data_folder, None, "{case}");
        } else {
            assert_eq!(
                shown.more.folders.data_folder_problem, None,
                "{case}: {shown:?}"
            );
            assert_eq!(
                shown.more.folders.data_folder.as_deref(),
                Some(data.as_path()),
                "{case}: {shown:?}"
            );
            assert_eq!(
                home.settings().data_folder.as_deref(),
                Some(data.as_path()),
                "{case}"
            );
        }
    }
}

/// A window Play records its run in the data folder's history; a damaged record is moved aside
/// beside the new one and Play still starts.
#[test]
fn a_window_play_records_its_run_and_a_damaged_record_lies_beside_the_new_one() {
    let home = Home::new("play-history");
    let mut settings = picked(&home);
    settings.profile = Profile::named("high".to_owned());
    keep(&home, &settings);
    let logs = home.folders().data.join("logs");
    fs::create_dir_all(&logs).expect("make the logs folder");
    let damaged = b"not a history record {";
    fs::write(logs.join("sixstar-history.json"), damaged).expect("write a damaged record");
    say(&home, "stand-in.sh", "echo '[larp exited with code 0]'");
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    let shown = run.until("closed normally", |screen| screen.stage == Stage::Closed);
    assert_eq!(shown.stage, Stage::Closed);
    drop(run);

    assert_eq!(
        fs::read(logs.join("sixstar-history.damaged.json")).expect("the damaged record stays"),
        damaged
    );
    let list: Value = serde_json::from_str(include_str!("../../src/engine/list/built-in.json"))
        .expect("the built-in list");
    let version = list["larp"]
        .as_array()
        .expect("larps")
        .iter()
        .find(|larp| larp["system"] == "linux")
        .and_then(|larp| larp["version"].as_str())
        .expect("a Linux larp version");
    let mut state = State::open(home.folders()).expect("the folders are let go");
    let data = state.judge().expect("the data folder");
    let record = history::Record::open(&data).expect("open the history");
    assert_eq!(record.runs().len(), 1);
    let run = record.last().expect("the run");
    assert_eq!(run.ending, history::Ending::ByItself);
    assert_eq!(run.build.name, "larp");
    assert_eq!(run.build.version, version);
    assert_eq!(
        run.preset,
        Some(history::PresetInfo {
            id: Some("high".to_owned()),
            name: "High".to_owned(),
        })
    );
    assert_eq!(record.total(), run.length);
}

/// The fake setup, with the own build's prepared program in larp's place.
fn prepared_own(
    data: &DataFolder,
    files: &Files,
    host: &Host,
    cancel: &Cancel,
    report: &mut dyn FnMut(Setup),
) -> Result<Ready, SetupError> {
    let mut ready = prepared(data, files, host, cancel, report)?;
    ready.larp_exe = data.path().join(
        "tools/.setup/makers/64be97e313cbac9005a9b7054a6db4b1cd7841bf6f91ebcb94a5dd8dd5f538ce/\
         v2.0.0/bin/larp.exe",
    );
    Ok(ready)
}

/// Pressing Play with the played own build installed starts exactly its prepared program.
#[test]
fn play_starts_the_own_builds_program_from_the_window() {
    const LINK: &str = "https://forge.example/maker/larp";
    const ID: &str = "larp-64be97e313cbac9005a9b7054a6db4b1";
    const PREPARED: &str = "tools/.setup/makers/\
        64be97e313cbac9005a9b7054a6db4b1cd7841bf6f91ebcb94a5dd8dd5f538ce/v2.0.0/bin/larp.exe";

    let home = Home::new("play-own-program");
    let data = home.folders().data;
    let prepared_program = data.join(PREPARED);
    fs::create_dir_all(prepared_program.parent().expect("parent")).expect("the prepared folder");
    fs::write(&prepared_program, b"MZ").expect("the prepared program");
    // The own build is installed under its maker's folder, as the window's install leaves it.
    let maker =
        data.join("tools/maker-64be97e313cbac9005a9b7054a6db4b1cd7841bf6f91ebcb94a5dd8dd5f538ce");
    fs::create_dir_all(maker.join("v2.0.0/files/bin")).expect("the installed files");
    fs::write(maker.join("v2.0.0/files/bin/larp.exe"), b"MZ").expect("the installed program");
    fs::write(
        maker.join("v2.0.0/record.json"),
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
        maker.join(".installed.json"),
        serde_json::json!({
            "version": "v2.0.0",
            "published": 100,
            "fraction": "",
            "source": {
                "id": "larp",
                "repository": LINK,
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
    let mut settings = picked(&home);
    settings.own_builds.add(LINK, true);
    settings.own_builds.set_program(ID, "bin/larp.exe");
    settings.build = Some(ID.to_owned());
    keep(&home, &settings);
    say(
        &home,
        "stand-in.sh",
        "printf 'SIXSTAR_LARP=%s\\n' \"$SIXSTAR_LARP\"\necho '[larp exited with code 0]'",
    );
    let setup = Parts {
        prepare: prepared_own,
        ..parts()
    };
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    run.play_on_small_display();
    run.until("closed normally", |screen| screen.stage == Stage::Closed);
    let log = run_log(&home);
    let line = log
        .lines()
        .find(|line| line.starts_with("SIXSTAR_LARP="))
        .unwrap_or_else(|| panic!("no SIXSTAR_LARP line in {log:?}"));
    let absolute = fs::canonicalize(&prepared_program).expect("the prepared program's path");
    let expected = format!(
        "SIXSTAR_LARP=Z:{}",
        absolute.to_string_lossy().replace('/', "\\")
    );
    assert_eq!(line, expected, "{log}");
}

/// K-4b: with a build chosen, the video memory warning and the resolution the game starts with
/// are those of the swapped value, not the person's refused one.
#[test]
fn a_builds_swapped_resolution_is_the_one_warned_about_and_started() {
    let key = signed::Key::new();
    let built_in = include_str!("../../src/engine/list/built-in.json");
    let mut list: Value = serde_json::from_str(built_in).expect("the built-in list");
    list["serial"] = 1.into();
    list["presets"] = serde_json::json!([{
        "id": "custom", "name": "Custom", "line": "No fixed size.",
        "memory_from": 0, "ram_from": 8192, "cores_from": 4,
        "settings": [],
        "needs": [
            {"output": {"width": 3840, "height": 1200}, "video_memory": 100, "source": "test"},
            {"output": {"width": 3440, "height": 1440}, "video_memory": 7000, "source": "test"},
        ]
    }]);
    list["builds"] = serde_json::json!([{
        "id": "vodka-continued",
        "name": "Vodka Continued",
        "line": "1.1.5.",
        "repository": "https://github.com/maker/vodka",
        "executable": "bin/larp.exe",
        "systems": ["linux"],
        "unread": ["LARP_RESOLUTION"],
        "swaps": {"LARP_RESOLUTION": {"3840x1200": "3440x1440"}},
    }]);
    let text = list.to_string();
    let signature = key.sign(text.as_bytes());
    let home = Home::new("build-swapped-resolution");
    let config = home.folders().config;
    let mut settings = picked(&home);
    settings.profile = Profile::named("custom".to_owned());
    settings
        .profile_switches
        .insert("LARP_RESOLUTION".to_owned(), "3840x1200".to_owned());
    settings.build = Some("vodka-continued".to_owned());
    let mut lists = Lists::open_from(&config, &key.public, built_in).expect("the test list");
    assert_eq!(
        lists.accept(text.as_bytes(), &signature).unwrap(),
        Accepted::New
    );
    let build = lists.current().builds[0].clone();
    let source = builds::Source::of(&build);
    settings
        .warned_sources
        .insert("vodka-continued".to_owned(), source.clone());
    keep(&home, &settings);
    let data = home.folders().data;
    let maker = data.join("tools").join(format!("maker-{}", source.key()));
    fs::create_dir_all(maker.join("v1.1.5/files/bin")).expect("the build's folder");
    fs::write(maker.join("v1.1.5/files/bin/larp.exe"), b"MZ").expect("the program");
    fs::write(
        maker.join("v1.1.5/record.json"),
        serde_json::json!({
            "sha256": "0".repeat(64),
            "kind": "Zip",
            "entries": [],
        })
        .to_string(),
    )
    .expect("the version's record");
    fs::write(
        maker.join(".installed.json"),
        serde_json::json!({
            "source": source,
            "name": "Vodka Continued",
            "version": "v1.1.5",
            "published": 1,
            "fraction": "",
            "alternate": false,
            "sha256": "0".repeat(64),
        })
        .to_string(),
    )
    .expect("the installed record");
    let updates = Updates::start(lists, &config, None, false, |_| {}).expect("the update thread");
    let (screen, log) = play_at(&home, 6144, &settings, Some(Arc::new(updates)));
    assert_output(&log, "3440x1440", "the swapped resolution");
    crate::harness::assert_memory_warning(&screen, Some(["6.0", "6.9"]));
}
