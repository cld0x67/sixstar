//! The advice on NVIDIA's shader heap on Windows and its Elevate button, driven through the
//! launcher's worker on the test's own thread, so that each test decides what changes between the
//! advice, the press, the request and its answer. The request is written down and never made:
//! nothing here runs a program or shows a prompt.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use serde_json::Value;
use tempfile::TempDir;

use super::{CheckRun, Heap, Message, Parts, Worker};
use crate::engine;
use crate::engine::builds::{InstallError, LookupError};
use crate::engine::find;
use crate::engine::hardware::{
    Card, Driver, DriverId, Kind, Maker, Needs, Problem, Report, SystemFacts,
};
use crate::engine::launch;
use crate::engine::list::{Lists, Size};
use crate::engine::setup::{Files, SetupError};
use crate::engine::state::{Folders, Profile};
use crate::engine::update::Updates;
use crate::ui::Portal;
use crate::ui::screen::{Elevate, Event, Screen, Stage};

use official::{
    answer, asked_for, forget_request, larp_package, place_larp_folder, place_packages,
    requests_in, wait_requested,
};

#[path = "../../support/official.rs"]
mod official;

const WAIT: Duration = Duration::from_secs(20);
const BUILT_IN: &str = include_str!("../../../src/engine/list/built-in.json");
/// The checksum the built-in list names for larp's Windows package for NVIDIA cards.
const NVIDIA_LARP: &str = "646510d49837cad8b7efc6adb5b48a7e1abcad36da95a07bee05cde66e6dd7a8";
const OTHER_LARP: &str = "746510d49837cad8b7efc6adb5b48a7e1abcad36da95a07bee05cde66e6dd7a8";

/// The update thread over the built-in list with `larp` as the checksum of NVIDIA's larp.
fn updates(config: &Path, larp: &str) -> Arc<Updates> {
    let list: Value = serde_json::from_str(BUILT_IN).expect("the built-in list");
    let text = list.to_string();
    assert!(text.contains(NVIDIA_LARP), "the built-in list changed");
    let key = Lists::open(config).trusted_key().to_owned();
    let lists = Lists::open_from(config, &key, &text.replace(NVIDIA_LARP, larp))
        .expect("the list with another larp");
    Arc::new(Updates::start(lists, config, None, false, |_| {}).expect("the update thread"))
}

fn card(maker: Maker, mebibytes: u64) -> Card {
    Card {
        name: "A graphics card".to_owned(),
        maker,
        kind: Kind::Own,
        video_memory: mebibytes << 20,
        driver: Driver {
            id: DriverId::Nvidia,
            name: "a driver".to_owned(),
            version: "620.73".to_owned(),
            number: [620, 73, 0],
        },
        missing: Vec::new(),
        full_ray_tracing: true,
        uuid: None,
    }
}

/// A worker whose last report found a small shader heap in the official larp folder, which its
/// data folder holds whole.
struct Bench {
    root: TempDir,
    worker: Worker,
    messages: mpsc::Receiver<Message>,
    log: Arc<Mutex<Vec<String>>>,
}

