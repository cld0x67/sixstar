//! Drives `engine::pad` on fake device trees whose pad event nodes are pipes carrying the
//! kernel's event records, and watches its descriptors through `/proc/self/fd`.

#![cfg(target_os = "linux")]

mod trees;

use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use sixstar::engine::pad::{Action, Reader};
use trees::{EVENT, KEYBOARD, MOUSE, PAD, Trees};

type Record = [u8; EVENT];

const EV_SYN: u16 = 0x00;
const EV_KEY: u16 = 0x01;
const EV_ABS: u16 = 0x03;
const SYN_REPORT: u16 = 0;
const SYN_DROPPED: u16 = 3;

const BTN_SOUTH: u16 = 0x130;
const BTN_EAST: u16 = 0x131;
const BTN_NORTH: u16 = 0x133;
const BTN_WEST: u16 = 0x134;
const BTN_TL: u16 = 0x136;
const BTN_TR: u16 = 0x137;
const BTN_TL2: u16 = 0x138;
const BTN_SELECT: u16 = 0x13a;
const BTN_START: u16 = 0x13b;
const BTN_DPAD_UP: u16 = 0x220;
const BTN_DPAD_DOWN: u16 = 0x221;
const BTN_DPAD_LEFT: u16 = 0x222;
const BTN_DPAD_RIGHT: u16 = 0x223;

const ABS_X: u16 = 0x00;
const ABS_Y: u16 = 0x01;
const ABS_Z: u16 = 0x02;
const ABS_RX: u16 = 0x03;
const ABS_HAT0X: u16 = 0x10;
const ABS_HAT0Y: u16 = 0x11;
const ABS_HAT1X: u16 = 0x12;

fn time_offset() -> usize {
    if cfg!(target_pointer_width = "64") {
        16
    } else {
        8
    }
}

fn record(kind: u16, code: u16, value: i32) -> Record {
    let mut bytes = [0u8; EVENT];
    let time = time_offset();
    bytes[time..time + 2].copy_from_slice(&kind.to_ne_bytes());
    bytes[time + 2..time + 4].copy_from_slice(&code.to_ne_bytes());
    bytes[time + 4..time + 8].copy_from_slice(&value.to_ne_bytes());
    bytes
}

fn syn() -> Record {
    record(EV_SYN, SYN_REPORT, 0)
}

fn dropped() -> Record {
    record(EV_SYN, SYN_DROPPED, 0)
}

fn key(code: u16, value: i32) -> Record {
    record(EV_KEY, code, value)
}

fn axis(code: u16, value: i32) -> Record {
    record(EV_ABS, code, value)
}

fn press(code: u16) -> [Record; 2] {
    [key(code, 1), syn()]
}

fn release(code: u16) -> [Record; 2] {
    [key(code, 0), syn()]
}

fn tap(records: &mut Vec<Record>, code: u16) {
    records.extend_from_slice(&press(code));
    records.extend_from_slice(&release(code));
}

fn wait_until(mut condition: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        if condition() {
            return true;
        }
        thread::sleep(Duration::from_millis(5));
    }
    condition()
}

/// The flags of every descriptor of this process that points at `path` for reading only.
fn read_only_fds(path: &Path) -> Vec<u32> {
    let mut found = Vec::new();
    let entries = fs::read_dir("/proc/self/fd").expect("the descriptors of this process");
    for entry in entries.flatten() {
        let Ok(target) = fs::read_link(entry.path()) else {
            continue;
        };
        if target.as_path() != path {
            continue;
        }
        let Ok(info) = fs::read_to_string(Path::new("/proc/self/fdinfo").join(entry.file_name()))
        else {
            continue;
        };
        let Some(flags) = info.lines().find_map(|line| line.strip_prefix("flags:")) else {
            continue;
        };
        let Ok(flags) = u32::from_str_radix(flags.trim(), 8) else {
            continue;
        };
        if flags & 0o3 == 0 {
            found.push(flags);
        }
    }
    found
}

struct Harness {
    reader: Reader,
    actions: mpsc::Receiver<Action>,
    logs: Arc<Mutex<Vec<String>>>,
}

impl Harness {
    fn start(trees: &Trees) -> Self {
        let (sender, actions) = mpsc::channel();
        let logs = Arc::new(Mutex::new(Vec::new()));
        let logged = Arc::clone(&logs);
        let reader = Reader::start_in(
            trees.devices(),
            move |action| {
                let _ = sender.send(action);
            },
            move |line| {
                if let Ok(mut logs) = logged.lock() {
                    logs.push(line.to_owned());
                }
            },
        )
        .expect("the pad reader");
        Self {
            reader,
            actions,
            logs,
        }
    }

