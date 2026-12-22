//! The window of each system: Windows' and macOS's permanent lines, the marks of what nobody
//! played the game on, the sandbox's parts a system without it leaves out, and the Elevate button.
//! Each system's window is drawn wherever the tests run, from the system its screen names.

use std::fs;
use std::path::{Path, PathBuf};

use i_slint_core::items::AccessibleRole;
use sixstar::ui::{Elevate, Event, Origin, Platform, Screen, Section, Slot, Stage, UntestedCard};

use crate::common::screens::{self, SIZES, filled};
use crate::common::tree::DrawnText;
use crate::look::lowest_contrast;
use crate::opened::Opened;

const NO_SANDBOX_WINDOWS: &str =
    "On Windows the game runs without a sandbox and can reach your files.";
const NO_SANDBOX_MACOS: &str = "On macOS the game runs without a sandbox and can reach your files.";
const UNTESTED_WINDOWS: &str = "Untested on Windows.";
const UNTESTED_MACOS: &str = "Untested on macOS.";
const UNTESTED_CARD: &str = "Untested on this graphics card.";
const SANDBOX_OFF: &str = "The sandbox is off: the game can read and change all your files.";
/// Windows' check, blocking on a computer without Microsoft's runtime.
const NO_RUNTIME: &str = "Microsoft's Visual C++ runtime is missing \
                          (MSVCP140.dll). Install the Microsoft Visual C++ 2015-2022 \
                          Redistributable (x64).";
const PORT_STEPS: &str = "Playing on macOS comes in a later version. Until \
                          then, a macOS port of larp runs the game with CrossOver Preview, Rosetta \
                          2 and Apple's Command Line Tools.";
const HEAP_ADVICE: &str = "NVIDIA's driver gives larp a 512 MB shader heap, \
                           which can crash the game after loading. Raise it to 2048 MB: Windows \
                           asks for administrator rights once.";

fn on(platform: Platform, screen: Screen) -> Screen {
    Screen { platform, ..screen }
}

/// Every state: empty, found, getting ready, blocked, running and after a crash, with
/// the exe that was not found beside them.
fn states(platform: Platform) -> Vec<(&'static str, Screen)> {
    let blocked = Screen {
        stage: Stage::Blocked(
            if platform == Platform::MacOs {
                PORT_STEPS
            } else {
                NO_RUNTIME
            }
            .to_owned(),
        ),
        ..screens::found()
    };
    screens::all()
        .into_iter()
        .chain([("blocked", blocked)])
        .map(|(state, screen)| (state, on(platform, screen)))
        .collect()
}

/// `line` stands whole in the window, at a contrast of 4.5 to 1 at least against what lies behind
/// it, and a screen reader reads it.
fn assert_permanent(opened: &Opened, line: &str, what: &str, (width, height): (u16, u16)) {
    opened.headless.point_at((1.0, 1.0));
    let picture = opened.headless.picture(width, height);
    let texts = opened.texts();
    let index = texts
        .iter()
        .position(|text| text.text == line)
        .unwrap_or_else(|| panic!("{what}: no {line:?} among {:?}", opened.words()));
    let drawn = &texts[index];
    assert!(!drawn.is_cut && !drawn.is_clipped, "{what}: {drawn:?}");
    assert!(
        drawn.ink.left >= 0.0
            && drawn.ink.top >= 0.0
            && drawn.ink.right <= f32::from(width)
            && drawn.ink.bottom <= f32::from(height),
        "{what}: {drawn:?} leaves the window"
    );
    let contrast = lowest_contrast(opened, &picture, &texts, index);
    assert!(contrast >= 4.5, "{what}: {contrast:.2} for {drawn:?}");
    assert!(
        opened
            .nodes()
            .iter()
            .any(|node| node.role == AccessibleRole::Text && node.name == line),
        "{what}: a screen reader finds no {line:?}"
    );
}