impl Bench {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("a folder for the test");
        let folders = Folders {
            config: root.path().join("config"),
            data: root.path().join("data"),
        };
        let updates = updates(&folders.config, NVIDIA_LARP);
        let log = Arc::new(Mutex::new(Vec::new()));
        let parts = Parts {
            folders: Ok(folders),
            home: None,
            portal: Portal::with(|_, _| Ok(None)),
            exe_from_folder: find::exe_from_folder,
            folder_from_exe: find::folder_from_exe,
            look: Arc::new(|_, _| None),
            check: Arc::new(|_: &Needs| panic!("the worker asked the check by itself")),
            log: {
                let log = Arc::clone(&log);
                Arc::new(move |line: &str| log.lock().expect("the log").push(line.to_owned()))
            },
            prepare: |_, _, _, _| Err(SetupError::Cancelled),
            start: |_| Err(launch::StartError::AlreadyRunning),
            raise_shader_heap: asked_for,
            updates: Some(updates),
            update_events: None,
            clock: crate::ui::launcher::test_day,
            download_folder: None,
            person: crate::ui::launcher::test_person(),
            look_up: Arc::new(|_, _| Err(LookupError::Cancelled)),
            install_build: Arc::new(|_, _, _, _, _| Err(InstallError::Cancelled)),
            ask_site: Arc::new(|| Some(200)),
            open_browser: Arc::new(|_| Ok(())),
        };
        let (sender, messages) = mpsc::channel();
        let mut worker = Worker::new(parts, Box::new(|_| {}), sender);
        worker.open_state();
        // A reason to check again is only noted: the test hands in the reports.
        worker.check = CheckRun::Running;
        worker.display = Some(Size {
            width: 1920,
            height: 1080,
        });
        let mut bench = Self {
            root,
            worker,
            messages,
            log,
        };
        bench.place(b"larp for NVIDIA cards");
        bench.report(card(Maker::Nvidia, 16 << 10), |heap| vec![heap]);
        bench
    }

    /// The data folder in use.
    fn data(&self) -> PathBuf {
        self.worker.data_folder().expect("a data folder")
    }

    /// The files Play starts from now, for an NVIDIA card.
    fn files(&self) -> Files {
        let updates = self.worker.updates.as_ref().expect("the updates");
        Files::for_start(
            updates,
            Some(&card(Maker::Nvidia, 16 << 10)),
            &self.worker.more.sources,
        )
        .expect("the files")
    }

    /// Places the official packages Play starts from now, and the larp folder made of them.
    fn place(&self, larp_exe: &[u8]) {
        let (data, files) = (self.data(), self.files());
        let larp = larp_package(larp_exe);
        place_packages(&data, &files, &larp);
        place_larp_folder(&data, &files, &larp);
    }

    /// The official `larp.exe` as of now.
    fn larp_exe(&self) -> PathBuf {
        engine::setup::prepared_larp(&self.data(), &self.files())
            .expect("the official larp's folder")
            .join("bin")
            .join("larp.exe")
    }

    /// A small heap that larp's own profile holds, read from the official larp of now.
    fn heap(&self, wanted: u32) -> Problem {
        Problem::SmallShaderHeap {
            found: 512,
            wanted,
            larp: Some(self.larp_exe()),
        }
    }

    /// Hands in the report of a check that found `card`, and the problems `among` puts around the
    /// small heap.
    fn report(&mut self, card: Card, among: impl FnOnce(Problem) -> Vec<Problem>) {
        let wanted = if card.video_memory >= 12 << 30 {
            2048
        } else {
            1024
        };
        let problems = among(self.heap(wanted));
        self.worker.known_card = Some(card.clone());
        self.worker.report = Some(Report {
            cards: vec![card.clone()],
            card: Some(card),
            wayland: None,
            memory: None,
            threads: None,
            display: None,
            system: SystemFacts::default(),
            problems,
        });
        self.worker.forget_other_heap();
    }

    fn screen(&mut self) -> Screen {
        self.worker.show();
        self.worker.screen.clone()
    }

    /// The line beside Play, when it is advice, and the button under it.
    fn beside_play(&mut self) -> (Option<String>, Elevate) {
        let screen = self.screen();
        let line = match screen.stage {
            Stage::Advised(line) => Some(line),
            // A chosen build whose files are gone is refused beside Play, with no fix to offer.
            Stage::Ready | Stage::Failed(_) => None,
            stage => panic!("{stage:?} beside Play"),
        };
        (line, screen.elevate)
    }

    fn press(&mut self) {
        self.worker.event(Event::Elevate);
    }

    /// Feeds the worker the next answer about the heap.
    fn feed(&mut self) {
        loop {
            match self.messages.recv_timeout(WAIT).expect("an answer") {
                Message::HeapProved(fix, proved) => {
                    self.worker.heap_proved(fix, proved);
                    return;
                }
                Message::Raised(fix, raised) => {
                    self.worker.raised(*fix, raised);
                    return;
                }
                Message::BuildsSeen(look, seen) => self.worker.builds_seen(look, seen),
                _ => panic!("a message this test does not feed"),
            }
        }
    }

    /// Everything the worker logged so far.
    fn logged(&self) -> Vec<String> {
        self.log.lock().expect("the log").clone()
    }
}

