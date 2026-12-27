//! The window of each system: Windows' and macOS's permanent lines, the marks of what nobody
//! played the game on, the sandbox's parts a system without it leaves out, and the Elevate button.
//! Each system's window is drawn wherever the tests run, from the system its screen names.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use i_slint_core::items::AccessibleRole;
use sixstar::ui::{
    BuildCard, BuildRef, BuildSource, Elevate, Event, Origin, Page, Platform, Screen, Section,
    Slot, SourceKind, Stage, UntestedCard,
};
use slint::platform::Key;

use crate::common::screens::{self, SIZES, filled};
use crate::common::tree::DrawnText;
use crate::look::lowest_contrast;
use crate::opened::Opened;

const NO_SANDBOX_WINDOWS: &str =
    "No sandbox on Windows: the game can read and change all your files.";
const NO_SANDBOX_MACOS: &str = "No sandbox on macOS: the game can read and change all your files.";
const UNTESTED_WINDOWS: &str = "Untested on Windows.";
const UNTESTED_MACOS: &str = "Untested on macOS.";
const UNTESTED_CARD: &str = "Untested card";
const SANDBOX_OFF: &str = "Sandbox off: the game can read and change all your files.";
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

/// `line` stands whole in the window, alone or with another one in the same box, at a contrast of
/// 4.5 to 1 at least against what lies behind it, and a screen reader reads it.
fn assert_permanent(opened: &Opened, line: &str, what: &str, (width, height): (u16, u16)) {
    opened.headless.point_at((1.0, 1.0));
    let picture = opened.headless.picture(width, height);
    let texts = opened.texts();
    let index = texts
        .iter()
        .position(|text| text.text.contains(line))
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
    // A mark with a glyph is one picture to it, which has the words as its name.
    assert!(
        opened.has_glyph(line)
            || opened
                .nodes()
                .iter()
                .any(|node| node.role == AccessibleRole::Text && node.name.contains(line)),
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

/// On Windows a saved choice the list no longer offers shows as an unlisted card that cannot be
/// chosen, and picking the official one recovers Play; no maker is asked there, and on macOS no
/// build can be picked.
#[test]
fn only_windows_can_recover_an_unsupported_choice_by_picking_the_official_build() {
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
    let official = "larp (official)";
    assert!(opened.control(official).enabled);
    // No maker is asked there.
    let can_press = |name: &str| opened.controls().iter().any(|node| node.name == name);
    assert!(!can_press("Check for updates"));
    assert!(!can_press("Old"));
    opened
        .headless
        .click(opened.control(official).edges.centre());
    assert_eq!(opened.events(), [Event::ChooseBuild(BuildRef::Official)]);
    screen.platform = Platform::MacOs;
    opened.display(&screen);
    assert!(!can_press(official));
    assert_eq!(opened.events(), []);
}

/// Every place of the window beside Play that the system has, and Builds with a build whose install
/// asks first.
fn other_places(platform: Platform) -> Vec<(String, Screen)> {
    let mut builds = screens::found();
    builds.page = Page::Builds;
    builds.builds.cards.push(BuildCard {
        id: BuildRef::Id("fast".into()),
        name: "Fast".into(),
        source: BuildSource::Maker,
        ask_first: true,
        ..BuildCard::official(None, false)
    });
    builds.builds.consents.push("fast-consent".into());
    let saves = Screen {
        page: Page::Saves,
        ..screens::found()
    };
    let settings = [
        Section::Graphics,
        Section::Folders,
        Section::Updates,
        Section::Launcher,
    ]
    .map(|section| (format!("{section:?}"), screens::settings(section)));
    [("Builds".to_owned(), builds)]
        .into_iter()
        .chain((platform == Platform::Windows).then(|| ("Saves".to_owned(), saves)))
        .chain(settings)
        .chain([("Logs".to_owned(), screens::logs(SystemTime::now()))])
        .map(|(place, screen)| (place, on(platform, screen)))
        .collect()
}

/// Windows and macOS say in every state, on every place, over a question and at both sizes that
/// the game runs there without a sandbox (with the system's name), and that nobody played it there.
#[test]
fn windows_and_macos_say_permanently_that_the_game_runs_without_a_sandbox() {
    let opened = Opened::new(&on(Platform::Windows, screens::empty()), SIZES[0]);
    for (platform, line, untested) in [
        (Platform::Windows, NO_SANDBOX_WINDOWS, UNTESTED_WINDOWS),
        (Platform::MacOs, NO_SANDBOX_MACOS, UNTESTED_MACOS),
    ] {
        let assert_both = |shown: &str| {
            for size in SIZES {
                let what = format!("{platform:?} {shown} at {}x{}", size.0, size.1);
                assert_permanent(&opened, line, &what, size);
                assert_permanent(&opened, untested, &what, size);
            }
        };
        for (state, screen) in states(platform) {
            opened.display(&screen);
            assert_both(state);
        }
        for (place, screen) in other_places(platform) {
            opened.display(&screen);
            assert_both(&place);
            if place == "Builds" {
                opened.invoke("Install Fast");
                opened.control("Don't install");
                assert_both("with a question");
                opened.headless.press(Key::Escape);
            }
        }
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
                !words.iter().any(|word| word.contains("No sandbox on")
                    || word.contains("without a sandbox")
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

/// Windows and macOS leave out the sandbox's switches, the Proton tab, the Safety group's sandbox
/// switch, its red line and the extra folders; Linux keeps them.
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
                words.iter().any(|word| word == SANDBOX_OFF),
            ),
            (kept, kept, kept, kept),
            "{platform:?} on Play: {words:?}"
        );

        let mut safety = on(platform, screens::settings(Section::Safety));
        safety.more.advanced.sandbox_off = false;
        opened.display(&safety);
        assert_eq!(
            (
                names(&opened).iter().any(|name| name == "Proton"),
                names(&opened).iter().any(|name| name == "Sandbox"),
            ),
            (kept, kept),
            "{platform:?} on Safety: {:?}",
            names(&opened)
        );

        opened.display(&on(platform, screens::settings(Section::Folders)));
        assert_eq!(
            (
                opened
                    .words()
                    .iter()
                    .any(|word| word == "/mnt/games/screenshots"),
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

/// The Fix button stands beside the shader heap's advice while the screen offers it, says so to a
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
        opened.assert_tidy_in_view(&format!("Fix at {width}x{height}"));
        let button = opened.control("Fix");
        assert!(button.enabled);
        let status = opened.text(HEAP_ADVICE);
        assert!(
            button.edges.top >= status.edges.bottom,
            "{width}x{height}: {button:?} under {status:?}"
        );
    }
    opened.events();
    opened.headless.click(opened.control("Fix").edges.centre());
    assert_eq!(opened.events(), vec![Event::Elevate]);

    opened.display(&advised(Elevate::Running));
    assert!(!opened.control("Fix").enabled);
    opened.display(&advised(Elevate::None));
    assert!(opened.controls().iter().all(|node| node.name != "Fix"));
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
            opened.controls().iter().any(|node| node.name == "Fix"),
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

/// The tip of Unlisted settings names Proton only where a Proton exists: on macOS it speaks of
/// variables and larp settings alone.
#[test]
fn unlisted_settings_tip_names_proton_only_where_proton_exists() {
    let opened = Opened::new(
        &on(Platform::Linux, screens::settings(Section::Safety)),
        SIZES[0],
    );
    let without_proton = "Allows variables and larp settings that SixStar doesn't know.";
    let with_proton = "Allows variables, larp settings and Proton versions that SixStar doesn't \
                       know.";
    for (platform, names_proton) in [
        (Platform::Linux, true),
        (Platform::Windows, true),
        (Platform::MacOs, false),
    ] {
        let mut screen = on(platform, screens::settings(Section::Safety));
        screen.more.advanced.lists_off = false;
        opened.display(&screen);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        opened.tab_to("Unlisted settings");
        opened.settle();
        let words = opened.words();
        assert_eq!(
            words.iter().any(|word| word.contains(with_proton)),
            names_proton,
            "{platform:?}: {words:?}"
        );
        assert_eq!(
            words.iter().any(|word| word.contains(without_proton)),
            !names_proton,
            "{platform:?}: {words:?}"
        );
    }
}

/// Each system lists only the parts of the signed list it downloads.
#[test]
fn each_system_lists_only_the_parts_it_downloads() {
    assert_eq!(
        SourceKind::for_platform(Platform::Linux),
        [
            SourceKind::Larp,
            SourceKind::Proton,
            SourceKind::Umu,
            SourceKind::Runtime,
            SourceKind::Sdl3,
            SourceKind::D3dCompiler,
            SourceKind::Hosts,
        ]
    );
    assert_eq!(
        SourceKind::for_platform(Platform::Windows),
        [
            SourceKind::Larp,
            SourceKind::Sdl3,
            SourceKind::D3dCompiler,
            SourceKind::Hosts,
        ]
    );
    assert_eq!(
        SourceKind::for_platform(Platform::MacOs),
        [SourceKind::Hosts]
    );
}

/// Sources shows only the parts each system downloads, and only where larp is downloaded does
/// the larp repository stand there.
#[test]
fn sources_show_only_the_parts_each_system_downloads() {
    // Tall enough for every part of Linux, the longest list, to stand in view.
    let opened = Opened::new(&on(Platform::Linux, screens::found()), (1000, 1800));
    for (platform, larp) in [
        (Platform::Linux, true),
        (Platform::Windows, true),
        (Platform::MacOs, false),
    ] {
        let mut screen = on(platform, screens::settings(Section::Sources));
        screen.more.sources = screens::sources_sample();
        screen
            .more
            .sources
            .rows
            .retain(|row| SourceKind::for_platform(platform).contains(&row.kind));
        opened.display(&screen);
        let words = opened.words();
        let shown = |word: &str| words.iter().any(|text| text == word);
        assert!(shown("Update hosts"), "{platform:?}: {words:?}");
        assert_eq!(shown("larp repository"), larp, "{platform:?}: {words:?}");
        assert_eq!(shown("larp (official)"), larp, "{platform:?}: {words:?}");
        assert_eq!(shown("SDL3.dll"), larp, "{platform:?}: {words:?}");
        assert_eq!(shown("d3dcompiler_47.dll"), larp, "{platform:?}: {words:?}");
        let link = opened
            .controls()
            .iter()
            .any(|node| node.name == "Use this larp source");
        assert_eq!(link, larp, "{platform:?}: {:?}", opened.controls());
    }
}
