//! The window's connection on each system: what runs on Linux, Windows and macOS alike, and
//! what each of them does on its own. Paths are compared as the system resolves them, since Windows
//! resolves the test's folders with a prefix the search leaves out.

use std::fs;
use std::path::Path;

/// The slot holds `path`, as the system resolves it, found as `origin` says.
fn assert_found(slot: &sixstar::ui::Slot, path: &Path, origin: sixstar::ui::Origin) {
    let sixstar::ui::Slot::Filled {
        path: shown,
        origin: how,
    } = slot
    else {
        panic!("{slot:?} holds no {}", path.display());
    };
    let resolved = |path: &Path| fs::canonicalize(path).expect("the path exists");
    assert_eq!(
        (resolved(shown), *how),
        (resolved(path), origin),
        "{}",
        shown.display()
    );
}

/// Settings that name `game` and its `exe`, kept before a start.
fn keep_paths(home: &crate::Home, game: &Path, exe: &Path) {
    let mut kept = sixstar::engine::state::Settings::default();
    kept.game_folder = Some(game.to_owned());
    kept.game_exe = Some(exe.to_owned());
    kept.save(&home.folders().config)
        .expect("save the game's paths");
}

/// On every system.
mod every {
    use std::fs;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};

    use sixstar::engine::find::{self, Cancel, FolderAnswer, Stop};
    use sixstar::ui::{Event, LogText, Origin, Page, Platform, Slot, Which};

    use super::{assert_found, keep_paths};
    use crate::{FakeCheck, Home, Run, Setup};

    #[cfg(target_os = "linux")]
    const THIS: Platform = Platform::Linux;
    #[cfg(windows)]
    const THIS: Platform = Platform::Windows;
    #[cfg(not(any(target_os = "linux", windows)))]
    const THIS: Platform = Platform::MacOs;

    /// The window reads the settings of this system's folders and names the system it runs
    /// on, which decides its permanent lines.
    #[test]
    fn the_window_opens_on_the_kept_settings_and_names_its_system() {
        let home = Home::new("systems-opens");
        let game = home.game_folder("my-game");
        let exe = home.exe("my-game/game.exe");
        keep_paths(&home, &game, &exe);
        let mut run = Run::start(&home, &FakeCheck::default());

        let screen = run.until("the kept paths", |screen| {
            screen.folder.path().is_some() && screen.exe.path().is_some()
        });
        assert_eq!(screen.platform, THIS);
        assert_eq!(
            screen.folder,
            Slot::Filled {
                path: game,
                origin: Origin::Chosen
            }
        );
        assert_eq!(
            screen.exe,
            Slot::Filled {
                path: exe,
                origin: Origin::Chosen
            }
        );
    }

    /// A first start with no game chosen yet takes that for what it is: not an error to log, on
    /// the window and on its Logs page.
    #[test]
    fn a_fresh_start_and_its_logs_page_log_no_data_folder_error() {
        let home = Home::new("systems-fresh-log");
        let mut run = Run::start(&home, &FakeCheck::default());
        run.until("the first screen", |_| true);
        run.handle(Event::OpenLogs);
        run.until("Logs", |screen| screen.page == Page::Logs);
        let log = run.log.lock().expect("the log").clone();
        assert!(
            !log.iter().any(|line| line.contains("the data folder:")),
            "{log:?}"
        );
    }

    static ASLEEP: AtomicBool = AtomicBool::new(true);

    /// A search on a drive that does not answer until the test lets it.
    fn sleeping_drive(picked: &std::path::Path, cancel: &Cancel) -> Result<FolderAnswer, Stop> {
        while ASLEEP.load(Ordering::SeqCst) && !cancel.is_stopped() {
            thread::sleep(Duration::from_millis(10));
        }
        find::exe_from_folder(picked, cancel)
    }

    /// A typed path searches beside the window, which answers a click within
    /// 100 ms meanwhile; the search fills the other slot, and closing the window ends the
    /// launcher at once.
    #[test]
    fn a_search_runs_beside_the_window_and_closing_ends_the_launcher() {
        let home = Home::new("systems-search");
        let game = home.game_folder("my-game");
        let exe = home.exe("my-game/game.exe");
        let mut run = Run::start_with(
            &home,
            &FakeCheck::default(),
            Setup {
                exe_from_folder: sleeping_drive,
                ..Setup::default()
            },
        );
        run.until("the first screen", |_| true);

        run.handle(Event::Typed(Which::Folder, game.clone()));
        run.until("the search runs", |screen| {
            matches!(screen.folder, Slot::Searching { .. })
        });
        let clicked = Instant::now();
        run.handle(Event::OpenSettings);
        let screen = run.until("Settings in front", |screen| {
            matches!(screen.page, Page::Settings(_))
        });
        let answered = clicked.elapsed();
        assert!(
            answered < Duration::from_millis(100),
            "the window answered after {answered:?}"
        );
        assert!(matches!(screen.folder, Slot::Searching { .. }));

        ASLEEP.store(false, Ordering::SeqCst);
        let screen = run.until("the exe found", |screen| screen.exe.path().is_some());
        assert_found(&screen.folder, &game, Origin::Chosen);
        assert_found(&screen.exe, &exe, Origin::FoundInside);

        let closing = Instant::now();
        drop(run);
        assert!(closing.elapsed() < Duration::from_secs(2));
    }

    /// The Logs page lists the run logs of the data folder, the newest first, and reads the
    /// newest.
    #[test]
    fn the_logs_page_lists_and_reads_the_run_logs() {
        let home = Home::new("systems-logs");
        let logs = home.folders().data.join("logs");
        fs::create_dir_all(&logs).expect("create the logs' folder");
        fs::write(logs.join("sixstar-run-000001.log"), "older\n").expect("write a log");
        // A second apart, which every file system tells apart.
        thread::sleep(Duration::from_millis(1100));
        fs::write(
            logs.join("sixstar-run-000002.log"),
            "first line\nsecond line\n",
        )
        .expect("write a log");
        let mut run = Run::start(&home, &FakeCheck::default());
        run.until("the first screen", |_| true);

        run.handle(Event::OpenLogs);
        let screen = run.until("the newest log read", |screen| {
            matches!(screen.logs.text, LogText::Read(_))
        });
        assert_eq!(screen.page, Page::Logs);
        assert_eq!(screen.logs.games.len(), 2);
        let LogText::Read(lines) = &screen.logs.text else {
            unreachable!("waited for it")
        };
        assert_eq!(
            [lines.line(0), lines.line(1), lines.line(2)],
            [Some("first line"), Some("second line"), None]
        );
    }
}

/// Windows and macOS: the system's own window to choose in, and each system's answer when the
/// window cannot open: the path box on macOS, a cancel on Windows.
#[cfg(not(target_os = "linux"))]
mod chooser {
    use std::path::PathBuf;
    use std::sync::{Condvar, Mutex};

    use sixstar::ui::{Choice, Event, Origin, Portal, PortalError, Slot, Which};

    use super::assert_found;
    use crate::{FakeCheck, Home, Run, Setup};

    /// What the stand-in for the system's window answers.
    static CHOSEN: Mutex<Option<PathBuf>> = Mutex::new(None);

