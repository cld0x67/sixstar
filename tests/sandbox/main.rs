//! Asks a probe inside the sandbox what it reaches, and the same probe outside as the control.
//!
//! These tests fail where bubblewrap is missing or may not make namespaces: a run that cannot show
//! the protection must not look like one that did. A machine that cannot run them leaves them out
//! by name, with nextest's `-E 'not binary(sandbox)'` for example, which counts them as skipped.

#![cfg(target_os = "linux")]

mod compositor;
mod connection;
mod controllers;
mod fixture;
mod mods;
mod pad_watch;
mod probe;
mod saves;
mod trees;

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::net::TcpListener;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};
use sixstar::engine::sandbox::{self, Devices, PadWatch, RawNodes, Running, Sandbox, SteamLists};

use fixture::{
    Fixture, GIVEN, KEY, LEAVE, Launcher, SOCKETS, answer_at, be_the_launcher, extra, outside,
    wait_until,
};
use probe::{NESTED_QUESTIONS, SECRET};

#[test]
#[ignore = "the program that the other tests start inside and outside the sandbox"]
fn probe() {
    probe::answer_all();
}

#[test]
#[ignore = "the launcher that the other tests start, to end it or to change what it runs in"]
fn launcher() {
    be_the_launcher();
}

/// One question per line of `text`, without the source's own indentation.
fn questions(text: &str) -> Vec<String> {
    text.lines()
        .map(|line| line.trim().to_owned())
        .filter(|line| !line.is_empty())
        .collect()
}

/// The question and answer lines, written as the questions are.
fn lines(text: &str) -> String {
    questions(text).join("\n")
}

#[test]
fn only_the_described_folders_of_the_person_exist() {
    let fixture = Fixture::new();
    fixture.open_session();
    let root = fixture.root.display();
    let data = fixture.path("home/.local/share/launcher");
    let data = data.display();
    let questions = questions(&format!(
        "list {root}
         list {root}/home
         list {data}
         read {root}/home/Documents/letter
         read {data}/game/letter
         read {root}/home/.config/launcher/settings
         read {root}/disk/mods/mod"
    ));
    assert_eq!(
        fixture.inside(&questions),
        lines(&format!(
            "list {root} = disk home
             list {root}/home = .local
             list {data} = game tools
             read {root}/home/Documents/letter = No such file or directory
             read {data}/game/letter = No such file or directory
             read {root}/home/.config/launcher/settings = No such file or directory
             read {root}/disk/mods/mod = No such file or directory"
        ))
    );
    assert_eq!(
        fixture.outside(&questions),
        lines(&format!(
            "list {root} = disk home output run
             list {root}/home = .config .local Documents
             list {data} = game logs tools
             read {root}/home/Documents/letter = private
             read {data}/game/letter = private
             read {root}/home/.config/launcher/settings = sandbox on
             read {root}/disk/mods/mod = a mod"
        ))
    );
}

/// The kernel's own list of mounts, so a folder that the test above does not name shows here.
#[test]
fn nothing_but_the_description_and_the_system_is_mounted() {
    let fixture = Fixture::new();
    fixture.open_session();
    let root = fixture.root.display().to_string();
    let mut sandbox = fixture.sandbox(&["mounts ro".to_owned(), "mounts rw".to_owned()]);
    sandbox.extra = vec![
        extra(fixture.path("disk/mods"), false),
        extra(fixture.path("disk/recordings"), true),
    ];
    let output = probe::answers(&fixture::text(fixture.run(&sandbox)));
    let (read_only, writable) = output.split_once('\n').unwrap();

    let user = rustix::process::getuid().as_raw();
    let mut expected: BTreeSet<String> = [
        "disk/mods",
        "disk/original",
        "disk/title.exe",
        "home/.local/share/launcher/tools",
    ]
    .map(|path| format!("{root}/{path}"))
    .into();
    expected.extend(["/".to_owned(), "/usr".to_owned()]);
    expected.insert(format!("/run/user/{user}/wayland-0"));
    expected.insert(sandbox.program.display().to_string());
    // A system without merged folders shows these beside `/usr`.
    expected.extend(
        ["/bin", "/lib", "/lib32", "/lib64", "/libx32", "/sbin"]
            .map(Path::new)
            .iter()
            .filter(|path| path.is_dir() && !path.is_symlink())
            .map(|path| path.display().to_string()),
    );
    let found: BTreeSet<String> = read_only
        .split(' ')
        .skip(3)
        .map(ToOwned::to_owned)
        .collect();
    assert_eq!(found, expected);
    assert_eq!(
        writable,
        format!(
            "mounts rw = /dev {root}/disk/recordings {root}/home/.local/share/launcher/game \
             /proc /run /tmp /var/tmp"
        )
        .split(' ')
        .collect::<Vec<_>>()
        .join(" ")
    );
}

#[test]
fn only_the_game_folder_and_writable_extra_folders_take_writes() {
    let fixture = Fixture::new();
    fixture.open_session();
    let root = fixture.root.display();
    let game = fixture.game();
    let game = game.display();
    let tools = fixture.path("home/.local/share/launcher/tools");
    let tools = tools.display();
    let questions = questions(&format!(
        "read {game}/data
         read {game}/runner
         read {game}/title.exe
         read {root}/disk/mods/mod
         write {game}/data
         write {game}/runner
         write {game}/title.exe
         write {tools}
         write {root}/disk/original
         write {root}/disk/title.exe
         write {root}/disk/mods
         write {root}/home
         write /usr
         write /etc
         write {root}/disk/recordings
         write {game}/home
         write {game}"
    ));
    let mut sandbox = fixture.sandbox(&questions);
    sandbox.extra = vec![
        extra(fixture.path("disk/mods"), false),
        extra(fixture.path("disk/recordings"), true),
    ];
    let inside = probe::answers(&fixture::text(fixture.run(&sandbox)));
    assert_eq!(
        inside,
        lines(&format!(
            "read {game}/data = game data
             read {game}/runner = a tool
             read {game}/title.exe = MZ
             read {root}/disk/mods/mod = a mod
             write {game}/data = Read-only file system
             write {game}/runner = Read-only file system
             write {game}/title.exe = Read-only file system
             write {tools} = Read-only file system
             write {root}/disk/original = Read-only file system
             write {root}/disk/title.exe = Read-only file system
             write {root}/disk/mods = Read-only file system
             write {root}/home = Read-only file system
             write /usr = Read-only file system
             write /etc = Read-only file system
             write {root}/disk/recordings = ok
             write {game}/home = ok
             write {game} = ok"
        ))
    );
    for path in [
        "disk/recordings/written",
        "home/.local/share/launcher/game/written",
    ] {
        assert!(fixture.path(path).exists(), "{path} did not reach the disk");
    }

    // The folders of the system belong to root, so the control leaves them out.
    let own: Vec<String> = questions
        .into_iter()
        .filter(|question| question.contains(&*fixture.root.to_string_lossy()))
        .collect();
    let refused: Vec<_> = fixture
        .outside(&own)
        .lines()
        .filter(|line| line.contains("Read-only") || line.contains("denied"))
        .map(ToOwned::to_owned)
        .collect();
    assert_eq!(refused, Vec::<String>::new());
}