/// The advice on a heap of 512 MiB that `wanted` MiB would mend.
fn advice(wanted: u32) -> String {
    format!(
        "NVIDIA's driver gives larp a 512 MB shader heap, which can crash the game after loading. \
         Raise it to {wanted} MB: Windows asks for administrator rights once."
    )
}

/// What changes between the advice and the request: each makes the advice stale.
type Change = fn(&mut Bench);

/// The person chose another data folder, which holds the same official larp.
fn another_folder(bench: &mut Bench) {
    let before = bench.data();
    let other = bench.root.path().join("other");
    fs::create_dir_all(&other).expect("make another data folder");
    bench.worker.change_data_folder(Some(other));
    assert_ne!(bench.data(), before, "the folder was refused");
    bench.place(b"larp for NVIDIA cards");
}

/// The signed list names another package of the same version, which is there and whole.
fn another_package(bench: &mut Bench) {
    let config = bench.root.path().join("config");
    bench.worker.updates = Some(updates(&config, OTHER_LARP));
    bench.place(b"another larp for NVIDIA cards");
}

fn another_build(bench: &mut Bench) {
    bench.worker.more.build = Some("fast".to_owned());
}

/// The last report names a card of another maker, whose larp is another package.
fn another_card(bench: &mut Bench) {
    let amd = card(Maker::Amd, 16 << 10);
    bench.worker.known_card = Some(amd.clone());
    bench.worker.report.as_mut().expect("a report").card = Some(amd);
}

const CHANGES: [(&str, Change); 4] = [
    ("the data folder", another_folder),
    ("the package", another_package),
    ("the build", another_build),
    ("the card", another_card),
];

/// The advice offers its fix, and one press, however often it is repeated, makes one request, for
/// the official `larp.exe` of now and the size the advice names.
#[test]
fn a_press_makes_one_request_for_the_official_larp() {
    let mut bench = Bench::new();
    let (data, larp_exe) = (bench.data(), bench.larp_exe());
    assert_eq!(bench.beside_play(), (Some(advice(2048)), Elevate::Offered));
    bench.press();
    bench.press();
    assert_eq!(bench.beside_play(), (Some(advice(2048)), Elevate::Running));
    assert_eq!(
        requests_in(&data),
        Vec::<String>::new(),
        "nothing is asked for before the files are proved"
    );
    bench.feed();
    wait_requested(&data, &larp_exe, 2048);
    bench.press();
    // A fresh report about the same larp changes nothing while the prompt is open.
    bench.report(card(Maker::Nvidia, 16 << 10), |heap| vec![heap]);
    assert_eq!(bench.beside_play(), (Some(advice(2048)), Elevate::Running));
    answer(&data, "cleared");
    bench.feed();
    assert_eq!(bench.beside_play(), (None, Elevate::None));
    assert!(
        bench.worker.check == CheckRun::RunningThenAgain,
        "the heap is read again"
    );
    wait_requested(&data, &larp_exe, 2048);
    assert!(bench.messages.try_recv().is_err(), "one press, one request");
}

/// A read of the saves covers the advice for a moment: the fix asked for before it still runs.
#[test]
fn a_read_of_the_saves_takes_no_asked_fix_back() {
    let mut bench = Bench::new();
    let (data, larp_exe) = (bench.data(), bench.larp_exe());
    bench.press();
    bench.worker.saves.reading = true;
    assert_eq!(bench.screen().stage, Stage::CheckingSaves);
    bench.feed();
    wait_requested(&data, &larp_exe, 2048);
}