    fn on(&self) {
        self.reader.set_on(true);
    }

    fn off(&self) {
        self.reader.set_on(false);
    }

    fn next(&self) -> Action {
        self.actions
            .recv_timeout(Duration::from_secs(5))
            .expect("an action from the pad")
    }

    fn expect(&self, actions: &[Action]) {
        for action in actions {
            assert_eq!(self.next(), *action);
        }
    }

    fn lines(&self) -> Vec<String> {
        match self.logs.lock() {
            Ok(logs) => logs.clone(),
            Err(poison) => poison.into_inner().clone(),
        }
    }
}

#[test]
fn the_actions_follow_the_controls_by_position() {
    let mut trees = Trees::new();
    trees.pad("event2", 64);
    let node = trees.path("event2");
    let running = Harness::start(&trees);
    assert_eq!(read_only_fds(&node), Vec::<u32>::new(), "off at the start");
    running.on();
    assert!(
        wait_until(|| read_only_fds(&node).len() == 1),
        "one descriptor opens the pad to read only"
    );
    let flags = read_only_fds(&node)[0];
    assert_eq!(flags & 0o3, 0, "the pad is opened to read only");

    let mut records = Vec::new();
    let mut expected = Vec::new();
    for (code, action) in [
        (BTN_SOUTH, Action::Press),
        (BTN_EAST, Action::Back),
        (BTN_TL, Action::PreviousSection),
        (BTN_TR, Action::NextSection),
        (BTN_DPAD_UP, Action::Up),
        (BTN_DPAD_DOWN, Action::Down),
        (BTN_DPAD_LEFT, Action::Left),
        (BTN_DPAD_RIGHT, Action::Right),
    ] {
        tap(&mut records, code);
        expected.push(action);
    }
    // Controls the launcher does not read, the kernel's auto-repeat value and a release of a
    // button that is not down.
    for code in [
        BTN_WEST, BTN_NORTH, BTN_START, BTN_SELECT, BTN_TL2, 0x160, 0x120,
    ] {
        records.extend_from_slice(&press(code));
        records.extend_from_slice(&release(code));
    }
    records.extend_from_slice(&[axis(ABS_RX, 32767), syn()]);
    records.extend_from_slice(&[axis(ABS_Z, 32767), syn()]);
    records.extend_from_slice(&[axis(ABS_HAT1X, 1), syn()]);
    records.extend_from_slice(&[key(BTN_EAST, 2), syn()]);
    records.extend_from_slice(&release(BTN_TL));
    // The directional pad reported as a hat.
    for (code, value, action) in [
        (ABS_HAT0Y, -1, Action::Up),
        (ABS_HAT0Y, 1, Action::Down),
        (ABS_HAT0X, -1, Action::Left),
        (ABS_HAT0X, 1, Action::Right),
    ] {
        records.extend_from_slice(&[axis(code, value), syn()]);
        expected.push(action);
        records.extend_from_slice(&[axis(code, 0), syn()]);
    }
    // The left stick: centred first, then each way, then let go.
    records.extend_from_slice(&[axis(ABS_X, 0), axis(ABS_Y, 0), syn()]);
    for (code, value, action) in [
        (ABS_X, 32767, Action::Right),
        (ABS_X, -32768, Action::Left),
        (ABS_Y, -32768, Action::Up),
        (ABS_Y, 32767, Action::Down),
    ] {
        records.extend_from_slice(&[axis(code, value), syn()]);
        expected.push(action);
        records.extend_from_slice(&[axis(code, 0), syn()]);
    }
    trees.send("event2", &records);
    running.expect(&expected);

    drop(running);
    assert_eq!(
        read_only_fds(&node),
        Vec::<u32>::new(),
        "dropping the reader closes the pad"
    );
}

