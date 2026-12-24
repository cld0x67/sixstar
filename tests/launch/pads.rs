//! A sandboxed start's pads and the watch over them, on fake device trees: the watch runs exactly
//! while a game with pads runs, stops it as Stop does when a keyboard takes a pad's number, and a
//! watch that cannot begin leaves the pads out.

use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use rustix::fs::{major, minor};
use rustix::io::Errno;
use sixstar::engine::launch::{self, Isolation, Start};
use sixstar::engine::sandbox::{self, Breach, InputNode, PadWatch, RawNodes, SteamLists};
use sixstar::engine::watch::{About, Person, Verdict};

use crate::fixture::{Fixture, wait_until};
use crate::start::{in_namespace, sandbox_of};
use crate::trees::{Kind, Reports, Trees};

const JOYSTICK: [&str; 1] = ["ID_INPUT_JOYSTICK=1"];
const KEYBOARD: [&str; 2] = ["ID_INPUT_KEY=1", "ID_INPUT_KEYBOARD=1"];
const PAD: &str = "pci0000:00/usb1/1-2/1-2:1.0/input/input20";
const PAD_ID: (&str, &str) = ("045e", "02ea");
const KEYBOARD_DEVICE: &str = "pci0000:00/usb1/1-3/1-3:1.0/input/input31";
const KEYBOARD_ID: (&str, &str) = ("046d", "c31c");
/// The name the watch's thread carries.
const WATCH_THREAD: &str = "pad watch\n";
const BEST_EFFORT: &str = "SixStar's report of a game. The user name, the host name and the home \
                           folder are taken out where they were found; that is best effort, so read \
                           it before you share it.";

fn about() -> About<'static> {
    About {
        larp: "v1.3.0",
        proton: "GE-Proton10-25",
        card: None,
        lists: None,
    }
}

fn zebra() -> Person {
    Person {
        user: "zebra".into(),
        host: "zebra-desk".into(),
        home: PathBuf::from("/home/zebra"),
    }
}

/// Fake trees with one pad at `event20`.
fn one_pad() -> Trees {
    let trees = Trees::new();
    trees.arrive("event20", 80, PAD, PAD_ID, Kind::Pad);
    trees.entry(80, 1001, &JOYSTICK);
    trees
}

/// A start with the sandbox and its sound off, whose pads come from `trees`.
fn with_pads_of(fixture: &Fixture, trees: &Trees) -> Start {
    let mut start = fixture.silent();
    let Isolation::Sandbox(fence) = &mut start.isolation else {
        panic!("a sandbox");
    };
    fence.controllers = Some(trees.devices());
    start
}

/// How many inotify watches of this process follow `folder`, from the kernel's account of each
/// open file: `ino` and `sdev` in hexadecimal, the device as the kernel writes it. A file that
/// goes while it is read held no watch any more; any other error fails the test instead of
/// counting as no watch.
fn watches_on(folder: &Path) -> usize {
    let found =
        fs::metadata(folder).unwrap_or_else(|error| panic!("stat {}: {error}", folder.display()));
    let device = (u64::from(major(found.dev())) << 20) | u64::from(minor(found.dev()));
    let wanted = format!("ino:{:x} sdev:{device:x} ", found.ino());
    let mut watches = 0;
    for file in fs::read_dir("/proc/self/fdinfo").expect("list this process's open files") {
        let file = file.expect("read an entry of /proc/self/fdinfo");
        let path = file.path();
        let info = match fs::read_to_string(&path) {
            Ok(info) => info,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => panic!("read {}: {error}", path.display()),
        };
        watches += info
            .lines()
            .filter(|line| line.starts_with("inotify ") && line.contains(&wanted))
            .count();
    }
    watches
}

/// Whether an error says that a task ended between being listed and being read: the kernel answers
/// no such file, or no such process.
fn task_gone(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::NotFound
        || error.raw_os_error() == Some(Errno::SRCH.raw_os_error())
}

/// The task numbers of this process's threads that carry the watch's name, from `/proc/self/task`:
/// nextest runs each test in a process of its own. A task that goes while it is read has ended; any
/// other error fails the test instead of counting as no task.
fn watch_tasks() -> Vec<u32> {
    let mut found = Vec::new();
    for task in fs::read_dir("/proc/self/task").expect("list this process's tasks") {
        let task = match task {
            Ok(task) => task,
            Err(error) if task_gone(&error) => continue,
            Err(error) => panic!("read an entry of /proc/self/task: {error}"),
        };
        let comm = task.path().join("comm");
        let name = match fs::read_to_string(&comm) {
            Ok(name) => name,
            Err(error) if task_gone(&error) => continue,
            Err(error) => panic!("read {}: {error}", comm.display()),
        };
        if name != WATCH_THREAD {
            continue;
        }
        let Some(id) = task.file_name().to_str().and_then(|name| name.parse().ok()) else {
            panic!("not a task number: {}", task.file_name().to_string_lossy());
        };
        found.push(id);
    }
    found
}

/// How many threads of this process carry the watch's name.
fn watch_threads() -> usize {
    watch_tasks().len()
}

