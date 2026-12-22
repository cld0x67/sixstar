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
        assert_eq!(screen.logs.runs.len(), 2);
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
    use std::sync::Mutex;

    use sixstar::ui::{Choice, Event, Origin, Portal, PortalError, Slot, Which};

    use super::assert_found;
    use crate::{FakeCheck, Home, Run, Setup};

    /// What the stand-in for the system's window answers.
    static CHOSEN: Mutex<Option<PathBuf>> = Mutex::new(None);

    #[expect(
        clippy::unnecessary_wraps,
        reason = "it has the type of the system's window, which can fail"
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
                sentence: "The file window didn't open. Type the path instead.".to_owned()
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
        let mut run = Run::start(&home, &FakeCheck::default());
        let screen = run.until("the check answered", |screen| {
            screen.stage != sixstar::ui::Stage::Checking
        });
        assert_eq!(screen.exe, Slot::Empty);

        run.handle(Event::ChooseExe);
        let meanwhile = run.during(std::time::Duration::from_millis(300));
        assert!(meanwhile.is_empty(), "a cancelled window showed a screen");

        run.handle(Event::Typed(Which::Folder, game.clone()));
        let screen = run.until("the folder searched", |screen| {
            matches!(screen.folder, Slot::Filled { .. })
        });
        assert_eq!(screen.exe, Slot::NotFound);
        assert_found(&screen.folder, &game, Origin::Chosen);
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
    use std::ffi::OsStr;
    use std::fs;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::process::{self, Command};
    use std::sync::OnceLock;
    use std::thread;
    use std::time::Duration;

    use sixstar::engine::fetch::{self, Cancel};
    use sixstar::engine::hardware::{HeapError, Maker, Problem, Raised};
    use sixstar::engine::launch;
    use sixstar::engine::list::CardMaker;
    use sixstar::engine::setup::{self, Files, Part, Planned, Ready, SetupError};
    use sixstar::engine::state::{DataFolder, Profile, Settings};
    use sixstar::ui::{
        Elevate, Event, Getting, Page, Phase, Progress, ProtonSettings, Running, Section, Stage,
        Step,
    };

    use super::keep_paths;
    use crate::harness::card;
    use crate::{FakeCheck, Home, Run, Setup};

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
        assert_eq!(screen.page, Page::Settings(Section::Folders));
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
        let screen = run.until("the check answered", |screen| screen.stage == Stage::Ready);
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
                    assert_eq!(files.maker, CardMaker::Nvidia);
                    let mut ready = ready_nowhere(data, files, cancel, told)?;
                    ready.larp = setup::prepared_larp(data.path(), files);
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
                            .join("tools/.setup/larp/v1.3.1+3.4.22/bin/larp.exe")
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
                version: files.larp.version.clone(),
                download: 100 * MIB,
            },
            Planned {
                part: Part::ControllerSupport,
                version: files.sdl3.version.clone(),
                download: 10 * MIB,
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
        _data: &DataFolder,
        _files: &Files,
        _cancel: &Cancel,
        _told: &mut dyn FnMut(setup::Event),
    ) -> Result<Ready, SetupError> {
        Ok(READY.get().expect("the test placed larp").clone())
    }

    static READY: OnceLock<Ready> = OnceLock::new();

    /// The stand-in for `larp.exe` that the Windows start's own tests build, built once for the
    /// host under a name its source decides.
    fn probe() -> PathBuf {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/launch/windows_probe.rs");
        let text = fs::read(&source).expect("read the probe's source");
        let key = text.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
        });
        let built = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("probe-{key:016x}.exe"));
        if !built.is_file() {
            let fresh = built.with_file_name(format!("probe-{key:016x}-{}.exe", process::id()));
            let status = Command::new("rustc")
                .args(["--edition", "2024", "-o"])
                .arg(&fresh)
                .arg(&source)
                .status()
                .expect("start rustc");
            assert!(status.success(), "rustc: {status}");
            // Another test may have built the same program meanwhile.
            if fs::rename(&fresh, &built).is_err() {
                assert!(built.is_file(), "the probe is nowhere");
            }
        }
        built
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
        let saves = larp.join("game-data");
        READY
            .set(Ready {
                larp_exe: bin.join("larp.exe"),
                larp: larp.clone(),
                maker: CardMaker::Nvidia,
                caches: larp.join("game-cache"),
                saves,
            })
            .expect("one start of this test");
        let check = nvidia_check(Vec::new());
        // `sleep` in the exe's name keeps the probe running until it is ended.
        let (_home, mut run) = ready_to_play(
            "windows-start",
            "sleep-game.exe",
            &check,
            Setup {
                prepare: ready_at_once,
                start: sixstar::engine::launch::start,
                ..Setup::default()
            },
        );

        run.handle(Event::Play);
        let screen = run.until("the game runs", |screen| {
            matches!(screen.stage, Stage::Running(_))
        });
        assert_eq!(
            screen.stage,
            Stage::Running(Running {
                phase: Phase::Starting,
                lines: Vec::new()
            })
        );
        run.handle(Event::Play);
        let meanwhile = run.during(Duration::from_millis(500));
        assert!(
            meanwhile
                .iter()
                .all(|screen| matches!(screen.stage, Stage::Running(_))),
            "{meanwhile:?}"
        );

        run.handle(Event::Stop);
        let screen = run.until("the game ended", |screen| {
            !matches!(screen.stage, Stage::Running(_))
        });
        assert_eq!(screen.stage, Stage::Stopped);
        drop(run);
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
            maker: CardMaker::Nvidia,
            saves: larp.join("saves"),
            caches: larp.join("caches"),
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
                    let value = start
                        .variables
                        .get(OsStr::new("LARP_RESOLUTION"))
                        .expect("the output in the Windows start");
                    fs::File::options()
                        .create_new(true)
                        .write(true)
                        .open(start.data_folder.join("resolution"))
                        .expect("one start")
                        .write_all(value.as_encoded_bytes())
                        .expect("record the output");
                    Err(launch::StartError::AlreadyRunning)
                },
                ..Setup::default()
            };
            let check = FakeCheck::four_k(Maker::Nvidia, mib);
            let mut run = Run::start_with(&home, &check, setup);
            let stage = run.play_on_small_display();
            run.until("the start answered", |screen| {
                matches!(screen.stage, Stage::Failed(_))
            });
            let received = fs::read_to_string(home.folders().data.join("resolution"))
                .expect("the start received its output");
            assert_eq!(received, output, "{mib}: {profile:?} {wayland} {extra:?}");
            crate::harness::assert_memory_advice(&stage, advice);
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

    fn larp_exe() -> PathBuf {
        PathBuf::from(r"C:\SixStar\tools\.setup\larp\v1.3.1+3.2\bin\larp.exe")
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
    /// big enough again, the advice is gone.
    #[test]
    fn elevate_runs_the_heap_fix_and_the_advice_clears() {
        #[expect(
            clippy::unnecessary_wraps,
            reason = "it has the type of the fix, which can fail"
        )]
        fn raised(larp: &Path, mebibytes: u32) -> Result<Raised, HeapError> {
            assert_eq!((larp, mebibytes), (larp_exe().as_path(), 2048));
            Ok(Raised::Cleared { found: 2048 })
        }
        let home = Home::new("windows-elevate");
        let check = nvidia_check(vec![small_heap(Some(larp_exe()))]);
        let mut run = Run::start_with(
            &home,
            &check,
            Setup {
                raise_shader_heap: raised,
                ..Setup::default()
            },
        );
        let screen = run.until("the heap's advice", |screen| {
            screen.stage != Stage::Checking
        });
        assert_eq!(screen.stage, Stage::Advised(HEAP_ADVICE.to_owned()));
        assert_eq!(screen.elevate, Elevate::Offered);
        let asked = check.asked().len();

        // What the next check reads after the fix.
        check.problems.lock().expect("the problems").clear();
        run.handle(Event::Elevate);
        let screen = run.until("the advice cleared", |screen| screen.stage == Stage::Ready);
        assert_eq!(screen.elevate, Elevate::None);
        // The heap is read again.
        check.wait_asked(asked + 1);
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
        let home = Home::new("windows-declined");
        let check = nvidia_check(vec![small_heap(Some(larp_exe()))]);
        let mut run = Run::start_with(
            &home,
            &check,
            Setup {
                raise_shader_heap: declined,
                ..Setup::default()
            },
        );
        run.until("the heap's advice", |screen| {
            screen.elevate == Elevate::Offered
        });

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