/// Saves stands in the rail where SixStar starts the game, and not on macOS, where it starts none.
/// Mods stands there on Linux alone, the one system whose start loads them.
#[test]
fn the_way_to_saves_stands_on_linux_and_windows_alone() {
    let opened = Opened::new(&on(Platform::Linux, screens::found()), SIZES[0]);
    for (platform, expected) in [
        (
            Platform::Linux,
            ["Play", "Builds", "Mods", "Saves", "Settings"].as_slice(),
        ),
        (Platform::Windows, &["Play", "Builds", "Saves", "Settings"]),
        (Platform::MacOs, &["Play", "Builds", "Settings"]),
    ] {
        opened.display(&on(platform, screens::found()));
        opened.settle();
        let rows: Vec<String> = opened.places().into_iter().map(|row| row.name).collect();
        assert_eq!(rows, expected, "{platform:?}");
    }
}

#[test]
fn only_windows_can_recover_an_unsupported_choice_with_the_official_select_action() {
    use sixstar::ui::{BuildCard, BuildRef, BuildSource, Page};

    let mut screen = on(Platform::Windows, screens::found());
    screen.page = Page::Builds;
    screen.builds.cards = vec![
        BuildCard::official(None, false),
        BuildCard {
            id: BuildRef::Id("old".into()),
            name: "Old".into(),
            source: BuildSource::Unlisted,
            ..BuildCard::official(None, false)
        },
    ];
    screen.builds.chosen = 1;
    let opened = Opened::new(&screen, SIZES[1]);
    let select = "Select larp (official)";
    assert!(opened.control(select).enabled);
    // No maker is asked there.
    let check = "Check for updates of the builds";
    assert!(!opened.nodes().iter().any(|node| node.name == check));
    assert!(!opened.nodes().iter().any(|node| node.name == "Select Old"));
    opened.headless.click(opened.control(select).edges.centre());
    assert_eq!(opened.events(), [Event::ChooseBuild(BuildRef::Official)]);
    screen.builds.unavailable = Some("Busy".into());
    opened.display(&screen);
    assert!(
        !opened
            .nodes()
            .iter()
            .any(|node| node.name == select && node.enabled)
    );
    screen.builds.unavailable = None;
    screen.platform = Platform::MacOs;
    opened.display(&screen);
    assert!(!opened.nodes().iter().any(|node| node.name == select));
    assert_eq!(opened.events(), []);
}

/// Windows and macOS say in every state and at both sizes that the game runs
/// there without a sandbox (with the system's name), and that nobody played it there.
#[test]
fn windows_and_macos_say_permanently_that_the_game_runs_without_a_sandbox() {
    let opened = Opened::new(&on(Platform::Windows, screens::empty()), SIZES[0]);
    for (platform, line, untested) in [
        (Platform::Windows, NO_SANDBOX_WINDOWS, UNTESTED_WINDOWS),
        (Platform::MacOs, NO_SANDBOX_MACOS, UNTESTED_MACOS),
    ] {
        for (state, screen) in states(platform) {
            opened.display(&screen);
            for size in SIZES {
                let what = format!("{platform:?} {state} at {}x{}", size.0, size.1);
                assert_permanent(&opened, line, &what, size);
                assert_permanent(&opened, untested, &what, size);
            }
        }
        // On Settings too, as on every place.
        opened.display(&on(platform, screens::settings(Section::Folders)));
        assert_permanent(
            &opened,
            line,
            &format!("{platform:?} on Settings"),
            SIZES[0],
        );
    }
}

/// Linux, where the game runs in the sandbox and that was played on, has neither
/// line.
#[test]
fn linux_has_no_line_of_a_system_without_the_sandbox() {
    let opened = Opened::new(&on(Platform::Linux, screens::empty()), SIZES[0]);
    for (state, screen) in states(Platform::Linux) {
        opened.display(&screen);
        for (width, height) in SIZES {
            opened.headless.resize(width, height);
            let words = opened.words();
            assert!(
                !words
                    .iter()
                    .any(|word| word.contains("without a sandbox")
                        || word.starts_with("Untested on ")),
                "{state} at {width}x{height}: {words:?}"
            );
        }
    }
}