/// An advice whose target changed before the press stands no more, and a press asks for nothing.
#[test]
fn a_press_after_the_target_changed_asks_for_nothing() {
    for (what, change) in CHANGES {
        let mut bench = Bench::new();
        let before = bench.data();
        change(&mut bench);
        assert_eq!(bench.beside_play(), (None, Elevate::None), "{what}");
        bench.press();
        assert!(matches!(bench.worker.heap, Heap::Untouched), "{what}");
        for data in [&before, &bench.data()] {
            assert_eq!(requests_in(data), Vec::<String>::new(), "{what}");
        }
    }
}

/// A target that changes after the press and before the request is not asked for, and neither is
/// one whose files are not those of the package. The check looks again.
#[test]
fn a_target_that_changes_before_the_request_is_not_asked_for() {
    let changed_file: Change = |bench| {
        let larp_exe = bench.larp_exe();
        fs::write(larp_exe, b"larp for nobody's cards").expect("change larp.exe");
    };
    let added_library: Change = |bench| {
        let library = bench.larp_exe().with_file_name("version.dll");
        fs::write(library, b"a library nobody packed").expect("add a library");
    };
    // The files are proved after the press: a change of theirs comes before it.
    let cases = [("larp.exe", changed_file), ("a library", added_library)]
        .map(|(what, change)| (what, change, true))
        .into_iter()
        .chain(CHANGES.map(|(what, change)| (what, change, false)));
    for (what, change, before_the_press) in cases {
        let mut bench = Bench::new();
        let before = bench.data();
        if before_the_press {
            change(&mut bench);
        }
        bench.press();
        assert!(
            matches!(
                bench.worker.heap,
                Heap::Raising {
                    requested: false,
                    ..
                }
            ),
            "{what}"
        );
        if !before_the_press {
            change(&mut bench);
        }
        bench.feed();
        assert!(matches!(bench.worker.heap, Heap::Untouched), "{what}");
        assert!(
            bench.worker.check == CheckRun::RunningThenAgain,
            "{what}: no check looks again"
        );
        for data in [&before, &bench.data()] {
            assert_eq!(requests_in(data), Vec::<String>::new(), "{what}");
        }
        assert_eq!(bench.logged().len(), 1, "{what}: {:?}", bench.logged());
    }
}

/// An answer that comes after the target changed says nothing about the new one: it neither
/// clears its advice nor leaves a command for the old one, and the new advice can be pressed.
#[test]
fn a_late_answer_leaves_the_advice_of_another_target() {
    for (what, change) in [
        ("the data folder", another_folder as Change),
        ("the package", another_package),
    ] {
        for late in ["cleared", "declined", "small"] {
            let what = format!("{what}, {late}");
            let mut bench = Bench::new();
            let (old_data, old_larp) = (bench.data(), bench.larp_exe());
            bench.press();
            bench.feed();
            wait_requested(&old_data, &old_larp, 2048);
            change(&mut bench);
            // The check of the new target found its heap small too.
            bench.report(card(Maker::Nvidia, 16 << 10), |heap| vec![heap]);
            assert_ne!(bench.larp_exe(), old_larp, "{what}");
            let fresh = (Some(advice(2048)), Elevate::Offered);
            assert_eq!(bench.beside_play(), fresh, "{what}: while it waits");
            answer(&old_data, late);
            bench.feed();
            assert_eq!(bench.beside_play(), fresh, "{what}: after it");

            let (data, larp) = (bench.data(), bench.larp_exe());
            forget_request(&old_data);
            bench.press();
            bench.feed();
            wait_requested(&data, &larp, 2048);
            answer(&data, "cleared");
            bench.feed();
            assert_eq!(bench.beside_play(), (None, Elevate::None), "{what}");
        }
    }
}