#[test]
fn only_the_pads_the_controllers_rule_chooses_are_opened() {
    let mut trees = Trees::new();
    trees.pad("event2", 64);
    trees.other("event3", 65, &KEYBOARD, &["ID_INPUT_KEYBOARD=1"]);
    trees.other(
        "event4",
        66,
        &PAD,
        &["ID_INPUT_JOYSTICK=1", "ID_INPUT_KEYBOARD=1"],
    );
    trees.other("event5", 67, &MOUSE, &["ID_INPUT_MOUSE=1"]);
    trees.other("event6", 68, &PAD, &["ID_INPUT=1"]);
    trees.other("event7", 69, &PAD, &[]);
    trees.steam_pad("event8", "input9", 70);

    let pad = trees.path("event2");
    let keyboard = trees.path("event3");
    let mixed = trees.path("event4");
    let mouse = trees.path("event5");
    let unmarked = trees.path("event6");
    let joystick_without_marks = trees.path("event7");
    let steam = trees.path("event8");

    let running = Harness::start(&trees);
    running.on();
    assert!(wait_until(|| read_only_fds(&pad).len() == 1));
    assert_eq!(
        read_only_fds(&keyboard),
        Vec::<u32>::new(),
        "a keyboard is not read as a pad"
    );
    assert_eq!(
        read_only_fds(&mixed),
        Vec::<u32>::new(),
        "a keyboard that also reports as a joystick is not read as a pad"
    );
    assert_eq!(read_only_fds(&mouse), Vec::<u32>::new());
    assert_eq!(read_only_fds(&unmarked), Vec::<u32>::new());
    assert_eq!(read_only_fds(&joystick_without_marks), Vec::<u32>::new());
    assert_eq!(
        read_only_fds(&steam),
        Vec::<u32>::new(),
        "Steam's virtual pad is left out beside a real one"
    );
    trees.send("event2", &press(BTN_SOUTH));
    assert_eq!(running.next(), Action::Press);
}

#[test]
fn steams_virtual_pad_alone_is_read() {
    let mut trees = Trees::new();
    trees.steam_pad("event4", "input5", 70);
    let virtual_pad = trees.path("event4");
    let running = Harness::start(&trees);
    running.on();
    assert!(wait_until(|| read_only_fds(&virtual_pad).len() == 1));
    trees.send("event4", &press(BTN_SOUTH));
    assert_eq!(running.next(), Action::Press);
}

#[test]
fn off_holds_no_device_and_reading_after_on_waits_for_a_release() {
    let mut trees = Trees::new();
    trees.pad("event2", 64);
    let node = trees.path("event2");
    let running = Harness::start(&trees);
    assert_eq!(read_only_fds(&node), Vec::<u32>::new(), "off at the start");

    running.on();
    assert!(wait_until(|| read_only_fds(&node).len() == 1));
    trees.send("event2", &[axis(ABS_X, 0), axis(ABS_X, 32767), syn()]);
    assert_eq!(running.next(), Action::Right);

    running.off();
    assert!(
        wait_until(|| read_only_fds(&node).is_empty()),
        "off closes the pad"
    );
    running.on();
    assert!(wait_until(|| read_only_fds(&node).len() == 1));

    // A stick moving past half, the kernel's repeat of a held button and the release of a held
    // shoulder count nothing; the first real press is the first action.
    trees.send(
        "event2",
        &[
            axis(ABS_X, 32767),
            syn(),
            key(BTN_EAST, 2),
            syn(),
            key(BTN_TL, 0),
            syn(),
            key(BTN_SOUTH, 1),
            syn(),
        ],
    );
    assert_eq!(running.next(), Action::Press);
    // Let go of the stick, then push it again: now it counts.
    trees.send("event2", &[axis(ABS_X, 0), syn()]);
    trees.send("event2", &[axis(ABS_X, 32767), syn()]);
    assert_eq!(running.next(), Action::Right);
    trees.send("event2", &press(BTN_EAST));
    assert_eq!(running.next(), Action::Back);
}