/// On Linux an untested card carries its mark beside the picture in every state and at
/// both sizes; a tested card or no card carries none, and Windows marks the system instead of the
/// card.
#[test]
fn linux_marks_an_untested_card_in_every_state() {
    let marked = |screen: Screen| Screen {
        untested_card: Some(UntestedCard),
        ..screen
    };
    let opened = Opened::new(&marked(on(Platform::Linux, screens::empty())), SIZES[0]);
    for (state, screen) in states(Platform::Linux) {
        opened.display(&marked(screen));
        for size in SIZES {
            let what = format!("{state} at {}x{}", size.0, size.1);
            assert_permanent(&opened, UNTESTED_CARD, &what, size);
            opened.assert_tidy_in_view(&what);
        }
    }

    opened.display(&on(Platform::Linux, screens::found()));
    assert!(!opened.words().iter().any(|word| word == UNTESTED_CARD));
    opened.display(&marked(on(Platform::Windows, screens::found())));
    assert!(!opened.words().iter().any(|word| word == UNTESTED_CARD));
}

/// Windows and macOS leave out the sandbox's switches, the Proton section, the Advanced
/// section's sandbox switch, its red line and the extra folders; Linux keeps them.
#[test]
fn windows_and_macos_leave_out_the_sandboxs_parts() {
    let opened = Opened::new(&on(Platform::Linux, screens::empty()), SIZES[0]);
    for platform in [Platform::Windows, Platform::MacOs, Platform::Linux] {
        let kept = platform == Platform::Linux;
        let mut play = on(platform, screens::found());
        play.more.advanced.sandbox_off = true;
        opened.display(&play);
        let names = |opened: &Opened| -> Vec<String> {
            opened.nodes().into_iter().map(|node| node.name).collect()
        };
        let words = opened.words();
        let has = |name: &str| names(&opened).iter().any(|known| known == name);
        assert_eq!(
            (
                has("Sound"),
                has("Controller"),
                has("Microphone"),
                words.iter().any(|word| word == "THE GAME MAY USE"),
                words.iter().any(|word| word == SANDBOX_OFF),
            ),
            (kept, kept, kept, kept, kept),
            "{platform:?} on Play: {words:?}"
        );

        let mut advanced = on(platform, screens::settings(Section::Advanced));
        advanced.more.advanced.sandbox_off = false;
        opened.display(&advanced);
        assert_eq!(
            (
                names(&opened).iter().any(|name| name == "Proton"),
                names(&opened).iter().any(|name| name == "Sandbox"),
            ),
            (kept, kept),
            "{platform:?} on Advanced: {:?}",
            names(&opened)
        );

        opened.display(&on(platform, screens::settings(Section::Folders)));
        assert_eq!(
            (
                opened.words().iter().any(|word| word == "Extra folders"),
                names(&opened).iter().any(|name| name == "Add folder"),
                names(&opened)
                    .iter()
                    .any(|name| name == "Change data folder"),
            ),
            (kept, kept, true),
            "{platform:?} on Folders: {:?}",
            opened.words()
        );

        let mut updates = screens::settings(Section::Updates);
        updates.more.updates.proton = kept.then(|| "9.0".to_owned());
        opened.display(&on(platform, updates));
        assert_eq!(
            names(&opened).iter().any(|name| name == "Proton"),
            kept,
            "{platform:?} on Updates: {:?}",
            names(&opened)
        );
    }
}

/// Elevate stands beside the shader heap's advice while the screen offers it, says so to a
/// screen reader, and reports its press; it waits while the fix runs, and is gone without it.
#[test]
fn elevate_stands_beside_the_advice_it_fixes() {
    let advised = |elevate| Screen {
        stage: Stage::Advised(HEAP_ADVICE.to_owned()),
        elevate,
        ..on(Platform::Windows, screens::found())
    };
    let opened = Opened::new(&advised(Elevate::Offered), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        opened.assert_tidy_in_view(&format!("Elevate at {width}x{height}"));
        let button = opened.control("Elevate");
        assert!(button.enabled);
        let status = opened.text(HEAP_ADVICE);
        assert!(
            button.edges.top >= status.edges.bottom,
            "{width}x{height}: {button:?} under {status:?}"
        );
    }
    opened.events();
    opened
        .headless
        .click(opened.control("Elevate").edges.centre());
    assert_eq!(opened.events(), vec![Event::Elevate]);

    opened.display(&advised(Elevate::Running));
    assert!(!opened.control("Elevate").enabled);
    opened.display(&advised(Elevate::None));
    assert!(opened.controls().iter().all(|node| node.name != "Elevate"));
}