    #[expect(
        clippy::unnecessary_wraps,
        reason = "it has the type of the system's window, which can fail"
    )]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "it has the type of the system's window, which takes the choice by value"
    )]
    fn chooses_the_folder(
        choice: Choice,
        _start_in: Option<&std::path::Path>,
    ) -> Result<Option<PathBuf>, PortalError> {
        assert_eq!(choice, Choice::Slot(Which::Folder));
        Ok(CHOSEN.lock().expect("the chosen path").clone())
    }

    /// Choose folder opens the system's window, and the folder chosen there fills its slot
    /// and finds the exe.
    #[test]
    fn the_folder_chosen_in_the_systems_window_fills_its_slot() {
        let home = Home::new("systems-chosen");
        let game = home.game_folder("my-game");
        let exe = home.exe("my-game/game.exe");
        *CHOSEN.lock().expect("the chosen path") = Some(game.clone());
        let mut run = Run::start_with(
            &home,
            &FakeCheck::default(),
            Setup {
                portal: Portal::with(chooses_the_folder),
                ..Setup::default()
            },
        );
        run.until("the first screen", |_| true);

        run.handle(Event::ChooseFolder);
        let screen = run.until("the exe found", |screen| screen.exe.path().is_some());
        assert_found(&screen.folder, &game, Origin::Chosen);
        assert_found(&screen.exe, &exe, Origin::FoundInside);
    }

    /// How many of the windows below opened, and the exe the test lets them answer with.
    static STANDING: (Mutex<(usize, Option<PathBuf>)>, Condvar) =
        (Mutex::new((0, None)), Condvar::new());

    /// A window that stands until the test has an answer. Only the one for the exe gives it.
    #[expect(
        clippy::unnecessary_wraps,
        reason = "it has the type of the system's window, which can fail"
    )]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "it has the type of the system's window, which takes the choice by value"
    )]
    fn stands(
        choice: Choice,
        _start_in: Option<&std::path::Path>,
    ) -> Result<Option<PathBuf>, PortalError> {
        let (standing, changed) = &STANDING;
        let mut now = standing.lock().expect("the windows");
        now.0 += 1;
        changed.notify_all();
        let now = changed
            .wait_while(now, |now| now.1.is_none())
            .expect("the windows");
        let is_for_the_exe = choice == Choice::Slot(Which::Exe);
        Ok(now.1.clone().filter(|_| is_for_the_exe))
    }

    /// The system's window cannot be closed from outside. A press for a choice whose window still
    /// stands opens no second one, also after another choice came between, and the answer of the
    /// one that stands counts.
    #[test]
    fn a_choice_whose_window_stands_opens_no_second_one() {
        let home = Home::new("systems-stands");
        let exe = home.exe("my-game/game.exe");
        let mut run = Run::start_with(
            &home,
            &FakeCheck::default(),
            Setup {
                portal: Portal::with(stands),
                ..Setup::default()
            },
        );
        run.until("the first screen", |_| true);
        let (standing, changed) = &STANDING;
        let opened = |count: usize| {
            let now = standing.lock().expect("the windows");
            let patience = std::time::Duration::from_secs(20);
            let (now, _) = changed
                .wait_timeout_while(now, patience, |now| now.0 < count)
                .expect("the windows");
            assert_eq!(now.0, count);
        };

        run.handle(Event::ChooseExe);
        opened(1);
        run.handle(Event::ChooseExe);
        run.handle(Event::ChooseFolder);
        opened(2);
        run.handle(Event::ChooseExe);
        // The launcher has taken that press once it shows the next place.
        run.handle(Event::OpenSettings);
        run.until("Settings", |screen| {
            matches!(screen.page, sixstar::ui::Page::Settings(_))
        });
        standing.lock().expect("the windows").1 = Some(exe.clone());
        changed.notify_all();
        let screen = run.until("the chosen exe", |screen| screen.exe.path().is_some());
        assert_found(&screen.exe, &exe, Origin::Chosen);
        opened(2);
    }

    /// On macOS a window to choose in that does not open leaves the path box in the slot
    /// with its own sentence, never the Linux portal's, and a typed path still searches.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_window_that_does_not_open_leaves_the_path_box() {
        let home = Home::new("systems-unopened");
        let game = home.game_folder("my-game");
        let mut run = Run::start(&home, &FakeCheck::default());
        run.until("the first screen", |_| true);

        run.handle(Event::ChooseExe);
        let screen = run.until("the path box", |screen| {
            matches!(screen.exe, Slot::Typing { .. })
        });
        assert_eq!(
            screen.exe,
            Slot::Typing {
                sentence: "The file window didn't open. Type the path instead.".to_owned(),
                earlier: Box::default(),
            }
        );

        run.handle(Event::Typed(Which::Folder, game.clone()));
        let screen = run.until("the folder searched", |screen| {
            matches!(screen.folder, Slot::Filled { .. })
        });
        assert_found(&screen.folder, &game, Origin::Chosen);
    }

    /// On Windows a file window that cannot open reads as a cancel: Choose leaves the slot
    /// as it was, the path box does not appear on its own, and a typed path still searches.
    #[cfg(windows)]
    #[test]
    fn a_window_that_cannot_open_reads_as_a_cancel() {
        let home = Home::new("systems-cancel");
        let game = home.game_folder("my-game");
        let mut run = Run::start_with(
            &home,
            &FakeCheck::default(),
            Setup {
                portal: Portal::with(answers_and_counts),
                ..Setup::default()
            },
        );
        let screen = run.until("the check answered", |screen| {
            screen.stage != sixstar::ui::Stage::Checking
        });
        assert_eq!(screen.exe, Slot::Empty);

        // A second window opens only once the launcher has the answer of the first.
        choose_until_answered(&run, 2);
        let meanwhile = run.during(std::time::Duration::from_millis(300));
        assert!(meanwhile.is_empty(), "a cancelled window showed a screen");

        run.handle(Event::Typed(Which::Folder, game.clone()));
        let screen = run.until("the folder searched", |screen| {
            matches!(screen.folder, Slot::Filled { .. })
        });
        assert_eq!(screen.exe, Slot::NotFound);
        assert_found(&screen.folder, &game, Origin::Chosen);

        // A pick after the cancel fills the slot.
        let exe = home.exe("my-game/game.exe");
        ANSWERS.lock().expect("the answers").1 = Some(exe.clone());
        // The first of the two may still be a cancel given just before.
        choose_until_answered(&run, 2);
        let screen = run.until("the exe picked", |screen| {
            matches!(screen.exe, Slot::Filled { .. })
        });
        assert_found(&screen.exe, &exe, Origin::Chosen);
    }

    /// How often the stand-in below answered, and what it answers: a cancel at first.
    #[cfg(windows)]
    static ANSWERS: Mutex<(usize, Option<PathBuf>)> = Mutex::new((0, None));

    #[cfg(windows)]
    #[expect(
        clippy::unnecessary_wraps,
        reason = "it has the type of the system's window, which can fail"
    )]
    fn answers_and_counts(
        _choice: Choice,
        _start_in: Option<&std::path::Path>,
    ) -> Result<Option<PathBuf>, PortalError> {
        let mut answers = ANSWERS.lock().expect("the answers");
        answers.0 += 1;
        Ok(answers.1.clone())
    }

    /// Presses Choose exe until its window answered `more` times: a press while a window is still
    /// open, or before its answer reached the launcher, opens no other.
    #[cfg(windows)]
    fn choose_until_answered(run: &Run, more: usize) {
        let answered = || ANSWERS.lock().expect("the answers").0;
        let (wanted, end) = (
            answered() + more,
            std::time::Instant::now() + std::time::Duration::from_secs(20),
        );
        while answered() < wanted {
            assert!(
                std::time::Instant::now() < end,
                "an answer never reached the launcher"
            );
            run.handle(Event::ChooseExe);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

/// Linux and Windows: the card the check names.
#[cfg(any(target_os = "linux", windows))]
mod cards {
    use sixstar::engine::hardware::Maker;
    #[cfg(target_os = "linux")]
    use sixstar::engine::hardware::Problem;
    use sixstar::ui::{Stage, UntestedCard};

    use crate::harness::card_named;
    use crate::{FakeCheck, Home, Run};

    /// The mark the screen carries for a card of `maker` the driver calls `name`, or for no card
    /// (`None`), once the check answered.
    fn mark_for(maker: Option<Maker>, name: Option<&str>) -> Option<UntestedCard> {
        let home = Home::new("systems-card");
        let check = FakeCheck::default();
        *check.card.lock().expect("the card") =
            maker.zip(name).map(|(maker, name)| card_named(maker, name));
        let mut run = Run::start(&home, &check);
        let screen = run.until("the check answered", |screen| {
            screen.stage != Stage::Checking
        });
        screen.untested_card
    }

    /// On Linux every detected card but the tested AMD Radeon RX 7900 XTX,
    /// with its driver tag ignored, carries the untested mark; the same name on another or an
    /// unknown maker is marked, as are another AMD card, NVIDIA, Intel and no known maker. No
    /// card carries none. Windows marks the whole system instead of the card.
    #[test]
    fn cards_nobody_tested_are_marked_on_linux() {
        let cases = [
            (
                Some(Maker::Amd),
                Some("AMD Radeon RX 7900 XTX (RADV NAVI31)"),
            ),
            (Some(Maker::Amd), Some("AMD Radeon RX 7900 XTX")),
            (
                Some(Maker::Amd),
                Some("AMD Radeon RX 7900 XTX (LLVM 19.1.7)"),
            ),
            (Some(Maker::Nvidia), Some("AMD Radeon RX 7900 XTX")),
            (Some(Maker::Intel), Some("AMD Radeon RX 7900 XTX")),
            (Some(Maker::Other), Some("AMD Radeon RX 7900 XTX")),
            (
                Some(Maker::Other),
                Some("AMD Radeon RX 7900 XTX (RADV NAVI31)"),
            ),
            (
                Some(Maker::Amd),
                Some("AMD Radeon RX 7900 XT (RADV NAVI31)"),
            ),
            (Some(Maker::Nvidia), Some("NVIDIA GeForce RTX 4080")),
            (Some(Maker::Intel), Some("Intel Arc A770")),
            (Some(Maker::Other), Some("A card of no known maker")),
            (None, None),
        ];
        let marks = cases.map(|(maker, name)| mark_for(maker, name));
        #[cfg(target_os = "linux")]
        let expected = [
            None,
            None,
            None,
            Some(UntestedCard),
            Some(UntestedCard),
            Some(UntestedCard),
            Some(UntestedCard),
            Some(UntestedCard),
            Some(UntestedCard),
            Some(UntestedCard),
            Some(UntestedCard),
            None,
        ];
        #[cfg(windows)]
        let expected = [None; 12];
        for ((maker, name), (mark, expected)) in
            cases.into_iter().zip(marks.into_iter().zip(expected))
        {
            assert_eq!(mark, expected, "{maker:?} {name:?}");
        }
    }

    /// The mark follows the card of each fresh report. A report that names no card
    /// clears it and leaves that report's problem beside Play; a later report that names an
    /// untested card brings the mark back.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_mark_follows_each_fresh_report() {
        let home = Home::new("systems-card-reports");
        let check = FakeCheck::default();
        *check.card.lock().expect("the card") =
            Some(card_named(Maker::Other, "A card of no known maker"));
        let mut run = Run::start(&home, &check);
        let first = run.until("the first report", |screen| screen.stage == Stage::Ready);
        assert_eq!(first.untested_card, Some(UntestedCard));

        // The stage changes with each report, so until waits for the fresh one, not the screen
        // already shown.
        let asked = check.asked().len();
        *check.card.lock().expect("the card") = None;
        *check.problems.lock().expect("the problems") = vec![Problem::NoGraphicsCard];
        run.launcher.came_to_front();
        check.wait_asked(asked + 1);
        let missing = run.until("the missing card's report", |screen| {
            matches!(screen.stage, Stage::Blocked(_))
        });
        assert_eq!(missing.untested_card, None);

        let asked = check.asked().len();
        *check.card.lock().expect("the card") = Some(card_named(Maker::Intel, "Intel Arc A770"));
        check.problems.lock().expect("the problems").clear();
        run.launcher.came_to_front();
        check.wait_asked(asked + 1);
        let back = run.until("the untested card's report", |screen| {
            screen.stage == Stage::Ready
        });
        assert_eq!(back.untested_card, Some(UntestedCard));
    }
}

/// Windows: what it leaves out, its larp's setup and start through the window, and the shader
/// heap's fix.
#[cfg(windows)]
mod windows {
    use std::collections::{BTreeMap, BTreeSet};
    use std::ffi::OsStr;
    use std::fs;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::process;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};
    use std::thread;
    use std::time::{Duration, Instant};

    use serde_json::{Value, json};
    use sixstar::engine::builds::{self, InstallError, LookupError, Source};
    use sixstar::engine::fetch::{self, Cancel};
    use sixstar::engine::hardware::{
        self, Computer, Facts, HeapError, Maker, Needs, PageFile, Problem, Raised, X86_64_V3,
    };
    use sixstar::engine::launch;
    use sixstar::engine::list::{Build as ListedBuild, CardMaker, Lists, System};
    use sixstar::engine::saves::{self, Saves};
    use sixstar::engine::setup::{self, Files, Part, Planned, Ready, SetupError};
    use sixstar::engine::state::{DataFolder, Profile, Settings, Sources, State};
    use sixstar::engine::update::Updates;
    use sixstar::ui::{
        BuildRef, BuildSource, Check, Elevate, Event, Getting, Page, Phase, Progress,
        ProtonSettings, RaiseShaderHeap, Reason, Running, Section, Stage, Step,
    };

    use super::keep_paths;
    use crate::harness::card;
    use crate::official::{
        answer, asked_for, larp_package, place_larp_folder, place_packages, wait_requested, write,
    };
    use crate::{FakeCheck, Home, Run, Setup, stand_in};

    /// The larp folder of the packages that the built-in list names for an NVIDIA card: their
    /// versions, then the first 16 digits of their checksums.
    const NVIDIA_LARP_FOLDER: &str = "v1.3.1+3.4.22+646510d49837cad8+274a51d063f1e66d";
    const STOPPED_GETTING: &str = "Stopped. Press Play to resume.";
    const MIB: u64 = 1 << 20;

    /// A check that names an NVIDIA card, for which the list names Windows' larp.
    fn nvidia_check(problems: Vec<Problem>) -> FakeCheck {
        let check = FakeCheck::finding(problems);
        *check.card.lock().expect("the card") = Some(card(Maker::Nvidia));
        check
    }

    /// A start that is ready to play, with the game's exe named `exe_name` in its folder.
    fn ready_to_play(name: &str, exe_name: &str, check: &FakeCheck, setup: Setup) -> (Home, Run) {
        let home = Home::new(name);
        let game = home.game_folder("my-game");
        let exe = home.exe(&format!("my-game/{exe_name}"));
        keep_paths(&home, &game, &exe);
        let mut run = Run::start_with(&home, check, setup);
        run.until("ready to play", |screen| screen.stage == Stage::Ready);
        (home, run)
    }

    /// A settings file of 0.1.0 with a repository link gives an own card on Windows that is not
    /// the played one and whose yes does not count: no permanent line, the official larp starts
    /// and its version and offers stand on Updates and Play. A larp of the link that lies
    /// installed in the data folder changes nothing either.
    #[test]
    fn an_old_repository_link_gives_an_unconfirmed_card_and_the_official_larp_plays() {
        let home = Home::new("windows-link-unsupported");
        let game = home.game_folder("my-game");
        let exe = home.exe("my-game/game.exe");
        let mut settings = Settings::default();
        settings.game_folder = Some(game);
        settings.game_exe = Some(exe);
        let link = "https://forge.example/maker/larp";
        let build = builds::larp_build(link).expect("the link's build");
        let mut stored = serde_json::to_value(&settings).expect("the settings as JSON");
        stored["sources"]["larp_repository"] = json!(link);
        stored["confirmed_larp"] =
            serde_json::to_value(builds::Source::of(&build)).expect("the link's source");
        fs::create_dir_all(home.folders().config).expect("the config folder");
        fs::write(
            home.folders().config.join("settings.json"),
            stored.to_string(),
        )
        .expect("write the old link settings");
        // The link's larp installed here under the name Windows looks for.
        let source = builds::Source::of(&build);
        let key = source.key().to_string();
        let folder = home
            .folders()
            .data
            .join("tools")
            .join(format!("maker-{}", &key[..16]));
        let slot = folder.join("v1.3.1");
        fs::create_dir_all(slot.join("files/bin")).expect("make the larp's folder");
        fs::write(slot.join("files/bin/larp.exe"), b"MZ").expect("write the larp's program");
        fs::write(
            slot.join("record.json"),
            json!({
                "sha256": "0".repeat(64),
                "kind": "Zip",
                "entries": [],
            })
            .to_string(),
        )
        .expect("write the version's record");
        fs::write(
            folder.join(".installed.json"),
            json!({
                "source": source,
                "version": "v1.3.1",
                "published": 1,
                "fraction": "",
                "alternate": false,
                "sha256": "0".repeat(64),
            })
            .to_string(),
        )
        .expect("write the installed record");
        assert!(builds::installed(&home.folders().data, &build).is_some());
        let check = nvidia_check(Vec::new());
        let mut run = Run::start(&home, &check);
        let screen = run.until("the check answered and the card found its larp", |screen| {
            screen.stage != Stage::Checking
                && screen
                    .builds
                    .cards
                    .iter()
                    .any(|card| card.source == BuildSource::Own && card.installed)
        });
        assert_eq!(screen.stage, Stage::Ready, "the official larp starts");
        let asked = check.wait_asked(2);
        assert!(
            asked.last().is_some_and(|needs| needs.larp.is_some()),
            "the check saw the official larp of the card: {asked:?}"
        );
        assert_eq!(screen.builds.cards[0].source, BuildSource::Official);
        assert_eq!(
            screen.builds.cards[screen.builds.chosen].source,
            BuildSource::Official,
            "the old link's card is not the played one"
        );
        let own = screen
            .builds
            .cards
            .iter()
            .find(|card| card.source == BuildSource::Own)
            .expect("the old link's card");
        assert_eq!(own.name, "larp");
        assert_eq!(own.line, "forge.example/maker");
        assert!(own.ask_first, "its old yes does not count on Windows");
        assert!(own.installed, "its installed larp is still found");
        assert!(
            screen
                .more
                .updates
                .larp
                .as_deref()
                .is_some_and(|version| version != "Not installed"),
            "the official larp's version stands: {:?}",
            screen.more.updates.larp
        );
        assert_eq!(screen.saves.build, "larp (official)");
    }

    /// The sandbox's parts are left out on Windows: the sandbox counts as on whatever the
    /// settings file says, the Proton section holds nothing, and Settings opens on Folders.
    #[test]
    fn windows_leaves_out_what_only_the_sandbox_has() {
        let home = Home::new("windows-left-out");
        let mut kept = Settings::default();
        kept.sandbox_off = true;
        kept.save(&home.folders().config)
            .expect("save the settings");
        let mut run = Run::start(&home, &nvidia_check(Vec::new()));
        let screen = run.until("the check answered", |screen| {
            screen.stage != Stage::Checking
        });
        assert!(!screen.more.advanced.sandbox_off);
        assert_eq!(screen.more.proton, ProtonSettings::default());
        assert_eq!(screen.more.updates.proton, None);

        run.handle(Event::OpenSettings);
        let screen = run.until("Settings in front", |screen| {
            matches!(screen.page, Page::Settings(_))
        });
        assert_eq!(screen.page, Page::Settings(Section::Graphics));
    }

    #[test]
    #[expect(clippy::result_large_err, reason = "the Windows setup callback type")]
    fn a_saved_alternative_never_prepares_the_official_windows_program() {
        let home = Home::new("windows-alternative");
        let mut kept = Settings::default();
        kept.game_folder = Some(home.game_folder("my-game"));
        kept.game_exe = Some(home.exe("my-game/game.exe"));
        kept.build = Some("fast".into());
        kept.save(&home.folders().config).unwrap();
        let check = nvidia_check(Vec::new());
        let mut run = Run::start_with(
            &home,
            &check,
            Setup {
                prepare: |_, _, _, _| panic!("prepared the wrong program"),
                ..Setup::default()
            },
        );
        let screen = run.until("the check answered", |screen| {
            screen.stage
                == Stage::Failed("fast is no longer offered. Pick another build.".to_owned())
                && screen.builds.chosen == 1
                && screen.builds.cards.len() >= 2
        });
        assert_eq!(screen.builds.chosen, 1);
        assert_eq!(
            screen.builds.cards[1].source,
            sixstar::ui::BuildSource::Unlisted
        );
        assert!(!screen.builds.cards[1].installed);
        assert!(check.wait_asked(1).iter().all(|needs| needs.larp.is_none()));
        run.handle(Event::Play);
        run.until("Play refused", |screen| {
            matches!(screen.stage, Stage::Failed(_))
        });
        assert_eq!(home.settings().build.as_deref(), Some("fast"));
        run.handle(Event::ChooseBuild(sixstar::ui::BuildRef::Official));
        let recovered = run.until("official selected", |screen| {
            screen.builds.chosen == 0 && screen.builds.cards.len() == 1
        });
        assert_eq!(
            recovered.builds.cards[0].id,
            sixstar::ui::BuildRef::Official
        );
        assert_eq!(home.settings().build, None);
        drop(run);
        let mut run = Run::start_with(
            &home,
            &check,
            Setup {
                prepare: |data, files, cancel, told| {
                    assert_eq!(files.maker, Some(CardMaker::Nvidia));
                    let mut ready = ready_nowhere(data, files, cancel, told)?;
                    ready.larp = setup::prepared_larp(data.path(), files)
                        .expect("the official larp's folder");
                    ready.larp_exe = ready.larp.join("bin/larp.exe");
                    fs::create_dir_all(ready.larp.join("bin")).unwrap();
                    fs::write(&ready.larp_exe, b"official").unwrap();
                    Ok(ready)
                },
                start: |start| {
                    assert_eq!(
                        start.program,
                        start
                            .data_folder
                            .join("tools/.setup/larp")
                            .join(NVIDIA_LARP_FOLDER)
                            .join("bin/larp.exe")
                    );
                    fs::write(
                        start.data_folder.join("plan"),
                        fs::read(&start.program).unwrap(),
                    )
                    .unwrap();
                    Err(launch::StartError::AlreadyRunning)
                },
                ..Setup::default()
            },
        );
        let screen = run.until("official after restart", |s| s.stage == Stage::Ready);
        assert_eq!(screen.builds.chosen, 0);
        assert_eq!(screen.builds.cards.len(), 1);
        run.handle(Event::Play);
        run.until("official plan captured", |s| {
            matches!(s.stage, Stage::Failed(_))
        });
        assert_eq!(
            fs::read(home.folders().data.join("plan")).unwrap(),
            b"official"
        );
    }

    /// Gets larp ready until the person cancels: the plan, then 41 of larp's 100 MiB.
    #[expect(clippy::result_large_err, reason = "it has the type of Windows' setup")]
    fn downloads_until_cancelled(
        _data: &DataFolder,
        files: &Files,
        cancel: &Cancel,
        told: &mut dyn FnMut(setup::Event),
    ) -> Result<Ready, SetupError> {
        told(setup::Event::Plan(vec![
            Planned {
                part: Part::Larp,
                version: files
                    .larp
                    .as_ref()
                    .expect("the official larp's package")
                    .version
                    .clone(),
                is_here: false,
                download: 100 * MIB,
                size: 100 * MIB,
            },
            Planned {
                part: Part::ControllerSupport,
                version: files.sdl3.version.clone(),
                is_here: false,
                download: 10 * MIB,
                size: 10 * MIB,
            },
        ]));
        told(setup::Event::Fetching {
            part: Part::Larp,
            progress: fetch::Progress {
                step: fetch::Step::Downloading,
                done: 41 * MIB,
                total: 100 * MIB,
            },
        });
        while !cancel.is_cancelled() {
            thread::sleep(Duration::from_millis(10));
        }
        Err(SetupError::Cancelled)
    }

    /// Play with nothing ready runs Windows' setup and shows the Getting ready list with
    /// its share, and Cancel stops it.
    #[test]
    fn play_gets_larp_ready_with_its_share_and_cancel_stops_it() {
        let check = nvidia_check(Vec::new());
        let (_home, mut run) = ready_to_play(
            "windows-getting",
            "game.exe",
            &check,
            Setup {
                prepare: downloads_until_cancelled,
                ..Setup::default()
            },
        );

        run.handle(Event::Play);
        let screen = run.until("larp downloading", |screen| {
            matches!(&screen.stage, Stage::Getting(Getting { steps, .. })
                if steps.first().is_some_and(|step| matches!(step.progress, Progress::Active { .. })))
        });
        let Stage::Getting(getting) = screen.stage else {
            unreachable!("waited for it")
        };
        assert_eq!(
            getting.steps,
            vec![
                Step {
                    name: "larp v1.3.1".to_owned(),
                    progress: Progress::Active {
                        done: 41 * MIB,
                        total: 100 * MIB
                    }
                },
                Step {
                    name: "Controller support".to_owned(),
                    progress: Progress::Waiting
                },
            ]
        );

        run.handle(Event::CancelGetting);
        let screen = run.until("stopped", |screen| matches!(screen.stage, Stage::Failed(_)));
        assert_eq!(screen.stage, Stage::Failed(STOPPED_GETTING.to_owned()));
    }

    /// A finished setup whose `larp.exe` the test placed: [`READY`].
    #[expect(
        clippy::result_large_err,
        clippy::unnecessary_wraps,
        reason = "it has the type of Windows' setup"
    )]
    fn ready_at_once(
        data: &DataFolder,
        _files: &Files,
        _cancel: &Cancel,
        _told: &mut dyn FnMut(setup::Event),
    ) -> Result<Ready, SetupError> {
        // The start makes the caches in the data folder alone, as the setup lays them out.
        Ok(Ready {
            caches: data.path().join("game/cache/larp-windows"),
            ..READY.get().expect("the test placed larp").clone()
        })
    }

    static READY: OnceLock<Ready> = OnceLock::new();

    /// The stand-in for `larp.exe` that the Windows start's own tests build.
    fn probe() -> PathBuf {
        built("tests/launch/windows_probe.rs", "probe")
    }

    /// A stand-in of other tests. It loads no runtime of the system's, which may lie beside it as
    /// a few bytes.
    fn built(source: &str, name: &str) -> PathBuf {
        stand_in::built(source, name, &["-C", "target-feature=+crt-static"])
    }

    /// Play starts larp, here the probe that stands in for it, through Windows' start; a
    /// second Play is refused while it runs, and Stop ends it as stopped, not as a crash.
    #[test]
    fn play_starts_the_game_and_stop_ends_it() {
        let larp = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("launcher-windows-larp-{}", process::id()));
        let bin = larp.join("bin");
        fs::create_dir_all(&bin).expect("create larp's folder");
        fs::copy(probe(), bin.join("larp.exe")).expect("place the probe");
        READY
            .set(Ready {
                larp_exe: bin.join("larp.exe"),
                larp: larp.clone(),
                maker: Some(CardMaker::Nvidia),
                caches: larp.join("game-cache"),
                saves: larp.join("game-data"),
                official: true,
                set_aside: BTreeSet::new(),
                put_back: BTreeSet::new(),
            })
            .expect("one start of this test");
        let check = nvidia_check(Vec::new());
        // Changing the console of the very-high preset hides which preset the settings alone
        // would fit: the run keeps the preset the window picked.
        let home = Home::new("windows-start");
        let game = home.game_folder("my-game");
        let exe = home.exe("my-game/sleep-game.exe");
        let mut kept = Settings::default();
        kept.game_folder = Some(game);
        kept.game_exe = Some(exe);
        kept.profile_switches
            .insert("--console".to_owned(), "series-s".to_owned());
        kept.save(&home.folders().config)
            .expect("save the game's paths");
        // `sleep` in the exe's name keeps the probe running until it is ended.
        let mut run = Run::start_with(
            &home,
            &check,
            Setup {
                prepare: ready_at_once,
                start: sixstar::engine::launch::start,
                ..Setup::default()
            },
        );
        run.until("ready to play", |screen| screen.stage == Stage::Ready);
        let slot = home
            .folders()
            .data
            .join("game/data/00000000/saves")
            .join("slot");
        write(&slot, b"before");

        run.handle(Event::Play);
        let screen = run.until("the game runs", |screen| {
            matches!(screen.stage, Stage::Running(_))
        });
        assert!(
            matches!(
                &screen.stage,
                Stage::Running(Running {
                    phase: Phase::Starting,
                    since: Some(_),
                    lines,
                }) if lines.is_empty()
            ),
            "{:?}",
            screen.stage
        );
        run.handle(Event::Play);
        let meanwhile = run.during(Duration::from_millis(500));
        assert!(
            meanwhile
                .iter()
                .all(|screen| matches!(screen.stage, Stage::Running(_))),
            "{meanwhile:?}"
        );
        write(&slot, b"after");

        run.handle(Event::Stop);
        let screen = run.until("the game ended", |screen| {
            !matches!(screen.stage, Stage::Running(_))
        });
        assert_eq!(screen.stage, Stage::Stopped);
        drop(run);
        // The window's Play recorded its run in the data folder's history.
        let mut state = State::open(home.folders()).expect("the folders are let go");
        let data = state.judge().expect("the data folder");
        let record =
            sixstar::engine::state::history::Record::open(&data).expect("open the history");
        assert_eq!(record.runs().len(), 1);
        let recorded = record.last().expect("the run");
        assert_eq!(
            recorded.ending,
            sixstar::engine::state::history::Ending::Stopped
        );
        assert_eq!(recorded.build.name, "larp");
        assert_eq!(
            recorded.preset,
            Some(sixstar::engine::state::history::PresetInfo {
                id: Some("very-high".to_owned()),
                name: "Very High".to_owned(),
            }),
            "the preset the window picked on the card the check found, even with the console changed"
        );
        // The saves were copied before the first start of this version and after the game.
        let kept = Saves::open(data, state.settings()).expect("the saves");
        let kinds: Vec<_> = kept
            .list()
            .expect("the backups")
            .into_iter()
            .map(|backup| (backup.kind, backup.build.version))
            .collect();
        assert_eq!(
            kinds,
            [
                (saves::Kind::AfterGame, "v1.3.1".to_owned()),
                (saves::Kind::BeforeVersion, "v1.3.1".to_owned()),
            ]
        );
        drop(fs::remove_dir_all(&larp));
    }

    /// A finished setup in a folder nobody starts anything from.
    #[expect(
        clippy::result_large_err,
        clippy::unnecessary_wraps,
        reason = "it has the type of Windows' setup"
    )]
    fn ready_nowhere(
        data: &DataFolder,
        _files: &Files,
        _cancel: &Cancel,
        _told: &mut dyn FnMut(setup::Event),
    ) -> Result<Ready, SetupError> {
        let larp = data.path().join("uninstalled");
        Ok(Ready {
            larp_exe: larp.join("bin").join("larp.exe"),
            larp: larp.clone(),
            maker: Some(CardMaker::Nvidia),
            saves: larp.join("saves"),
            caches: larp.join("caches"),
            official: true,
            set_aside: BTreeSet::new(),
            put_back: BTreeSet::new(),
        })
    }

    #[test]
    fn windows_warns_for_the_started_resolution_not_the_wayland_option() {
        const FULL: &str = "1920x1080";
        const QHD: &str = "2560x1440";
        const UHD: &str = "3840x2160";
        const SHORT_QHD: Option<[&str; 2]> = Some(["7.3", "7.4"]);
        const SHORT_UHD: Option<[&str; 2]> = Some(["8.3", "8.4"]);
        for (mib, profile, wayland, extra, output, advice) in [
            (8593, Some(UHD), FULL, None, UHD, SHORT_UHD),
            (8594, Some(UHD), FULL, None, UHD, None),
            (7518, Some(FULL), UHD, None, FULL, None),
            (7518, None, FULL, None, QHD, SHORT_QHD),
            (7519, None, UHD, None, QHD, None),
            (19_999, None, FULL, None, QHD, None),
            (20_000, None, FULL, None, UHD, None),
            (8593, Some(FULL), QHD, Some(UHD), UHD, SHORT_UHD),
            (8594, Some(FULL), QHD, Some(UHD), UHD, None),
            (7518, Some(UHD), QHD, Some(FULL), FULL, None),
            (7518, Some(FULL), UHD, Some(QHD), QHD, SHORT_QHD),
            (7519, Some(FULL), UHD, Some(QHD), QHD, None),
            (8593, Some(UHD), "1x1", None, UHD, SHORT_UHD),
        ] {
            let home = Home::new("windows-output");
            let mut settings = Settings::default();
            settings.daily_update_check = false;
            settings.game_folder = Some(home.game_folder("my-game"));
            settings.game_exe = Some(home.exe("my-game/game.exe"));
            settings.profile = Profile::named("very-high".to_owned());
            for (map, value) in [
                (&mut settings.profile_switches, profile),
                (&mut settings.wayland_driver_options, Some(wayland)),
                (&mut settings.extra_variables, extra),
            ] {
                if let Some(value) = value {
                    map.insert("LARP_RESOLUTION".to_owned(), value.to_owned());
                }
            }
            settings
                .save(&home.folders().config)
                .expect("save the settings");
            let setup = Setup {
                prepare: ready_nowhere,
                start: |start| {
                    let value = match start.variables.get(OsStr::new("LARP_RESOLUTION")) {
                        Some(value) => value.as_encoded_bytes().to_vec(),
                        None => start
                            .graphics
                            .files
                            .iter()
                            .flat_map(|file| file.values.iter())
                            .find_map(|(key, value)| {
                                (key == "resolution").then(|| value.as_bytes().to_vec())
                            })
                            .expect("the output in the Windows start"),
                    };
                    fs::File::options()
                        .create_new(true)
                        .write(true)
                        .open(start.data_folder.join("resolution"))
                        .expect("one start")
                        .write_all(&value)
                        .expect("record the output");
                    Err(launch::StartError::AlreadyRunning)
                },
                ..Setup::default()
            };
            let check = FakeCheck::four_k(Maker::Nvidia, mib);
            let mut run = Run::start_with(&home, &check, setup);
            let screen = run.play_on_small_display();
            run.until("the start answered", |screen| {
                matches!(screen.stage, Stage::Failed(_))
            });
            let received = fs::read_to_string(home.folders().data.join("resolution"))
                .expect("the start received its output");
            assert_eq!(received, output, "{mib}: {profile:?} {wayland} {extra:?}");
            crate::harness::assert_memory_warning(&screen, advice);
        }
    }

    /// The preset picked on Play is the one the window shows after a restart and the one larp is
    /// started with, on a card that would be given another; a check that no host answers says so.
    #[test]
    fn windows_starts_the_picked_preset_after_a_restart() {
        let home = Home::new("windows-preset");
        let mut settings = Settings::default();
        settings.daily_update_check = false;
        settings.game_folder = Some(home.game_folder("my-game"));
        settings.game_exe = Some(home.exe("my-game/game.exe"));
        settings
            .save(&home.folders().config)
            .expect("save the settings");
        let check = FakeCheck::four_k(Maker::Nvidia, 16 << 10);
        let setup = || Setup {
            prepare: ready_nowhere,
            start: |start| {
                let words: Vec<_> = start
                    .arguments
                    .iter()
                    .map(|word| word.to_string_lossy().into_owned())
                    .collect();
                let mut lines = vec![format!("arguments: {}", words.join(" "))];
                for file in &start.graphics.files {
                    for (key, value) in &file.values {
                        lines.push(format!("{key} = {value}"));
                    }
                }
                fs::write(start.data_folder.join("planned"), lines.join("\n"))
                    .expect("write the plan down");
                Err(launch::StartError::AlreadyRunning)
            },
            ..Setup::default()
        };
        let mut run = Run::start_with(&home, &check, setup());
        run.until("the presets", |screen| screen.picture.profiles.len() == 5);
        run.handle(Event::PickProfile(1));
        run.until("the choice", |screen| {
            screen.picture.reason == Reason::ChosenByPerson && screen.picture.chosen == 1
        });
        drop(run);

        let mut run = Run::start_with(&home, &check, setup());
        run.until("the kept choice", |screen| {
            screen.picture.chosen == 1 && matches!(screen.stage, Stage::Ready | Stage::Advised(_))
        });
        run.handle(Event::CheckUpdates);
        run.until("no host", |screen| {
            screen.more.updates.news.as_deref() == Some("No update server responded.")
        });
        run.handle(Event::Play);
        run.until("the start", |screen| {
            matches!(screen.stage, Stage::Failed(_))
        });
        let plan = fs::read_to_string(home.folders().data.join("planned")).expect("the plan");
        for wanted in [
            "--stream-budget 2400",
            "resolution = 1920x1080",
            "upscaler_mode = performance",
            "texture_detail = 2 levels down",
            "console = series-s",
        ] {
            assert!(plan.contains(wanted), "{wanted}: {plan}");
        }
    }

    /// A start that Windows refuses says so with its sentence.
    #[test]
    fn a_start_that_fails_says_why() {
        let check = nvidia_check(Vec::new());
        let (_home, mut run) = ready_to_play(
            "windows-refused",
            "game.exe",
            &check,
            Setup {
                prepare: ready_nowhere,
                ..Setup::default()
            },
        );

        run.handle(Event::Play);
        let screen = run.until("the start refused", |screen| {
            matches!(screen.stage, Stage::Failed(_))
        });
        assert_eq!(
            screen.stage,
            Stage::Failed("The game is already running. Stop it first.".to_owned())
        );
    }

    /// The official files for an NVIDIA card, as the built-in list names them.
    fn official_files(home: &Home) -> Files {
        let config = home.folders().config;
        let updates = Updates::start(Lists::open(&config), &config, None, false, |_| {})
            .expect("the update thread");
        Files::for_start(&updates, Some(&card(Maker::Nvidia)), &Sources::default())
            .expect("the list's files")
    }

    /// A launcher whose data folder holds the official larp whole, and whose check then found its
    /// shader heap small: the advice stands beside Play. Gives that `larp.exe` too, as the
    /// launcher named its folder to the check.
    fn heap_advised(name: &str, raise: RaiseShaderHeap) -> (Home, FakeCheck, Run, PathBuf) {
        let home = Home::new(name);
        let (files, larp) = (official_files(&home), larp_package(b"the official larp"));
        place_packages(&home.folders().data, &files, &larp);
        place_larp_folder(&home.folders().data, &files, &larp);
        let check = nvidia_check(Vec::new());
        let mut run = Run::start_with(
            &home,
            &check,
            Setup {
                raise_shader_heap: raise,
                ..Setup::default()
            },
        );
        // The first check finds the card, which the second one's larp is for.
        let asked = check.wait_asked(2);
        let larp = asked[1].larp.clone().expect("the official larp's folder");
        assert!(larp.ends_with(NVIDIA_LARP_FOLDER), "{}", larp.display());
        let larp_exe = larp.join("bin").join("larp.exe");
        *check.problems.lock().expect("the problems") = vec![small_heap(Some(larp_exe.clone()))];
        run.launcher.came_to_front();
        let screen = run.until("the heap's advice", |screen| {
            screen.elevate == Elevate::Offered
        });
        assert_eq!(screen.stage, Stage::Advised(HEAP_ADVICE.to_owned()));
        (home, check, run, larp_exe)
    }

    fn small_heap(larp: Option<PathBuf>) -> Problem {
        Problem::SmallShaderHeap {
            found: 512,
            wanted: 2048,
            larp,
        }
    }

    const HEAP_ADVICE: &str = "NVIDIA's driver gives larp a 512 MB shader heap, \
                               which can crash the game after loading. Raise it to 2048 MB: \
                               Windows asks for administrator rights once.";

    /// The shader heap's advice carries Elevate, which runs the fix; once the heap reads
    /// big enough again, the advice is gone. A check that has nothing to do with the fix leaves
    /// both while Windows' prompt is open.
    #[test]
    fn elevate_runs_the_heap_fix_and_the_advice_clears() {
        let (home, check, mut run, larp_exe) = heap_advised("windows-elevate", asked_for);
        let data = home.folders().data;
        run.handle(Event::Elevate);
        run.until("the fix under way", |screen| {
            screen.elevate == Elevate::Running
        });
        wait_requested(&data, &larp_exe, 2048);

        // The window comes to the front: the heap is still small.
        let asked = check.asked().len();
        run.launcher.came_to_front();
        check.wait_asked(asked + 1);
        run.handle(Event::OpenSettings);
        let screen = run.until("Settings in front", |screen| {
            matches!(screen.page, Page::Settings(_))
        });
        assert_eq!(
            (screen.stage, screen.elevate),
            (Stage::Advised(HEAP_ADVICE.to_owned()), Elevate::Running)
        );

        // What the next check reads after the fix.
        let asked = check.asked().len();
        check.problems.lock().expect("the problems").clear();
        answer(&data, "cleared");
        let screen = run.until("the advice cleared", |screen| screen.stage == Stage::Ready);
        assert_eq!(screen.elevate, Elevate::None);
        // The heap is read again.
        check.wait_asked(asked + 1);
        wait_requested(&data, &larp_exe, 2048);
    }

    /// A prompt the person declined leaves the advice's button and, in the advice's place,
    /// the command that raises the heap by hand.
    #[test]
    fn a_declined_prompt_leaves_the_command_by_hand() {
        fn declined(_larp: &Path, _mebibytes: u32) -> Result<Raised, HeapError> {
            Err(HeapError::Declined {
                command: "\"C:\\larp\\bin\\larp.exe\" nv-profile --mb 2048".to_owned(),
            })
        }
        let (_home, _check, mut run, _larp_exe) = heap_advised("windows-declined", declined);
        run.handle(Event::Elevate);
        let screen = run.until("the command by hand", |screen| {
            screen.stage != Stage::Advised(HEAP_ADVICE.to_owned())
                && screen.elevate == Elevate::Offered
        });
        assert_eq!(
            screen.stage,
            Stage::Advised(
                "The shader heap wasn't raised. Run this in a terminal opened as \
                 administrator: \"C:\\larp\\bin\\larp.exe\" nv-profile --mb 2048"
                    .to_owned()
            )
        );
    }

    /// A heap that another program's profile holds, which larp's fix would not change,
    /// carries no button.
    #[test]
    fn a_heap_of_another_profile_offers_no_button() {
        let home = Home::new("windows-other-profile");
        let check = nvidia_check(vec![small_heap(None)]);
        let mut run = Run::start(&home, &check);
        let screen = run.until("the heap's advice", |screen| {
            matches!(screen.stage, Stage::Advised(_))
        });
        assert_eq!(
            screen.stage,
            Stage::Advised(
                "NVIDIA's driver gives larp a 512 MB shader heap through \
                 another program's profile, which can crash the game after loading."
                    .to_owned()
            )
        );
        assert_eq!(screen.elevate, Elevate::None);
    }

    /// Every file below `folder` with its bytes, by its full path.
    fn contents(folder: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut found = BTreeMap::new();
        for entry in fs::read_dir(folder).expect("list a folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                found.append(&mut contents(&path));
            } else {
                let bytes = fs::read(&path).expect("read a file");
                found.insert(path, bytes);
            }
        }
        found
    }

    /// A data folder set up before larp's folder was named by the checksums: Play makes the new
    /// folder from the packages that are there, starts that one, and changes no byte of the old
    /// folder or of the saves.
    #[test]
    fn play_after_the_update_starts_the_new_larp_folder_and_leaves_the_old() {
        let home = Home::new("windows-upgrade");
        let game = home.game_folder("my-game");
        let exe = home.exe("my-game/game.exe");
        keep_paths(&home, &game, &exe);
        let data = home.folders().data;
        place_packages(
            &data,
            &official_files(&home),
            &larp_package(b"the official larp"),
        );
        let old = data.join("tools/.setup/larp/v1.3.1+3.4.22");
        for (name, bytes) in larp_package(b"the larp of the setup before") {
            write(&old.join(name), &bytes);
        }
        write(&old.join("bin/SDL3.dll"), b"the SDL3 before");
        write(&old.join("logs/play.log"), b"a run");
        let saves = data.join("game/data");
        write(&saves.join("profile/save.bin"), b"a save");
        let before = (contents(&old), contents(&saves));

        let mut run = Run::start_with(
            &home,
            &nvidia_check(Vec::new()),
            Setup {
                prepare: setup::prepare,
                start: |start| {
                    let started = start.program.strip_prefix(&start.data_folder);
                    let started = started.expect("larp below the data folder");
                    write(
                        &start.data_folder.join("started-path"),
                        started.as_os_str().as_encoded_bytes(),
                    );
                    fs::copy(&start.program, start.data_folder.join("started")).unwrap();
                    Err(launch::StartError::AlreadyRunning)
                },
                ..Setup::default()
            },
        );
        run.until("ready to play", |screen| screen.stage == Stage::Ready);
        run.handle(Event::Play);
        run.until("the start captured", |screen| {
            matches!(screen.stage, Stage::Failed(_))
        });
        let started = fs::read_to_string(data.join("started-path")).expect("the program's path");
        assert_eq!(
            Path::new(&started),
            Path::new("tools/.setup/larp")
                .join(NVIDIA_LARP_FOLDER)
                .join("bin/larp.exe")
        );
        assert_eq!(
            fs::read(data.join("started")).expect("the program started"),
            b"the official larp"
        );
        assert_eq!((contents(&old), contents(&saves)), before);
    }

    /// The larp folder each finished check was given, in their order.
    type FinishedChecks = Arc<Mutex<Vec<Option<PathBuf>>>>;

    /// The real check on a computer of the test's own with one NVIDIA card.
    fn real_check(home: &Home) -> (Arc<Check>, FinishedChecks) {
        const RUNTIME: [&str; 3] = ["MSVCP140.dll", "VCRUNTIME140.dll", "VCRUNTIME140_1.dll"];
        let computer = home.root.join("computer");
        for name in RUNTIME {
            write(&computer.join("System32").join(name), b"MZ");
        }
        let launcher = computer.join("sixstar.exe");
        fs::copy(stand_in(), &launcher).expect("place the stand-in");
        let adapter = json!({
            "name": "NVIDIA card",
            "vendor": 0x10de,
            "video_memory": 16_u64 << 30,
            "software": false,
            "remote": false,
            "driver": [32, 0, 15, 7216],
            "unified_memory": false,
            "barycentrics": true,
            "mesh_shader_tier": 10,
            "shader_model": 0x66,
            "ray_tracing_tier": 11,
            "rebar": true,
            "driver_date": null,
        });
        let seen = json!({ "Adapters": { "build": 22_631, "adapters": [adapter] } });
        write(
            &computer.join("stand-in.txt"),
            format!("print\nsixstar-cards {seen}\n").as_bytes(),
        );
        let computer = Computer {
            launcher,
            facts: Some(Facts {
                memory: Some(32 << 30),
                threads: Some(24),
                processor: Some("Test processor".to_owned()),
                cores: Some(8),
                features: Some(X86_64_V3.to_vec()),
                space: Some(500 << 30),
                shader_space: None,
                disk_free: Some(500 << 30),
                system_folder: Some(computer.join("System32")),
                gpu_preferences: BTreeMap::new(),
                page_file: Some(PageFile::SystemManaged {
                    free: Some(100 << 30),
                }),
                gpu_scheduling: Some(2),
                game_mode: Some(true),
                windows_build: Some(22_631),
                windows_edition: Some("Professional".to_owned()),
                commit_free: Some(100 << 30),
            }),
        };
        let done = FinishedChecks::default();
        let kept = Arc::clone(&done);
        let check = Arc::new(move |needs: &Needs| {
            let report = hardware::check(&computer, needs);
            kept.lock()
                .expect("the finished checks")
                .push(needs.larp.clone());
            report
        });
        (check, done)
    }

    fn stand_in() -> PathBuf {
        built("tests/hardware/windows_stand_in.rs", "stand-in")
    }

    /// From an empty data folder to the official larp, the check runs `nv-profile` only once every
    /// file of the folder is proved to come from the packages the list names: never from one that
    /// has the right names alone, a changed program or a library nobody packed.
    #[test]
    fn nothing_of_a_larp_folder_runs_before_it_is_proved() {
        let home = Home::new("windows-proof");
        let data = home.folders().data;
        let files = official_files(&home);
        let program = fs::read(stand_in()).expect("read the stand-in");
        let mut larp = larp_package(&program);
        larp.push((
            "bin/stand-in.txt",
            b"record\nlarp.exe: shader heap 512 MiB\n".to_vec(),
        ));
        let mut another = larp_package(&[program.as_slice(), b"another build"].concat());
        another.extend(larp.last().cloned());

        let (check, done) = real_check(&home);
        let mut run = Run::start_with(
            &home,
            &FakeCheck::default(),
            Setup {
                check: Some(check),
                ..Setup::default()
            },
        );
        let finished = |count: usize| {
            let end = Instant::now() + Duration::from_secs(60);
            while done.lock().expect("the finished checks").len() < count {
                assert!(Instant::now() < end, "the check never ended");
                thread::sleep(Duration::from_millis(5));
            }
        };
        // Two more checks, of which the second began after the folder was changed.
        let check_again = |run: &Run| {
            for _ in 0..2 {
                let before = done.lock().expect("the finished checks").len();
                run.launcher.came_to_front();
                finished(before + 1);
            }
            done.lock().expect("the finished checks").last().cloned()
        };
        finished(2);
        let folder = setup::prepared_larp(&data, &files).expect("the official larp's folder");
        let calls = || fs::read_to_string(folder.join("calls.txt")).unwrap_or_default();
        assert!(!folder.exists());

        // The right names, and no package they came from.
        place_larp_folder(&data, &files, &larp);
        assert_eq!(check_again(&run), Some(None));
        assert_eq!(calls(), "", "the names alone");

        // The package is there, and its program is another one.
        place_packages(&data, &files, &another);
        assert_eq!(check_again(&run), Some(None));
        assert_eq!(calls(), "", "another program");

        // The files are the package's, with a library beside them.
        place_packages(&data, &files, &larp);
        let library = folder.join("bin").join("version.dll");
        write(&library, b"MZ");
        assert_eq!(check_again(&run), Some(None));
        assert_eq!(calls(), "", "a library nobody packed");

        fs::remove_file(library).expect("take the library away");
        let checked = check_again(&run).flatten().expect("the proved folder");
        assert!(
            checked.ends_with(NVIDIA_LARP_FOLDER),
            "{}",
            checked.display()
        );
        assert!(
            !calls().is_empty() && calls().lines().all(|call| call == "nv-profile"),
            "{:?}",
            calls()
        );
        let screen = run.until("the heap's advice", |screen| {
            screen.elevate == Elevate::Offered
        });
        assert_eq!(screen.stage, Stage::Advised(HEAP_ADVICE.to_owned()));
    }

    // ---- Signed-list builds offered in the Windows window: WB-1 and WB-3 ----

    const LIST_KEY: &str = "RWSZwDJk0FKRKeOBNYzU5v6BJ5kQqff5l7X8W8pV6bH9y5nfC7BLWVby";
    const FAST_REPO: &str = "https://forge.example/maker/fast";

    fn listed_build(id: &str, name: &str, repository: &str, executable: &str) -> ListedBuild {
        ListedBuild {
            id: id.to_owned(),
            name: name.to_owned(),
            line: "A build of the test's own.".to_owned(),
            repository: repository.to_owned(),
            executable: executable.to_owned(),
            tag_prefix: None,
            tag_suffix: None,
            other_suffixes: Vec::new(),
            archive_name: None,
            archive_parts: None,
            systems: vec![System::Windows],
            makers: Vec::new(),
            not_makers: Vec::new(),
            rules: sixstar::engine::list::Rules::default(),
            direct3d: None,
            engine: sixstar::engine::list::Engine::Larp,
        }
    }

    fn build_json(build: &ListedBuild, makers: &[&str]) -> Value {
        json!({
            "id": build.id,
            "name": build.name,
            "line": build.line,
            "repository": build.repository,
            "executable": build.executable,
            "systems": ["windows"],
            "makers": makers,
        })
    }

    /// The built-in list with these builds, asking no host.
    fn windows_updates(home: &Home, builds: Value) -> Arc<Updates> {
        let config = home.folders().config;
        fs::create_dir_all(&config).expect("make the config folder");
        let mut list: Value =
            serde_json::from_str(include_str!("../../src/engine/list/built-in.json"))
                .expect("the built-in list");
        list["hosts"] = json!(["https://127.0.0.1/"]);
        list["builds"] = builds;
        let lists = Lists::open_from(&config, LIST_KEY, &list.to_string()).expect("the test list");
        Arc::new(Updates::start(lists, &config, None, false, |_| {}).expect("the update thread"))
    }

    /// Leaves `build` installed as `version` in the data folder: its files, fetch's record and the
    /// installed record. No setup runs on it.
    fn install_fixture(home: &Home, build: &ListedBuild, version: &str) {
        let data = home.folders().data;
        let key = Source::of(build).key().to_string();
        let folder = data.join("tools").join(format!("maker-{}", &key[..16]));
        let slot = folder.join(version);
        let executable = slot.join("files").join(&build.executable);
        fs::create_dir_all(executable.parent().expect("the program's folder"))
            .expect("make the release folder");
        fs::write(&executable, b"run").expect("write the program");
        let sha = fetch::Sha256::from([0x55; 32]);
        fs::write(
            slot.join("record.json"),
            json!({"sha256": sha, "kind": "Zip", "entries": []}).to_string(),
        )
        .expect("write the fetch record");
        fs::write(
            folder.join(".installed.json"),
            json!({
                "source": Source::of(build),
                "version": version,
                "published": 1,
                "fraction": "",
                "alternate": false,
                "sha256": sha,
            })
            .to_string(),
        )
        .expect("write the installed record");
    }

    #[expect(clippy::result_large_err, reason = "it has the type of Windows' setup")]
    fn never_prepare(
        _data: &DataFolder,
        _files: &Files,
        _cancel: &Cancel,
        _told: &mut dyn FnMut(setup::Event),
    ) -> Result<Ready, SetupError> {
        panic!("the setup ran without a confirmed build")
    }

    fn never_start(_start: &launch::Start) -> Result<launch::Game, launch::StartError> {
        panic!("the start ran without a confirmed build")
    }

    /// WB-1: the card lists the builds the list names for Windows and this card first, then the
    /// others gray with their reason, in the list's order.
    #[test]
    fn windows_offers_the_builds_the_list_names_for_windows_and_its_card() {
        let home = Home::new("windows-builds-offered");
        let fast = listed_build("fast", "Fast", FAST_REPO, "bin/run.exe");
        let linux_only = listed_build(
            "lin",
            "Linux only",
            "https://forge.example/maker/lin",
            "bin/run.exe",
        );
        let amd = listed_build(
            "amd",
            "AMD only",
            "https://forge.example/maker/amd",
            "bin/run.exe",
        );
        let mut linux_json = build_json(&linux_only, &[]);
        linux_json["systems"] = json!(["linux"]);
        let updates = windows_updates(
            &home,
            json!([
                build_json(&fast, &["nvidia"]),
                linux_json,
                build_json(&amd, &["amd"]),
            ]),
        );
        let check = nvidia_check(Vec::new());
        let mut run = Run::start_with(
            &home,
            &check,
            Setup {
                updates: Some(updates),
                ..Setup::default()
            },
        );
        let screen = run.until("the check answered", |screen| screen.stage == Stage::Ready);
        let shown = |screen: &sixstar::ui::Screen| {
            screen
                .builds
                .cards
                .iter()
                .filter_map(|card| match &card.id {
                    BuildRef::Official => None,
                    BuildRef::Id(id) => Some((id.clone(), card.gray, card.reason.clone())),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            shown(&screen),
            [
                ("fast".to_owned(), false, String::new()),
                ("lin".to_owned(), true, "Made for Linux.".to_owned()),
                ("amd".to_owned(), true, "Made for AMD cards.".to_owned()),
            ]
        );

        *check.card.lock().expect("the card") = Some(card(Maker::Amd));
        run.launcher.came_to_front();
        let screen = run.until("the AMD card", |screen| {
            screen
                .builds
                .cards
                .iter()
                .any(|card| matches!(&card.id, BuildRef::Id(id) if id == "amd") && !card.gray)
        });
        assert_eq!(
            shown(&screen),
            [
                ("amd".to_owned(), false, String::new()),
                ("fast".to_owned(), true, "Made for NVIDIA cards.".to_owned()),
                ("lin".to_owned(), true, "Made for Linux.".to_owned()),
            ]
        );
    }

    /// WB-3: without the yes to the warning nothing is asked of the maker's host and nothing
    /// starts; a changed repository asks the question again.
    #[test]
    fn windows_asks_before_installing_and_again_after_a_change_of_repository() {
        let home = Home::new("windows-builds-warning");
        let fast = listed_build("fast", "Fast", FAST_REPO, "bin/run.exe");
        install_fixture(&home, &fast, "v1");
        let updates = windows_updates(&home, json!([build_json(&fast, &[])]));
        let game = home.game_folder("my-game");
        let exe = home.exe("my-game/game.exe");
        let mut settings = Settings::default();
        settings.game_folder = Some(game);
        settings.game_exe = Some(exe);
        settings.build = Some("fast".to_owned());
        fs::create_dir_all(home.folders().config).expect("make the config folder");
        settings
            .save(&home.folders().config)
            .expect("save the settings");
        let look_ups = Arc::new(AtomicUsize::new(0));
        let installs = Arc::new(AtomicUsize::new(0));
        let look = Arc::clone(&look_ups);
        let install = Arc::clone(&installs);
        let setup = Setup {
            updates: Some(updates),
            prepare: never_prepare,
            start: never_start,
            look_up: Arc::new(
                move |_: &ListedBuild, _: &Cancel| -> Result<builds::Release, LookupError> {
                    look.fetch_add(1, Ordering::SeqCst);
                    Err(LookupError::Cancelled)
                },
            ),
            install_build: Arc::new(
                move |_: &DataFolder,
                      _: &ListedBuild,
                      _: &builds::Release,
                      _: &Cancel,
                      _: &mut dyn FnMut(fetch::Progress)|
                      -> Result<builds::Installed, InstallError> {
                    install.fetch_add(1, Ordering::SeqCst);
                    Err(InstallError::Cancelled)
                },
            ),
            ..Setup::default()
        };
        let check = nvidia_check(Vec::new());
        let mut run = Run::start_with(&home, &check, setup);
        let not_installed = Stage::Failed(
            "Fast isn't installed. Install it on the Builds page, or pick another build."
                .to_owned(),
        );
        let showing_fast = |screen: &sixstar::ui::Screen| {
            screen.stage == not_installed
                && screen.builds.cards.len() >= 2
                && matches!(&screen.builds.cards[1].id, BuildRef::Id(id) if id == "fast")
        };
        let screen = run.until("the check answered", showing_fast);
        assert!(screen.builds.cards[1].ask_first);
        assert!(!screen.builds.cards[1].installed);
        let consent = screen.builds.consents[1].clone();

        // Play is refused, naming the build, and no host is asked and nothing starts.
        run.handle(Event::Play);
        let screen = run.until("Play refused", |screen| {
            matches!(screen.stage, Stage::Failed(_))
        });
        assert_eq!(
            screen.stage,
            Stage::Failed(
                "Fast isn't installed. Install it on the Builds page, or pick another build."
                    .to_owned()
            )
        );
        assert_eq!(look_ups.load(Ordering::SeqCst), 0);
        assert_eq!(installs.load(Ordering::SeqCst), 0);

        // An install without the yes to the warning asks nothing and installs nothing.
        run.handle(Event::InstallBuild(
            BuildRef::Id("fast".to_owned()),
            consent.clone(),
            false,
        ));
        drop(run.during(Duration::from_millis(200)));
        assert_eq!(look_ups.load(Ordering::SeqCst), 0);
        assert_eq!(installs.load(Ordering::SeqCst), 0);
        assert!(home.settings().warned_sources.is_empty());

        // With the yes, the maker's host is asked for the newest release and the source is
        // remembered.
        run.handle(Event::InstallBuild(
            BuildRef::Id("fast".to_owned()),
            consent,
            true,
        ));
        let deadline = Instant::now() + Duration::from_secs(20);
        while look_ups.load(Ordering::SeqCst) == 0 {
            assert!(Instant::now() < deadline, "the look-up never ran");
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            home.settings().warned_sources.get("fast"),
            Some(&Source::of(&fast))
        );
        drop(run);

        // The repository changes: the question comes again and Play is refused again.
        let changed = listed_build(
            "fast",
            "Fast",
            "https://forge.example/maker/fast-2",
            "bin/run.exe",
        );
        install_fixture(&home, &changed, "v1");
        let changed_updates = windows_updates(&home, json!([build_json(&changed, &[])]));
        let check = nvidia_check(Vec::new());
        let mut run = Run::start_with(
            &home,
            &check,
            Setup {
                updates: Some(changed_updates),
                prepare: never_prepare,
                start: never_start,
                ..Setup::default()
            },
        );
        let screen = run.until("the changed list", showing_fast);
        assert!(screen.builds.cards[1].ask_first);
        assert!(!screen.builds.cards[1].installed);
        run.handle(Event::Play);
        let screen = run.until("Play refused again", |screen| {
            matches!(screen.stage, Stage::Failed(_))
        });
        assert_eq!(
            screen.stage,
            Stage::Failed(
                "Fast isn't installed. Install it on the Builds page, or pick another build."
                    .to_owned()
            )
        );
    }
}

/// macOS: no system check and no start yet.
#[cfg(not(any(target_os = "linux", windows)))]
mod macos {
    use std::time::Duration;

    use sixstar::ui::{Event, Stage};

    use super::keep_paths;
    use crate::{FakeCheck, Home, Run};

    const PORT_STEPS: &str = "Playing on macOS comes in a later version. Until then, a macOS port \
                              of larp runs the game with CrossOver Preview, Rosetta 2 and Apple's \
                              Command Line Tools.";

    /// Play on macOS shows the port steps' sentence and starts nothing.
    #[test]
    fn play_shows_the_port_steps_and_starts_nothing() {
        let home = Home::new("macos-play");
        let game = home.game_folder("my-game");
        let exe = home.exe("my-game/game.exe");
        keep_paths(&home, &game, &exe);
        let mut run = Run::start(&home, &FakeCheck::default());
        let screen = run.until("the kept paths", |screen| screen.exe.path().is_some());
        assert_eq!(screen.stage, Stage::Blocked(PORT_STEPS.to_owned()));

        run.handle(Event::Play);
        let meanwhile = run.during(Duration::from_millis(500));
        assert!(
            meanwhile
                .iter()
                .all(|screen| screen.stage == Stage::Blocked(PORT_STEPS.to_owned())),
            "{meanwhile:?}"
        );
    }
}