/// The box under the preset warns for the chosen preset's need alone and takes neither the
/// heap's line nor its button; larp's general word for a card under 8 GB is not shown beside
/// Play, and the heap's advice stays there with its button.
#[test]
fn the_line_and_the_button_are_about_one_problem() {
    let low = |card: &Card| Problem::LowVideoMemory {
        card: card.name.clone(),
        found: card.video_memory,
        recommended: 8 << 30,
    };
    let six = card(Maker::Nvidia, 6 << 10);
    let mut bench = Bench::new();
    bench.report(six.clone(), |heap| vec![low(&six), heap]);
    assert_eq!(
        bench.beside_play(),
        (Some(advice(1024)), Elevate::Offered),
        "the picked preset fits"
    );

    // Very High needs 7006 MiB at 1080p: the box under the preset warns and the heap's advice
    // keeps its line and button beside Play.
    bench.worker.more.profile = Profile::named("very-high".to_owned());
    assert_eq!(bench.beside_play(), (Some(advice(1024)), Elevate::Offered));
    let short = bench.screen().picture.short;
    assert!(
        short
            .as_deref()
            .is_some_and(|short| short.contains("6.9\u{a0}GB")),
        "{short:?}"
    );

    // A new check with a 12 GB card moves both the heap's want and the box, which clears.
    let twelve = card(Maker::Nvidia, 12 << 10);
    bench.report(twelve, |heap| vec![heap]);
    assert_eq!(bench.beside_play(), (Some(advice(2048)), Elevate::Offered));
    assert_eq!(bench.screen().picture.short, None);

    // Another advice before the heap's keeps its place, without a button.
    bench.worker.more.profile = Profile::named("low".to_owned());
    let partial = Problem::PartialRayTracing {
        card: six.name.clone(),
    };
    bench.report(six.clone(), |heap| vec![partial, heap]);
    let (line, button) = bench.beside_play();
    assert_ne!(line.expect("the first advice"), advice(1024));
    assert_eq!(button, Elevate::None);

    // Another program's profile holds the heap: larp's fix would not change it.
    bench.report(six.clone(), |_| {
        vec![Problem::SmallShaderHeap {
            found: 512,
            wanted: 1024,
            larp: None,
        }]
    });
    let (line, button) = bench.beside_play();
    assert!(line.is_some());
    assert_eq!(button, Elevate::None);

    bench.report(six, |_| Vec::new());
    assert_eq!(bench.beside_play(), (None, Elevate::None));
}

/// A declined prompt leaves the command and the button for another try. The command goes with the
/// report that asks for the fix no more, and does not come back with a later advice.
#[test]
fn the_command_by_hand_stays_only_as_long_as_its_problem() {
    let mut bench = Bench::new();
    let (data, larp_exe) = (bench.data(), bench.larp_exe());
    let nvidia = card(Maker::Nvidia, 16 << 10);
    answer(&data, "declined");
    bench.press();
    bench.feed();
    bench.feed();
    let by_hand = format!(
        "The shader heap wasn't raised. Run this in a terminal opened as administrator: raise {}",
        larp_exe.display()
    );
    let declined = (Some(by_hand), Elevate::Offered);
    assert_eq!(bench.beside_play(), declined);
    bench.report(nvidia.clone(), |heap| vec![heap]);
    assert_eq!(bench.beside_play(), declined, "the same problem again");

    bench.report(nvidia.clone(), |_| Vec::new());
    assert_eq!(bench.beside_play(), (None, Elevate::None));
    bench.report(nvidia, |heap| vec![heap]);
    assert_eq!(bench.beside_play(), (Some(advice(2048)), Elevate::Offered));
}

/// A heap that is still small after the fix ran keeps its advice and the button, and is read
/// again.
#[test]
fn a_heap_that_is_still_small_keeps_its_advice() {
    let mut bench = Bench::new();
    answer(&bench.data(), "small");
    bench.press();
    bench.feed();
    bench.feed();
    assert_eq!(bench.beside_play(), (Some(advice(2048)), Elevate::Offered));
    assert!(bench.worker.check == CheckRun::RunningThenAgain);
}