/// While a slot holds no path the line under Play asks for it, and the button of the advice that
/// it stands in for is away with that advice; both are back once the path is there.
#[test]
fn elevate_is_away_with_its_advice_while_a_slot_is_empty() {
    let advised = |elevate, folder, exe| Screen {
        stage: Stage::Advised(HEAP_ADVICE.to_owned()),
        elevate,
        folder,
        exe,
        ..on(Platform::Windows, screens::found())
    };
    let folder = || filled("/mnt/games/my-game", Origin::Chosen);
    let exe = || filled("/mnt/games/my-game/game.exe", Origin::FoundInside);
    let shown = |opened: &Opened| {
        (
            opened.words().iter().any(|text| text == HEAP_ADVICE),
            opened.controls().iter().any(|node| node.name == "Elevate"),
        )
    };
    let whole = advised(Elevate::Offered, folder(), exe());
    let opened = Opened::new(&whole, SIZES[0]);
    for elevate in [Elevate::Offered, Elevate::Running] {
        for (folder, exe) in [
            (Slot::Empty, exe()),
            (folder(), Slot::Empty),
            (Slot::Empty, Slot::Empty),
        ] {
            let what = format!("{elevate:?} with {folder:?} and {exe:?}");
            opened.display(&advised(elevate, folder, exe));
            assert_eq!(shown(&opened), (false, false), "{what}");
        }
        opened.display(&whole);
        assert_eq!(shown(&opened), (true, true));
    }
}

fn pictures() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("window")
        .join("systems");
    fs::create_dir_all(&dir).expect("create the picture directory");
    dir
}

/// Pictures of Windows' and macOS's window at both sizes, of each state of Play, of a long
/// path and of one with letters outside ASCII, and of Folders and Updates; nothing in them is cut,
/// overlaps or leaves the window, and every text stands out from what is behind it.
#[test]
fn pictures_of_the_windows_and_macos_window_hold_their_layout() {
    let dir = pictures();
    let long_folder = r"D:\Spiele\Eine sehr lange Reihe von Ordnern\die immer tiefer geht\bis hier";
    let opened = Opened::new(&on(Platform::Windows, screens::empty()), SIZES[0]);
    for platform in [Platform::Windows, Platform::MacOs] {
        let long = Screen {
            folder: filled(long_folder, Origin::Chosen),
            exe: filled(format!(r"{long_folder}\game.exe"), Origin::FoundInside),
            ..screens::found()
        };
        let accented = Screen {
            folder: filled(r"C:\Jeux\Été\Ünïcödé", Origin::Chosen),
            exe: filled(r"C:\Jeux\Été\Ünïcödé\jeu.exe", Origin::FoundInside),
            ..screens::found()
        };
        let mut updates = screens::settings(Section::Updates);
        updates.more.updates.proton = None;
        let pages = [
            ("folders", screens::settings(Section::Folders)),
            ("updates", updates),
        ];
        let shown: Vec<(&str, Screen)> = states(platform)
            .into_iter()
            .chain([("long-path", long), ("non-ascii-path", accented)])
            .chain(pages)
            .map(|(state, screen)| (state, on(platform, screen)))
            .collect();
        let system = format!("{platform:?}").to_lowercase();
        for (state, screen) in shown {
            opened.display(&screen);
            for (width, height) in SIZES {
                let what = format!("{platform:?} {state} at {width}x{height}");
                opened.headless.resize(width, height);
                opened.headless.point_at((1.0, 1.0));
                opened.clear_focus();
                opened.settle();
                let picture = opened.headless.picture(width, height);
                picture.write(&dir.join(format!("{system}-{state}-{width}x{height}.ppm")));
                // A shortened path elides the start of its field on purpose, as paths.rs pins.
                opened.assert_tidy_in_view_cutting(&what, |text: &DrawnText| {
                    state == "long-path" && text.text.starts_with(r"D:\Spiele")
                });
                let texts = opened.texts();
                for (index, text) in texts.iter().enumerate() {
                    let contrast = lowest_contrast(&opened, &picture, &texts, index);
                    assert!(contrast >= 4.5, "{what}: {contrast:.2} for {text:?}");
                }
            }
        }
    }
}