#[test]
fn a_held_direction_repeats_until_let_go() {
    // Waits on the reader's real 400 ms and 120 ms repeat clock, which needs over a second.
    let mut trees = Trees::new();
    trees.pad("event2", 64);
    let node = trees.path("event2");
    let running = Harness::start(&trees);
    running.on();
    assert!(wait_until(|| read_only_fds(&node).len() == 1));

    let start = Instant::now();
    trees.send("event2", &[axis(ABS_X, 0), axis(ABS_X, 32767), syn()]);
    assert_eq!(running.next(), Action::Right);
    assert_eq!(running.next(), Action::Right);
    let first = start.elapsed();
    assert!(
        (Duration::from_millis(330)..=Duration::from_millis(1500)).contains(&first),
        "the first repeat came after {first:?}"
    );
    let between = Instant::now();
    assert_eq!(running.next(), Action::Right);
    let second = between.elapsed();
    assert!(
        (Duration::from_millis(60)..=Duration::from_millis(350)).contains(&second),
        "the next repeat came after {second:?}"
    );

    // Letting go stops the repeats; a press written right after it is the next action.
    trees.send("event2", &[axis(ABS_X, 0), syn(), key(BTN_SOUTH, 1), syn()]);
    assert_eq!(running.next(), Action::Press);
    assert!(matches!(
        running.actions.recv_timeout(Duration::from_millis(700)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
}

#[test]
fn pads_come_and_go_while_reading() {
    let mut trees = Trees::new();
    let running = Harness::start(&trees);
    running.on();

    // A pad that arrives while on is chosen and opened.
    trees.pad("event2", 64);
    let first = trees.path("event2");
    assert!(wait_until(|| read_only_fds(&first).len() == 1));
    trees.send("event2", &press(BTN_SOUTH));
    assert_eq!(running.next(), Action::Press);

    // A held direction stops when its pad leaves, and the node closes.
    trees.send("event2", &[axis(ABS_X, 0), axis(ABS_X, 32767), syn()]);
    assert_eq!(running.next(), Action::Right);
    let gone = trees.unplug("event2", 64);
    assert!(
        wait_until(|| read_only_fds(&gone).is_empty()),
        "the departed pad is closed"
    );
    assert!(matches!(
        running.actions.recv_timeout(Duration::from_millis(700)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));

    // Another pad arrives and is read.
    trees.pad("event9", 71);
    let second = trees.path("event9");
    assert!(wait_until(|| read_only_fds(&second).len() == 1));
    trees.send("event9", &press(BTN_EAST));
    assert_eq!(running.next(), Action::Back);
    let lines = running.lines();
    assert_eq!(
        lines,
        Vec::<String>::new(),
        "coming and going logs nothing: {lines:?}"
    );
}

#[test]
fn a_pad_that_cannot_be_opened_or_read_is_logged_once() {
    let mut trees = Trees::new();
    trees.pad("event2", 64);
    trees.missing_pad("event3", 65);
    trees.silent_pad("event4", 66);
    let good = trees.path("event2");
    let missing = trees.path("event3");
    let silent = trees.path("event4");
    let missing_text = missing.display().to_string();
    let silent_text = silent.display().to_string();

    let running = Harness::start(&trees);
    running.on();
    assert!(wait_until(|| read_only_fds(&good).len() == 1));
    assert!(
        wait_until(|| {
            let lines = running.lines();
            lines.iter().any(|line| line.contains(&missing_text))
                && lines.iter().any(|line| line.contains(&silent_text))
        }),
        "both failures reach the log: {:?}",
        running.lines()
    );
    let count = |needle: &str| {
        running
            .lines()
            .iter()
            .filter(|line| line.contains(needle))
            .count()
    };
    assert_eq!(count(&missing_text), 1);
    assert_eq!(count(&silent_text), 1);

    trees.send("event2", &press(BTN_SOUTH));
    assert_eq!(running.next(), Action::Press);

    // Another pad arriving makes the reader look again; each failure stays logged once.
    trees.pad("event5", 67);
    let other = trees.path("event5");
    assert!(wait_until(|| read_only_fds(&other).len() == 1));
    trees.send("event5", &press(BTN_EAST));
    assert_eq!(running.next(), Action::Back);
    assert_eq!(count(&missing_text), 1);
    assert_eq!(count(&silent_text), 1);
    let lines = running.lines();
    assert!(
        !lines
            .iter()
            .any(|line| line.contains(&good.display().to_string()))
    );
    assert!(
        !lines
            .iter()
            .any(|line| line.contains(&other.display().to_string()))
    );
}

#[test]
fn records_split_across_reads_and_dropped_records_follow_the_kernel_protocol() {
    let mut trees = Trees::new();
    trees.pad("event2", 64);
    let node = trees.path("event2");
    let running = Harness::start(&trees);
    running.on();
    assert!(wait_until(|| read_only_fds(&node).len() == 1));

    // A record split between two writes still makes one action.
    let whole = key(BTN_SOUTH, 1);
    trees.send_bytes("event2", &whole[..10]);
    thread::sleep(Duration::from_millis(60));
    trees.send_bytes("event2", &whole[10..]);
    trees.send("event2", &[syn()]);
    assert_eq!(running.next(), Action::Press);
    trees.send("event2", &release(BTN_SOUTH));

    // Records after SYN_DROPPED are skipped until the next SYN_REPORT.
    trees.send("event2", &[dropped(), key(BTN_EAST, 1), syn()]);
    // Two controls in one packet both count, in the order they came.
    trees.send("event2", &[key(BTN_SOUTH, 1), key(BTN_TL, 1), syn()]);
    assert_eq!(running.next(), Action::Press);
    assert_eq!(running.next(), Action::PreviousSection);
}