/// How the kernel lists a task that is still there, for the failure that names it: its number and
/// state, or its number alone once it has gone.
fn describe_task(id: u32) -> String {
    let stat = format!("/proc/self/task/{id}/stat");
    let state = match fs::read_to_string(&stat) {
        Ok(text) => {
            let (_, rest) = text
                .rsplit_once(')')
                .unwrap_or_else(|| panic!("no state in {stat}"));
            rest.trim_start()
                .chars()
                .next()
                .unwrap_or_else(|| panic!("no state in {stat}"))
        }
        Err(error) if task_gone(&error) => return format!("{id} (gone)"),
        Err(error) => panic!("read {stat}: {error}"),
    };
    format!("{id} (state {state})")
}

/// Waits until no thread of this process carries the watch's name, for 60 s at most: a joined task
/// can stay listed for a moment, and a task that stays is a failure naming it.
fn wait_for_the_watch_task_to_go() {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let left = watch_tasks();
        if left.is_empty() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the task named {} is still listed: {}",
            WATCH_THREAD.trim_end(),
            left.iter()
                .map(|id| describe_task(*id))
                .collect::<Vec<_>>()
                .join(", ")
        );
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_keyboard_that_takes_a_passed_pads_number_stops_the_game_as_stop_does_and_says_why() {
    let trees = one_pad();
    let fixture = Fixture::new();
    fixture.umu("trap '' TERM INT HUP; sleep 1000");
    let game = launch::start(&with_pads_of(&fixture, &trees), &fixture.desktop(), |_| {})
        .expect("the start");
    assert!(game.pads_withheld().is_none());
    let namespace = sandbox_of(&fixture);

    trees.leave("event20", 80);
    let appeared = Instant::now();
    let node = trees.arrive("event20", 80, KEYBOARD_DEVICE, KEYBOARD_ID, Kind::Keyboard);
    wait_until("the game is stopped", || game.has_ended());
    let took = appeared.elapsed();
    let outcome = game.wait();
    assert!(took < Duration::from_secs(2), "{took:?}");
    assert_eq!(outcome.ending.verdict, Verdict::Stopped);
    assert_eq!(outcome.breach, Some(Breach::Taken { node }));
    assert_eq!(
        outcome.report(&about(), &zebra()),
        format!(
            "{BEST_EFFORT}\nlauncher: sixstar {}\nlarp: v1.3.0\nProton: GE-Proton10-25\ncard: \
             unknown\nverdict: stopped by SixStar's controller watch\nthe last lines of the \
             log:\n",
            env!("CARGO_PKG_VERSION")
        )
    );
    assert_eq!(in_namespace(&namespace), Vec::<u32>::new());
}

/// The game finds the pad's raw node when the start says that its build reads one, and the event
/// node alone when it does not.
#[test]
fn a_start_shows_the_game_the_raw_node_only_for_a_build_that_reads_one() {
    let trees = Trees::new();
    let hid = "pci0000:00/usb1/1-2/1-2:1.0/0003:054C:0CE6.0005";
    trees.arrive(
        "event20",
        80,
        &format!("{hid}/input/input20"),
        ("054c", "0ce6"),
        Kind::Pad,
    );
    trees.entry(80, 1001, &JOYSTICK);
    trees.raw(hid, "hidraw3", Reports::Pad);
    for (raw_nodes, shown) in [
        (RawNodes::Passed, "/dev/hidraw3\n/dev/input/event20\n"),
        (RawNodes::Withheld, "/dev/input/event20\n"),
    ] {
        let fixture = Fixture::new();
        fixture.umu(
            "for node in /dev/hidraw* /dev/input/*; do [ -e \"$node\" ] && echo \"$node\"; done; \
             exit 0",
        );
        let mut start = with_pads_of(&fixture, &trees);
        let Isolation::Sandbox(fence) = &mut start.isolation else {
            panic!("a sandbox");
        };
        fence.raw_nodes = raw_nodes;
        let game = launch::start(&start, &fixture.desktop(), |_| {}).expect("the start");
        wait_until("the game ends", || game.has_ended());
        drop(game.wait());
        assert_eq!(fixture.log_text(), shown, "{raw_nodes:?}");
    }
}