/// A folder of the person that holds the launcher's data folder as well: the game's folder in it
/// stays writable.
#[test]
fn readable_folder_around_the_game_folder_does_not_lock_it() {
    let fixture = Fixture::new();
    fixture.open_session();
    let share = fixture.path("home/.local/share");
    let mut sandbox = fixture.sandbox(&[
        format!("write {}", share.display()),
        format!("write {}", fixture.game().display()),
    ]);
    sandbox.extra = vec![extra(share.clone(), false)];
    let inside = probe::answers(&fixture::text(fixture.run(&sandbox)));
    let expected = format!(
        "write {} = Read-only file system\nwrite {} = ok",
        share.display(),
        fixture.game().display()
    );
    assert_eq!(inside, expected);
}

#[test]
fn no_socket_and_no_network_of_the_host_is_reached() {
    let fixture = Fixture::new();
    fixture.open_session();
    let name = fixture.open_abstract();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let loopback = listener.local_addr().unwrap();
    answer_at(listener, "host loopback");
    let user = rustix::process::getuid().as_raw();
    let run = fixture.path("run");
    let mut asked = vec![format!("abstract {name}"), format!("tcp {loopback}")];
    asked.extend(SOCKETS.map(|socket| format!("unix {}", run.join(socket).display())));
    let shared = asked.len();
    asked.extend(questions(&format!(
        "unix /run/user/{user}/wayland-0
         list /run
         list /run/user/{user}
         list /tmp/.X11-unix
         interfaces
         list /sys/class/net
         abstract-sockets
         route 192.0.2.1:9
         open /dev/vsock"
    )));
    let missing = |socket: &str| {
        format!(
            "unix {} = No such file or directory\n",
            run.join(socket).display()
        )
    };
    assert_eq!(
        fixture.inside(&asked),
        format!(
            "abstract {name} = Connection refused\n\
             tcp {loopback} = Connection refused\n\
             {}\
             unix /run/user/{user}/wayland-0 = wayland-7\n\
             list /run = user\n\
             list /run/user/{user} = wayland-0\n\
             list /tmp/.X11-unix = No such file or directory\n\
             interfaces = lo\n\
             list /sys/class/net = No such file or directory\n\
             abstract-sockets = 0\n\
             route 192.0.2.1:9 = Network is unreachable\n\
             open /dev/vsock = No such file or directory",
            SOCKETS.map(missing).concat()
        )
    );

    let answered = |socket: &str| format!("unix {} = {socket}\n", run.join(socket).display());
    assert_eq!(
        fixture.outside(&asked[..shared]) + "\n",
        format!(
            "abstract {name} = abstract\n\
             tcp {loopback} = host loopback\n\
             {}",
            SOCKETS.map(answered).concat()
        )
    );
    let outside = fixture.outside(&["abstract-sockets".to_owned()]);
    assert_ne!(outside, "abstract-sockets = 0");
}

#[test]
fn only_the_graphics_devices_of_the_host_are_there() {
    let fixture = Fixture::new();
    fixture.open_session();
    let host = fixture::names("/dev");
    let graphics: Vec<_> = host
        .iter()
        .filter(|name| *name == "dri" || *name == "ntsync" || name.starts_with("nvidia"))
        .cloned()
        .collect();
    // As the launcher chooses: under a watch where the host lets one begin.
    let (watch, chosen) = match PadWatch::begin(&Devices::host()) {
        Ok(mut watch) => {
            let chosen = watch.select(SteamLists::Absent, RawNodes::Withheld);
            (Some(watch), chosen)
        }
        Err(_) => (
            None,
            sandbox::select_controllers(&Devices::host(), SteamLists::Absent, RawNodes::Withheld),
        ),
    };
    let keyboard_or_mouse = controllers::host_keyboard_or_mouse();
    for event in &keyboard_or_mouse {
        let inside = PathBuf::from(format!("/dev/input/{event}"));
        assert!(
            !chosen.iter().any(|node| node.inside == inside),
            "{event} is marked as a keyboard or a mouse and was chosen"
        );
    }
    let control_input = fixture.outside(&["list /dev/input".to_owned()]);
    let listed: Vec<&str> = match control_input.split_once(" = ") {
        Some((_, names)) => names.split(' ').collect(),
        None => Vec::new(),
    };
    for event in &keyboard_or_mouse {
        assert!(
            listed.contains(&event.as_str()),
            "{event} is not listed outside: {control_input}"
        );
    }

    let mut events: Vec<String> = chosen
        .iter()
        .filter_map(|node| node.inside.strip_prefix("/dev/input").ok())
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    events.sort_unstable();
    let input = if events.is_empty() {
        "No such file or directory".to_owned()
    } else {
        events.join(" ")
    };
    let mut asked = vec![
        "list /dev".to_owned(),
        "list /dev/pts".to_owned(),
        "list /dev/input".to_owned(),
    ];
    let mut answers = vec![
        format!("list /dev = {}", controllers::expected_dev(&chosen)),
        "list /dev/pts = ptmx".to_owned(),
        format!("list /dev/input = {input}"),
    ];
    let cards = render_nodes()
        .into_iter()
        .map(|name| format!("/dev/dri/{name}"));
    let synchronisation = graphics
        .iter()
        .filter(|name| *name == "ntsync")
        .map(|name| format!("/dev/{name}"));
    for node in cards.chain(synchronisation) {
        answers.push(format!("open {node} = ok"));
        asked.push(format!("open {node}"));
    }
    let mut sandbox = fixture.sandbox(&asked);
    sandbox.controllers = chosen;
    let output = match watch {
        Some(watch) => fixture.run_watched(&sandbox, watch),
        None => fixture.run(&sandbox),
    };
    assert_eq!(probe::answers(&fixture::text(output)), answers.join("\n"));

    let control = fixture.outside(&asked);
    let seen = control.lines().next().unwrap();
    assert_eq!(seen, format!("list /dev = {}", host.join(" ")));
    assert_ne!(seen, answers[0]);
}