#[test]
fn a_watch_that_cannot_begin_leaves_the_pads_out_and_says_so() {
    let trees = one_pad();
    // The kernel's class folder can be entered but not read: its entries open by name, and no
    // watch follows it.
    let class = trees.sys.join("class/input");
    fs::set_permissions(&class, fs::Permissions::from_mode(0o100)).unwrap();
    let refused = PadWatch::begin(&trees.devices());
    let chosen =
        sandbox::select_controllers(&trees.devices(), SteamLists::Absent, RawNodes::Withheld);
    let fixture = Fixture::new();
    fixture.umu(
        "if [ -e /dev/input ]; then echo 'pads: shown'; else echo 'pads: none'; fi; \
         echo '[larp exited with code 0]'",
    );
    let game = launch::start(&with_pads_of(&fixture, &trees), &fixture.desktop(), |_| {})
        .expect("the start");
    let withheld = game.pads_withheld().map(ToString::to_string);
    wait_until("the game ends", || game.has_ended());
    let outcome = game.wait();
    fs::set_permissions(&class, fs::Permissions::from_mode(0o755)).unwrap();

    assert!(
        refused.is_err(),
        "a watch began on a folder its user may not read, so this test proves nothing"
    );
    assert_eq!(
        chosen,
        [InputNode {
            host: trees.dev.join("input/event20"),
            inside: PathBuf::from("/dev/input/event20"),
            sysfs: None,
        }]
    );
    assert_eq!(
        withheld.as_deref(),
        Some("the input devices cannot be watched: Permission denied (os error 13)")
    );
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    assert_eq!(outcome.breach, None);
    assert_eq!(
        fixture.log_text(),
        "pads: none\n[larp exited with code 0]\n"
    );

    // With no pad plugged in, a watch that cannot begin leaves nothing out to say.
    let keyboard_only = Trees::new();
    keyboard_only.event("event1", 64, Some(&KEYBOARD));
    let class = keyboard_only.sys.join("class/input");
    fs::set_permissions(&class, fs::Permissions::from_mode(0o100)).unwrap();
    let game = launch::start(
        &with_pads_of(&fixture, &keyboard_only),
        &fixture.desktop(),
        |_| {},
    )
    .expect("the start");
    let withheld = game.pads_withheld().map(ToString::to_string);
    wait_until("the game ends", || game.has_ended());
    let outcome = game.wait();
    fs::set_permissions(&class, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(withheld, None);
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
}

#[test]
fn with_no_pad_plugged_in_no_watch_runs() {
    let trees = Trees::new();
    trees.event("event1", 64, Some(&KEYBOARD));
    let fixture = Fixture::new();
    fixture.umu("sleep 1000");
    let game = launch::start(&with_pads_of(&fixture, &trees), &fixture.desktop(), |_| {})
        .expect("the start");
    sandbox_of(&fixture);
    let (input, class, udev, threads) = (
        watches_on(&trees.dev.join("input")),
        watches_on(&trees.sys.join("class/input")),
        watches_on(&trees.udev),
        watch_threads(),
    );
    game.stop().expect("the stop");
    let outcome = game.wait();
    assert_eq!((input, class, udev, threads), (0, 0, 0, 0));
    assert!(outcome.breach.is_none());
}

#[test]
fn the_observer_sees_a_held_watch_and_its_task_until_it_is_dropped() {
    let trees = Trees::new();
    assert_eq!(
        (
            watches_on(&trees.dev.join("input")),
            watches_on(&trees.sys.join("class/input")),
            watches_on(&trees.udev),
            watch_threads(),
        ),
        (0, 0, 0, 0),
        "inert trees start with no watch and no named task"
    );
    let watch = PadWatch::begin(&trees.devices()).expect("a watch on the inert trees");
    // A thread sets its own name once it runs, so the named task can be listed a moment later.
    wait_until("the watch's task is listed", || watch_threads() == 1);
    assert_eq!(
        (
            watches_on(&trees.dev.join("input")),
            watches_on(&trees.sys.join("class/input")),
            watches_on(&trees.udev),
            watch_threads(),
        ),
        (1, 1, 0, 1),
        "a held watch holds its file watches and its named task"
    );
    drop(watch);
    assert_eq!(
        (
            watches_on(&trees.dev.join("input")),
            watches_on(&trees.sys.join("class/input")),
            watches_on(&trees.udev),
        ),
        (0, 0, 0),
        "dropping the watch closes its file watches at once"
    );
    wait_for_the_watch_task_to_go();
    assert_eq!(watch_threads(), 0);
}

#[test]
fn the_watch_runs_while_the_game_runs_and_ends_with_it_leaving_no_thread_or_file() {
    let trees = one_pad();
    let fixture = Fixture::new();
    fixture.umu("sleep 1000");
    let game = launch::start(&with_pads_of(&fixture, &trees), &fixture.desktop(), |_| {})
        .expect("the start");
    sandbox_of(&fixture);
    let running = (
        watches_on(&trees.dev.join("input")),
        watches_on(&trees.sys.join("class/input")),
        watches_on(&trees.udev),
        watch_threads(),
    );
    game.stop().expect("the stop");
    let outcome = game.wait();
    let after = (
        watches_on(&trees.dev.join("input")),
        watches_on(&trees.sys.join("class/input")),
        watches_on(&trees.udev),
    );
    assert_eq!(running, (1, 1, 0, 1));
    assert_eq!(after, (0, 0, 0));
    // A joined task can stay listed for a moment; the file watches must already be closed.
    wait_for_the_watch_task_to_go();
    assert_eq!(watch_threads(), 0);
    assert_eq!(outcome.ending.verdict, Verdict::Stopped);
    assert_eq!(outcome.breach, None);
    assert_eq!(
        outcome.report(&about(), &zebra()),
        format!(
            "{BEST_EFFORT}\nlauncher: sixstar {}\nlarp: v1.3.0\nProton: GE-Proton10-25\ncard: \
             unknown\nverdict: stopped by the person\nthe last lines of the log:\n",
            env!("CARGO_PKG_VERSION")
        )
    );
}