#[test]
fn card_is_described_and_no_other_hardware() {
    let fixture = Fixture::new();
    fixture.open_session();
    // A machine without a graphics card has less to show.
    let shown = |folder: &str, names: &str| {
        let there: Vec<_> = names
            .split(' ')
            .filter(|name| Path::new(folder).join(name).exists())
            .collect();
        match there[..] {
            [] => format!("list {folder} = No such file or directory"),
            _ => format!("list {folder} = {}", there.join(" ")),
        }
    };
    // Of the kernel's modules, NVIDIA's alone, where the host has them.
    let nvidia: Vec<String> = fixture::names("/sys/module")
        .into_iter()
        .filter(|name| name.starts_with("nvidia"))
        .collect();
    let (sys, modules) = if nvidia.is_empty() {
        (
            "bus class dev devices",
            "list /sys/module = No such file or directory".to_owned(),
        )
    } else {
        (
            "bus class dev devices module",
            format!("list /sys/module = {}", nvidia.join(" ")),
        )
    };
    let asked = questions(
        "list /sys
         list /sys/bus
         list /sys/class
         list /sys/devices/virtual
         list /sys/firmware
         list /sys/module",
    );
    assert_eq!(
        fixture.inside(&asked),
        [
            shown("/sys", sys),
            shown("/sys/bus", "pci"),
            shown("/sys/class", "drm"),
            "list /sys/devices/virtual = No such file or directory".to_owned(),
            "list /sys/firmware = No such file or directory".to_owned(),
            modules,
        ]
        .join("\n")
    );
    let control = fixture.outside(&asked[2..3]);
    assert!(
        control.contains(" input ") && control.contains(" net "),
        "{control}"
    );

    for card in render_nodes() {
        let vendor = [format!("read /sys/class/drm/{card}/device/vendor")];
        let inside = fixture.inside(&vendor);
        assert_eq!(inside, fixture.outside(&vendor));
        assert!(inside.contains(" = 0x"), "{inside}");
    }
}

fn render_nodes() -> Vec<String> {
    probe::names(Path::new("/dev/dri"))
        .unwrap_or_default()
        .into_iter()
        .filter(|name| name.starts_with("renderD"))
        .collect()
}

/// The launcher holds a secret in its environment, its key ring and an open file. None of them
/// arrives, and neither does one in the environment of a process that the game can see.
#[test]
fn nothing_that_the_launcher_holds_crosses() {
    let fixture = Fixture::new();
    fixture.open_session();
    let asked = questions(&format!(
        "environment
         environments
         files
         key {KEY}"
    ));
    let mut launcher = fixture.launcher(&[], &asked);
    launcher
        .env_clear()
        .envs(
            fixture
                .launcher(&[], &asked)
                .get_envs()
                .filter_map(|(name, value)| Some((name, value?))),
        )
        .envs([
            ("LANG", "C.UTF-8"),
            ("LC_TIME", "en_DK.UTF-8"),
            ("TZ", ":/etc/localtime"),
        ])
        .envs(
            [
                "API_TOKEN",
                "AWS_SECRET_ACCESS_KEY",
                "LARP_TOKEN",
                "LC_TOKEN",
                "PROTON_PASS_TOKEN",
                "VK_ACCESS_TOKEN",
                "DBUS_SESSION_BUS_ADDRESS",
                "DISPLAY",
                "HOME",
                "USER",
                "WAYLAND_SOCKET",
            ]
            .map(|name| (name, SECRET)),
        );
    assert!(launcher.status().unwrap().success());
    let user = rustix::process::getuid().as_raw();
    let game = fixture.game();
    assert_eq!(
        fixture.answers(),
        format!(
            "environment = HOME={game}/home LANG=C.UTF-8 LC_TIME=en_DK.UTF-8 LOGNAME=player \
             PATH=/usr/local/bin:/usr/bin:/bin:/run/current-system/sw/bin:\
             /run/current-system/profile/bin PROTON_ENABLE_WAYLAND=1 TZ=:/etc/localtime \
             UMU_RUNTIME_UPDATE=0 USER=player WAYLAND_DISPLAY=wayland-0 \
             XDG_RUNTIME_DIR=/run/user/{user}\n\
             environments = no secret in 2\n\
             files = 0 1 2\n\
             key {KEY} = Required key not available",
            game = game.display()
        )
    );

    let outside = outside(
        Command::new(std::env::current_exe().unwrap()).env("API_TOKEN", SECRET),
        &["environments".to_owned()],
    );
    assert_eq!(outside, "environments = a secret");
}

/// Steam Input's flag reaches the game; its two pad-hiding lists reach it only while the flag is
/// set; every other `SDL_*` name of the launcher's environment stays out, a missing one stays out
/// too, and a value the start sets itself wins.
#[test]
fn steam_pad_hiding_variables_cross_the_sandbox_and_other_sdl_names_stay_out() {
    let fixture = Fixture::new();
    fixture.open_session();
    let asked = questions("environment");
    let user = rustix::process::getuid().as_raw();
    let game = fixture.game();
    let expected = |variables: &[(&str, &str)]| {
        let mut entries: Vec<(String, String)> = [
            ("HOME".to_owned(), format!("{}/home", game.display())),
            ("LANG".to_owned(), "C.UTF-8".to_owned()),
            ("LOGNAME".to_owned(), "player".to_owned()),
            (
                "PATH".to_owned(),
                "/usr/local/bin:/usr/bin:/bin:/run/current-system/sw/bin:\
                 /run/current-system/profile/bin"
                    .to_owned(),
            ),
            ("PROTON_ENABLE_WAYLAND".to_owned(), "1".to_owned()),
            ("UMU_RUNTIME_UPDATE".to_owned(), "0".to_owned()),
            ("USER".to_owned(), "player".to_owned()),
            ("WAYLAND_DISPLAY".to_owned(), "wayland-0".to_owned()),
            ("XDG_RUNTIME_DIR".to_owned(), format!("/run/user/{user}")),
        ]
        .into_iter()
        .chain(
            variables
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned())),
        )
        .collect();
        entries.sort();
        let joined = entries
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join(" ");
        format!("environment = {joined}")
    };
    let run_launcher = |environment: &[(&str, &str)]| {
        let mut launcher = fixture.launcher(&[], &asked);
        let status = launcher
            .env_clear()
            .envs(
                fixture
                    .launcher(&[], &asked)
                    .get_envs()
                    .filter_map(|(name, value)| Some((name, value?))),
            )
            .envs(environment.iter().copied())
            .status()
            .expect("start the launcher");
        assert!(status.success());
        fixture.answers()
    };

    assert_eq!(
        run_launcher(&[
            ("LANG", "C.UTF-8"),
            ("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", "1"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES", "0x045e/0x02ea"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT", "0x28de/0x11ff"),
            ("SDL_VIDEODRIVER", "wayland"),
            (
                "SDL_GAMECONTROLLERCONFIG",
                "03000000000000000000000000000000,pad,a:b0,",
            ),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXTRA", "0x1234/0x5678"),
        ]),
        expected(&[
            ("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", "1"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES", "0x045e/0x02ea"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT", "0x28de/0x11ff"),
        ])
    );
    assert_eq!(
        run_launcher(&[
            ("LANG", "C.UTF-8"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES", "0x045e/0x02ea"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT", "0x28de/0x11ff"),
        ]),
        expected(&[])
    );
    for flag in ["0", ""] {
        assert_eq!(
            run_launcher(&[
                ("LANG", "C.UTF-8"),
                ("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", flag),
                ("SDL_GAMECONTROLLER_IGNORE_DEVICES", "0x045e/0x02ea"),
                ("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT", "0x28de/0x11ff"),
            ]),
            expected(&[("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", flag)]),
            "{flag:?}"
        );
    }
    assert_eq!(
        run_launcher(&[
            ("LANG", "C.UTF-8"),
            ("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", "1"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES", "0x045e/0x02ea"),
        ]),
        expected(&[
            ("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", "1"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES", "0x045e/0x02ea"),
        ])
    );
    assert_eq!(
        run_launcher(&[
            ("LANG", "C.UTF-8"),
            ("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", "1"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT", "0x28de/0x11ff"),
        ]),
        expected(&[
            ("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", "1"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT", "0x28de/0x11ff"),
        ])
    );
    assert_eq!(
        run_launcher(&[
            ("LANG", "C.UTF-8"),
            ("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", "1"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES", ""),
        ]),
        expected(&[
            ("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", "1"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES", ""),
        ])
    );
    assert_eq!(
        run_launcher(&[
            ("LANG", "C.UTF-8"),
            ("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", "1"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES", "0x045e/0x02ea"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT", "0x28de/0x11ff"),
            (
                GIVEN,
                "SDL_GAMECONTROLLER_IGNORE_DEVICES=0x1234/0x5678\n\
                 SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT=0x9abc/0xdef0",
            ),
        ]),
        expected(&[
            ("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", "1"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES", "0x1234/0x5678"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT", "0x9abc/0xdef0"),
        ])
    );
    assert_eq!(
        run_launcher(&[
            ("LANG", "C.UTF-8"),
            ("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", "1"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES", "0x045e/0x02ea"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT", "0x28de/0x11ff"),
            (GIVEN, "SDL_GAMECONTROLLER_IGNORE_DEVICES=0x1234/0x5678"),
        ]),
        expected(&[
            ("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", "1"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES", "0x1234/0x5678"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT", "0x28de/0x11ff"),
        ])
    );
}

#[test]
fn host_has_no_name_and_no_process_inside() {
    let fixture = Fixture::new();
    fixture.open_session();
    let asked = questions(
        "read /proc/sys/kernel/hostname
         read /etc/hostname
         read /etc/hosts
         read /etc/machine-id
         read /etc/passwd
         read /etc/fstab
         processes",
    );
    let group = rustix::process::getgid().as_raw();
    let user = rustix::process::getuid().as_raw();
    assert_eq!(
        fixture.inside(&asked),
        lines(&format!(
            "read /proc/sys/kernel/hostname = sandbox
             read /etc/hostname = sandbox
             read /etc/hosts = 127.0.0.1 localhost sandbox | ::1 localhost
             read /etc/machine-id =
             read /etc/passwd = player:x:{user}:{group}::{home}/home:/bin/sh \
             | nobody:x:65534:65534::/:/usr/bin/false
             read /etc/fstab = No such file or directory
             processes = bwrap {probe}",
            home = fixture.game().display(),
            probe = fixture::process_name(),
        ))
        .replace("machine-id =", "machine-id = ")
    );

    let control = fixture.outside(&asked);
    let mut control = control.lines();
    assert_ne!(
        control.next(),
        Some("read /proc/sys/kernel/hostname = sandbox")
    );
    let processes = control.last().unwrap();
    assert!(processes.split(' ').count() > 10, "{processes}");
}

/// The trust stores of TLS are there; the folders beside them, where keys are kept, are not.
#[test]
fn only_the_public_certificates_of_the_system_are_there() {
    let fixture = Fixture::new();
    fixture.open_session();
    let public = [
        ("/etc/ssl", "cert.pem certs openssl.cnf"),
        ("/etc/pki", "ca-trust tls"),
        ("/etc/pki/tls", "cert.pem certs openssl.cnf"),
    ];
    let asked: Vec<_> = public
        .iter()
        .map(|(folder, _)| format!("list {folder}"))
        .collect();
    let expected = public.map(|(folder, names)| {
        let there: Vec<_> = names
            .split(' ')
            .filter(|name| Path::new(folder).join(name).exists())
            .collect();
        match there[..] {
            [] => format!("list {folder} = No such file or directory"),
            _ => format!("list {folder} = {}", there.join(" ")),
        }
    });
    assert_eq!(fixture.inside(&asked), expected.join("\n"));

    // This machine keeps a folder for keys beside the certificates.
    let control = fixture.outside(&asked[..1]);
    assert!(
        control.split(' ').any(|name| name == "private"),
        "{control}"
    );
}

/// Names that a shell, an option parser or a text type would change. None holds a colon, which the
/// sandbox refuses in a folder.
const NAMES: [&[u8]; 9] = [
    b"two words",
    b"-rf",
    b"--bind",
    b"'single' \"double\"",
    b"$HOME `id` $(id)",
    b"back\\slash*?",
    b"line\nbreak",
    b"a=b",
    b"\xc5\xbe\xf0\x9f\x8e\xae \xff\xfe",
];

#[test]
fn paths_and_arguments_arrive_exactly() {
    for name in NAMES {
        let name = OsStr::from_bytes(name);
        let fixture = Fixture::new();
        fixture.open_session();
        let folder = fixture.path("disk").join(name);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(name), "content").unwrap();
        // The program lies in the folder as well, under its own name because some systems build
        // many programs into one that reads it.
        let program = folder.join("cat");
        fs::copy("/usr/bin/cat", &program).unwrap();
        let game = fixture.path("data").join(name);
        fs::create_dir_all(&game).unwrap();

        let arguments = [
            "/proc/self/cmdline".into(),
            "/proc/self/environ".into(),
            "--".into(),
            folder.join(name).into_os_string(),
            OsString::from("-"),
            OsString::new(),
            name.to_owned(),
            OsString::from("a:b"),
        ];
        let mut sandbox = fixture.sandbox(&[]);
        sandbox.read_only.push(folder);
        sandbox.game = game.clone();
        sandbox.environment = vec![("LARP_NAME".into(), name.to_owned())];
        sandbox.program = program.clone();
        sandbox.arguments = arguments.to_vec();
        let output = fixture.run(&sandbox);

        let mut command_line = Vec::new();
        for word in [program.into_os_string()].iter().chain(&arguments) {
            command_line.extend(word.as_bytes());
            command_line.push(0);
        }
        let (start, rest) = output.split_at(command_line.len().min(output.len()));
        assert_eq!(OsStr::from_bytes(start), OsStr::from_bytes(&command_line));
        for (variable, value) in [
            (b"LARP_NAME=".as_slice(), name.as_bytes()),
            (b"HOME=", game.join("home").as_os_str().as_bytes()),
        ] {
            let expected = [b"\0", variable, value, b"\0"].concat();
            let found = rest.windows(expected.len()).any(|part| part == expected);
            assert!(found, "{name:?}: {:?}", OsStr::from_bytes(rest));
        }
        assert!(
            rest.windows(7).any(|part| part == b"content"),
            "{name:?}: {:?}",
            OsStr::from_bytes(rest)
        );
        assert!(game.join("home").is_dir(), "{name:?}");
    }
}

#[test]
fn folder_behind_a_link_is_found_under_both_names() {
    let fixture = Fixture::new();
    fixture.open_session();
    symlink(fixture.path("disk"), fixture.path("drive")).unwrap();
    symlink(fixture.path("home"), fixture.path("person")).unwrap();
    let root = fixture.root.display();
    let asked = questions(&format!(
        "read {root}/drive/original/data
         read {root}/disk/original/data
         read {root}/drive/title.exe
         read {root}/person/.local/share/launcher/game/save
         write {root}/person/.local/share/launcher/game"
    ));
    let mut sandbox = fixture.sandbox(&asked);
    sandbox.game = fixture.path("person/.local/share/launcher/game");
    sandbox.read_only = vec![
        fixture.path("drive/original"),
        fixture.path("drive/title.exe"),
        sandbox.program.clone(),
    ];
    assert_eq!(
        probe::answers(&fixture::text(fixture.run(&sandbox))),
        lines(&format!(
            "read {root}/drive/original/data = game data
             read {root}/disk/original/data = game data
             read {root}/drive/title.exe = MZ
             read {root}/person/.local/share/launcher/game/save = a save
             write {root}/person/.local/share/launcher/game = ok"
        ))
    );
}

#[test]
fn container_inside_the_sandbox_works() {
    let fixture = Fixture::new();
    fixture.open_session();
    let game = fixture.game();
    let user = rustix::process::getuid().as_raw();
    let mut sandbox = fixture.sandbox(&[format!("container {}", game.display())]);
    let nested = format!(
        "processes\nread /etc/machine-id\nunix /run/user/{user}/wayland-0\nwrite {}\nread /etc/hostname",
        game.display()
    );
    sandbox
        .environment
        .push((NESTED_QUESTIONS.into(), nested.into()));
    assert_eq!(
        probe::answers(&fixture::text(fixture.run(&sandbox))),
        format!(
            "container {game} = processes = bwrap {probe}, read /etc/machine-id = , \
             unix /run/user/{user}/wayland-0 = wayland-7, write {game} = ok, \
             read /etc/hostname = sandbox",
            game = game.display(),
            probe = fixture::process_name(),
        )
    );
}

/// What the tests on the end of a sandbox ask: processes that are hard to end, then no end.
fn restless() -> Vec<String> {
    questions("leave-children\nnamespace\nstay")
}

fn wait_for_the_children(fixture: &Fixture) {
    wait_until("the probe stays", || {
        fixture.answers().contains("namespace")
    });
    let mut found = fixture.processes();
    found.sort_unstable();
    let probe = fixture::process_name();
    assert_eq!(
        found,
        ["bwrap", "bwrap", &probe, "sh", "sleep", "sleep", "sleep"]
    );
}

/// The time until the last process is gone, which must be under two seconds.
fn assert_all_end(fixture: &Fixture) {
    let start = Instant::now();
    while !fixture.processes().is_empty() {
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "still there: {:?}",
            fixture.processes()
        );
        thread::sleep(Duration::from_millis(5));
    }
}

/// What `wait` gives, without its patience: a sandbox that does not end fails the test.
fn exit_code(running: &Running) -> Option<i32> {
    wait_until("the sandbox ends", || running.try_wait().is_some());
    running.wait().unwrap().code()
}

#[test]
fn stop_and_drop_end_every_process() {
    let fixture = Fixture::new();
    fixture.open_session();
    let sandbox = fixture.sandbox(&restless());

    let running = fixture.start(&sandbox).unwrap();
    wait_for_the_children(&fixture);
    assert!(running.try_wait().is_none());
    running.stop().unwrap();
    assert_eq!(exit_code(&running), Some(128 + 9));
    // No time goes by here: `wait` promises that all are gone.
    assert_eq!(fixture.processes(), Vec::<String>::new());
    running.stop().expect("stopping twice is no error");

    let running = fixture.start(&sandbox).unwrap();
    wait_for_the_children(&fixture);
    drop(running);
    assert_all_end(&fixture);
}

#[test]
fn program_that_ends_takes_its_children_along_and_gives_its_exit_code() {
    let fixture = Fixture::new();
    fixture.open_session();
    let mut sandbox = fixture.sandbox(&[]);
    sandbox.program = "/bin/sh".into();
    // So many children that the kernel needs a moment to end them after the program.
    let script = r#"
        trap "" HUP TERM
        for number in $(seq 300); do
            sleep 600 &
        done
        echo "probe: namespace = $(readlink /proc/self/ns/pid)"
        until [ -e "$HOME/leave" ]; do
            sleep 0.01
        done
        exit 7
    "#;
    sandbox.arguments = vec!["-c".into(), script.into()];
    let leave = fixture.game().join("home/leave");
    for _ in 0..5 {
        let running = fixture.start(&sandbox).unwrap();
        wait_until("the program stays", || {
            fixture.answers().contains("namespace")
        });
        let processes = fixture.process_folders();
        assert!(processes.len() > 300, "{processes:?}");
        File::create(&leave).unwrap();
        let status = running.wait().unwrap();
        let left: Vec<_> = processes
            .iter()
            .filter(|process| !fixture::has_ended(process))
            .collect();
        assert_eq!(left, Vec::<&PathBuf>::new());
        assert_eq!(status.code(), Some(7));
        fs::remove_file(&leave).unwrap();
    }
}

#[test]
fn an_ended_process_is_counted_as_ended_in_either_kernel_state() {
    let folder = tempfile::tempdir().unwrap();
    for (state, ended) in [
        ('R', false),
        ('S', false),
        ('D', false),
        ('Z', true),
        ('X', true),
    ] {
        fs::write(
            folder.path().join("stat"),
            format!("42 (probe) {state} 1 2 3\n"),
        )
        .unwrap();
        assert_eq!(fixture::has_ended(folder.path()), ended, "state {state}");
    }
    assert!(fixture::has_ended(&folder.path().join("gone")));
    fs::write(folder.path().join("stat"), "not a stat line\n").unwrap();
    assert!(fixture::has_ended(folder.path()));
}

#[test]
fn every_end_of_the_launcher_ends_the_sandbox() {
    let end_by = |signal: Signal| {
        let fixture = Fixture::new();
        fixture.open_session();
        let mut launcher = Launcher(fixture.launcher(&[], &restless()).spawn().unwrap());
        wait_for_the_children(&fixture);
        let pid = Pid::from_raw(launcher.0.id().try_into().unwrap()).unwrap();
        kill_process(pid, signal).unwrap();
        let status = launcher.0.wait().unwrap();
        assert_eq!(status.signal(), Some(signal.as_raw()));
        assert_all_end(&fixture);
    };
    for signal in [Signal::KILL, Signal::TERM, Signal::ABORT] {
        end_by(signal);
    }

    let fixture = Fixture::new();
    fixture.open_session();
    let mut launcher = fixture.launcher(&[], &restless());
    let mut launcher = Launcher(launcher.env(LEAVE, "1").spawn().unwrap());
    // It leaves as soon as the probe has spoken.
    wait_until("the probe stays", || {
        fixture.answers().contains("namespace")
    });
    assert!(launcher.0.wait().unwrap().success());
    assert_all_end(&fixture);
}

/// Bubblewrap only notices the launcher's end from some point of its own start on, so the program
/// waits for the launcher's word. Here the launcher is held still before it can give it.
#[test]
fn program_waits_for_the_launcher_and_never_starts_without_it() {
    for _ in 0..10 {
        let fixture = Fixture::new();
        fixture.open_session();
        let mut launcher = Launcher(fixture.launcher(&[], &restless()).spawn().unwrap());
        let pid = Pid::from_raw(launcher.0.id().try_into().unwrap()).unwrap();
        let mut helper = None;
        wait_until("the launcher starts bubblewrap", || {
            helper = probe::children(&process_folder(pid))
                .into_iter()
                .find(|child| probe::mentions(child, fixture.root.as_os_str()));
            helper.is_some()
        });
        kill_process(pid, Signal::STOP).unwrap();

        // Bubblewrap, its process 1 and the program, in that order.
        let mut process = helper.unwrap();
        for _ in 0..2 {
            wait_until("bubblewrap starts the next process", || {
                probe::children(&process).first().is_some_and(|child| {
                    process.clone_from(child);
                    true
                })
            });
        }
        thread::sleep(Duration::from_millis(500));
        let name = fs::read_to_string(process.join("comm")).unwrap();
        let started = !fixture.output().is_empty();
        launcher.0.kill().unwrap();
        launcher.0.wait().unwrap();
        assert_all_end(&fixture);
        // On a busy machine the launcher can be faster than the signal; then it is tried again.
        if !started {
            assert_eq!(name, "sh\n");
            assert_eq!(fixture.output(), "");
            return;
        }
    }
    panic!("the program started each time although the launcher was held still");
}

fn process_folder(pid: Pid) -> PathBuf {
    Path::new("/proc").join(pid.as_raw_nonzero().to_string())
}

#[test]
fn launcher_that_dies_during_the_start_leaves_nothing() {
    for delay in (0..100).step_by(4) {
        let fixture = Fixture::new();
        fixture.open_session();
        let mut launcher = Launcher(fixture.launcher(&[], &restless()).spawn().unwrap());
        thread::sleep(Duration::from_millis(delay));
        launcher.0.kill().unwrap();
        launcher.0.wait().unwrap();
        assert_all_end(&fixture);
    }
}

#[test]
fn sandbox_outlives_the_thread_that_asked_for_it() {
    let fixture = Fixture::new();
    fixture.open_session();
    let sandbox = fixture.sandbox(&restless());
    let running = thread::scope(|scope| {
        scope
            .spawn(|| fixture.start(&sandbox).unwrap())
            .join()
            .unwrap()
    });
    wait_for_the_children(&fixture);
    // The end of a thread reaches bubblewrap at once where it reaches it at all.
    thread::sleep(Duration::from_millis(200));
    wait_for_the_children(&fixture);
    running.stop().unwrap();
}

#[test]
fn system_that_cannot_hold_the_sandbox_is_told_apart_and_nothing_runs() {
    let hide = [
        "bwrap",
        "--dev-bind",
        "/",
        "/",
        "--ro-bind",
        "/dev/null",
        "/usr/bin/bwrap",
    ];
    let forbid = [
        "bwrap",
        "--unshare-user",
        "--disable-userns",
        "--dev-bind",
        "/",
        "/",
    ];
    // Room for one sandbox and none for the container that Proton starts in it.
    let limit = "echo 1 >/proc/sys/user/max_user_namespaces && exec \"$@\"";
    let forbid_second = [
        "unshare",
        "--user",
        "--map-root-user",
        "sh",
        "-c",
        limit,
        "sh",
    ];
    let cases: [(&[&str], &str); 3] = [
        (&hide, "refused: BubblewrapMissing"),
        (&forbid, "refused: NamespacesForbidden { message: \"bwrap: "),
        (
            &forbid_second,
            "refused: NamespacesForbidden { message: \"bwrap: ",
        ),
    ];
    for (wrapper, expected) in cases {
        let fixture = Fixture::new();
        fixture.open_session();
        let before = fixture::names(fixture.game());
        let asked = [format!("write {}", fixture.game().display())];
        let wrapper: Vec<&OsStr> = wrapper.iter().map(OsStr::new).collect();
        let status = fixture.launcher(&wrapper, &asked).status().unwrap();
        assert!(status.success());
        let output = fixture.output();
        assert!(output.starts_with(expected), "{output}");
        assert_eq!(fixture::names(fixture.game()), before);

        // The control: the launcher as it is gets the same program to write.
        assert!(fixture.launcher(&[], &asked).status().unwrap().success());
        assert_eq!(fixture.answers(), format!("{} = ok", asked[0]));
        assert!(fixture.game().join("written").exists());
    }

    let alone = Command::new("unshare")
        .args([
            "--user",
            "--map-root-user",
            "sh",
            "-c",
            limit,
            "sh",
            "bwrap",
        ])
        .args([
            "--unshare-user",
            "--ro-bind",
            "/",
            "/",
            "--dev",
            "/dev",
            "true",
        ])
        .status()
        .unwrap();
    assert!(
        alone.success(),
        "the limit of the last case leaves no room for one sandbox"
    );
}

#[test]
fn folders_that_would_open_the_person_s_files_are_refused_by_name() {
    let fixture = Fixture::new();
    fixture.open_session();
    let root = fixture.root.display().to_string();
    let home = format!("{root}/home");
    let data = format!("{home}/.local/share/launcher");
    let config = format!("{home}/.config/launcher");
    let shows = |folder: &str, protected: &str| {
        format!("{folder} would show the game {protected}, which it must never see")
    };
    let overlap = |folder: &str, other: &str| {
        format!("{folder} and {other} overlap, and the game may write one of them")
    };
    fs::create_dir_all(fixture.path("home/.config/launcher/themes")).unwrap();
    symlink(&home, fixture.path("disk/shortcut")).unwrap();
    symlink(
        fixture.path("home/Documents"),
        fixture.path("disk/recordings/planted"),
    )
    .unwrap();

    let expected = [
        (
            format!("{root}/gone"),
            false,
            format!("{root}/gone does not exist"),
        ),
        (
            "disk/mods".to_owned(),
            false,
            "disk/mods is not a full path".to_owned(),
        ),
        (
            format!("{root}/disk/../disk/mods"),
            false,
            format!("{root}/disk/../disk/mods is not a full path"),
        ),
        ("/".to_owned(), false, shows("/", &home)),
        (home.clone(), false, shows(&home, &home)),
        (root.clone(), false, shows(&root, &home)),
        (
            format!("{root}/disk/shortcut"),
            false,
            shows(&format!("{root}/disk/shortcut"), &home),
        ),
        (config.clone(), false, shows(&config, &config)),
        (
            format!("{home}/.config"),
            true,
            shows(&format!("{home}/.config"), &config),
        ),
        (
            format!("{config}/themes"),
            false,
            shows(&format!("{config}/themes"), &config),
        ),
        (
            format!("{root}/run"),
            false,
            shows(&format!("{root}/run"), &format!("{root}/run")),
        ),
        ("/usr".to_owned(), true, shows("/usr", "/usr")),
        ("/etc/ssl".to_owned(), false, shows("/etc/ssl", "/etc")),
        ("/dev/shm".to_owned(), true, shows("/dev/shm", "/dev")),
        ("/proc/self".to_owned(), false, shows("/proc/self", "/proc")),
        ("/sys/class".to_owned(), false, shows("/sys/class", "/sys")),
        ("/run".to_owned(), false, shows("/run", "/run")),
        (
            format!("{root}/disk/original"),
            true,
            overlap(
                &format!("{root}/disk/original"),
                &format!("{root}/disk/original"),
            ),
        ),
        (
            format!("{root}/disk"),
            true,
            overlap(&format!("{root}/disk"), &format!("{root}/disk/original")),
        ),
        (data.clone(), true, overlap(&data, &format!("{data}/game"))),
        (
            format!("{data}/game/home"),
            false,
            overlap(&format!("{data}/game"), &format!("{data}/game/home")),
        ),
    ];
    fs::create_dir_all(fixture.game().join("home")).unwrap();
    for (folder, writable, expected) in expected {
        let mut sandbox = fixture.sandbox(&[]);
        sandbox.extra = vec![extra(folder.into(), writable)];
        let error = fixture.start(&sandbox).unwrap_err();
        assert_eq!(error.to_string(), expected);
    }

    // A link that an earlier game left in a folder it may write.
    let mut sandbox = fixture.sandbox(&[]);
    sandbox.extra = vec![
        extra(fixture.path("disk/recordings"), true),
        extra(fixture.path("disk/recordings/planted"), false),
    ];
    let planted = format!("{root}/disk/recordings/planted");
    assert_eq!(
        fixture.start(&sandbox).unwrap_err().to_string(),
        overlap(&format!("{root}/disk/recordings"), &planted)
    );
}

type Change = fn(&mut Sandbox);

#[test]
fn every_path_of_the_description_is_checked() {
    let fixture = Fixture::new();
    fixture.open_session();
    let root = fixture.root.display();
    let cases: [(Change, String); 10] = [
        (
            |sandbox| sandbox.game.push("gone"),
            format!("{root}/home/.local/share/launcher/game/gone does not exist"),
        ),
        (
            |sandbox| sandbox.read_only[1].push("gone"),
            format!("{root}/disk/original/gone does not exist"),
        ),
        (
            |sandbox| sandbox.game = sandbox.person_home.clone(),
            format!("{root}/home would show the game {root}/home, which it must never see"),
        ),
        (
            |sandbox| sandbox.read_only.push("/".into()),
            format!("/ would show the game {root}/home, which it must never see"),
        ),
        (
            |sandbox| sandbox.program = "-rf".into(),
            "-rf is not a full path".to_owned(),
        ),
        (
            |sandbox| sandbox.arguments.push("a\0b".into()),
            "the sandbox could not be started: nul byte found in provided data".to_owned(),
        ),
        (
            |sandbox| sandbox.person_home = "home".into(),
            "home is not a full path".to_owned(),
        ),
        (
            |sandbox| sandbox.config = PathBuf::new(),
            " is not a full path".to_owned(),
        ),
        (
            |sandbox| sandbox.wayland.as_mut().unwrap().set_file_name("wayland-8"),
            format!("{root}/run/wayland-8 is no Wayland socket"),
        ),
        (
            |sandbox| sandbox.environment.push(("LD_PRELOAD".into(), "x".into())),
            "LD_PRELOAD isn't on the allowed list. Unlisted settings in Settings, Proton lifts \
             that."
                .to_owned(),
        ),
    ];
    for (change, expected) in cases {
        let mut sandbox = fixture.sandbox(&[]);
        change(&mut sandbox);
        assert_eq!(fixture.start(&sandbox).unwrap_err().to_string(), expected);
    }

    let terminal = File::options()
        .read(true)
        .write(true)
        .open("/dev/ptmx")
        .unwrap();
    let error = fixture.sandbox(&[]).start(terminal).unwrap_err();
    assert_eq!(
        error.to_string(),
        "the game's output cannot go to a terminal: the game could type into it"
    );
}

/// The game owns its folder, so it can leave a link where the next start makes `HOME`.
#[test]
fn home_that_a_game_turned_into_a_link_opens_nothing() {
    for target in ["home/Documents", "home/.config/autostart"] {
        let fixture = Fixture::new();
        fixture.open_session();
        let own =
            || ["home/.config", "home/Documents"].map(|path| fixture::names(fixture.path(path)));
        let before = own();
        symlink(fixture.path(target), fixture.game().join("home")).unwrap();
        let error = fixture.start(&fixture.sandbox(&[])).unwrap_err();
        assert!(
            matches!(&error, sandbox::Error::Setup { message } if message.contains("mkdir")),
            "{error}"
        );
        assert_eq!(own(), before);
    }
}

#[test]
fn terminal_of_the_launcher_is_out_of_reach() {
    let fixture = Fixture::new();
    fixture.open_session();
    let asked = ["open /dev/tty".to_owned()];
    // `script` gives what it runs a terminal of its own.
    let in_a_terminal = |command: &Command| {
        let quoted: Vec<_> = [command.get_program()]
            .into_iter()
            .chain(command.get_args())
            .map(|word| format!("'{}'", word.to_str().unwrap()))
            .collect();
        let mut script = Command::new("script");
        script
            .args(["--quiet", "--return", "--command", &quoted.join(" ")])
            .arg(fixture.path("typescript"));
        for (name, value) in command.get_envs() {
            if let Some(value) = value {
                script.env(name, value);
            }
        }
        script
    };
    let status = in_a_terminal(&fixture.launcher(&[], &asked))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(
        fixture.answers(),
        "open /dev/tty = No such device or address"
    );

    let mut control = Command::new(std::env::current_exe().unwrap());
    control.args(probe::START).env(probe::QUESTIONS, &asked[0]);
    let output = in_a_terminal(&control).output().unwrap();
    let output = fixture::text(output.stdout).replace('\r', "");
    assert_eq!(probe::answers(&output), "open /dev/tty = ok");
}

/// The socket behind the link is bound, and the other sockets beside it stay protected.
#[test]
fn wayland_socket_may_be_named_through_a_link() {
    let fixture = Fixture::new();
    fixture.open_session();
    let link = fixture.path("wayland");
    symlink(fixture.path("run/wayland-7"), &link).unwrap();
    let user = rustix::process::getuid().as_raw();
    let asked = [format!("unix /run/user/{user}/wayland-0")];
    let mut sandbox = fixture.sandbox(&asked);
    sandbox.wayland = Some(link);
    assert_eq!(
        probe::answers(&fixture::text(fixture.run(&sandbox))),
        format!("{} = wayland-7", asked[0])
    );

    let run = fixture.path("run");
    sandbox.extra = vec![extra(run.clone(), false)];
    assert_eq!(
        fixture.start(&sandbox).unwrap_err().to_string(),
        format!(
            "{run} would show the game {run}, which it must never see",
            run = run.display()
        )
    );
}
