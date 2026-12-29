//! The window of each system: Windows' and macOS's permanent lines, the marks of what nobody
//! played the game on, the sandbox's parts a system without it leaves out, and the Elevate button.
//! Each system's window is drawn wherever the tests run, from the system its screen names.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use i_slint_core::items::AccessibleRole;
use sixstar::ui::{
    BuildCard, BuildRef, BuildSource, Choice, Elevate, Event, Origin, Page, Platform, Screen,
    Section, Slot, SourceKind, Stage, UntestedCard, Which,
};
use slint::platform::Key;

use crate::common::screens::{self, SIZES, filled};
use crate::common::tree::{self, DrawnText};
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
/// Mods stands there on Linux and Windows; macOS has no Mods page.
#[test]
fn the_way_to_saves_stands_on_linux_and_windows_alone() {
    let opened = Opened::new(&on(Platform::Linux, screens::found()), SIZES[0]);
    for (platform, expected) in [
        (
            Platform::Linux,
            ["Play", "Builds", "Mods", "Saves", "Settings"].as_slice(),
        ),
        (
            Platform::Windows,
            &["Play", "Builds", "Mods", "Saves", "Settings"],
        ),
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

/// Every place of the window beside Play that the system has, and on Windows Builds with a build
/// whose install asks first.
fn other_places(platform: Platform) -> Vec<(String, Screen)> {
    let mut builds = screens::found();
    builds.page = Page::Builds;
    if platform == Platform::Windows {
        builds.builds.cards.push(BuildCard {
            id: BuildRef::Id("fast".into()),
            name: "Fast".into(),
            source: BuildSource::Maker,
            ask_first: true,
            ..BuildCard::official(None, false)
        });
        builds.builds.consents.push("fast-consent".into());
    }
    let saves = Screen {
        page: Page::Saves,
        ..screens::found()
    };
    let mods = Screen {
        page: Page::Mods,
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
        .chain((platform == Platform::Windows).then(|| ("Mods".to_owned(), mods)))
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
            if place == "Builds" && platform == Platform::Windows {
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

/// The tip of Unlisted settings names Proton only where a Proton exists: on Windows and macOS it
/// speaks of variables and larp settings alone.
#[test]
fn unlisted_settings_tip_names_proton_only_where_proton_exists() {
    let opened = Opened::new(
        &on(Platform::Linux, screens::settings(Section::Safety)),
        SIZES[0],
    );
    let without_proton = "Allows unlisted variables and larp settings.";
    let with_proton = "Allows unlisted variables and Proton.";
    for (platform, names_proton) in [
        (Platform::Linux, true),
        (Platform::Windows, false),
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

/// Each chooser that picks a file offers its kind first and All files stays beside it; a folder
/// chooser offers no filter, so every folder stays choosable.
#[test]
fn file_choosers_offer_their_kind_first_and_all_files_stays() {
    for (choice, expected) in [
        (Choice::Slot(Which::Exe), Some(("Programs", "exe"))),
        (Choice::ModFile, Some(("Archives", "zip"))),
        (Choice::ReportSave, Some(("Archives", "zip"))),
        (
            Choice::SaveSet {
                name: "sixstar-saves-set-2026.zip".to_owned(),
            },
            Some(("Archives", "zip")),
        ),
        (Choice::SaveArchive, Some(("Archives", "zip"))),
        (Choice::ExportSave, Some(("Settings", "ini"))),
        (Choice::SettingsFile, Some(("Settings", "ini"))),
        (Choice::Slot(Which::Folder), None),
        (Choice::DataFolder, None),
        (Choice::ExtraFolder, None),
        (Choice::ModFolder, None),
        (Choice::SaveFolder, None),
    ] {
        assert_eq!(choice.file_filter(), expected, "{choice:?}");
    }
}

/// MW-17: Windows' dialog for the ".dll or .asi file" tile offers both endings first, "All files"
/// stays beside them, and a folder chooser offers no filter.
#[test]
fn the_mod_file_chooser_offers_dll_and_asi_first_on_windows() {
    let one: Option<(&'static str, &'static [&'static str])> = Some(("Mods", &["dll", "asi"]));
    assert_eq!(Choice::ModFile.file_filters(), one);
    for (choice, expected) in [
        (Choice::Slot(Which::Exe), Some(("Programs", &["exe"][..]))),
        (Choice::ModFolder, None),
        (Choice::SaveFolder, None),
        (Choice::DataFolder, None),
        (Choice::ExportSave, Some(("Settings", &["ini"][..]))),
        (Choice::SaveArchive, Some(("Archives", &["zip"][..]))),
        (
            Choice::SaveSet {
                name: "set.zip".to_owned(),
            },
            Some(("Archives", &["zip"][..])),
        ),
    ] {
        assert_eq!(choice.file_filters(), expected, "{choice:?}");
    }
}

/// On macOS the game cannot start: Play's build card opens nothing, so it is no button and has
/// no arrow; and the Builds page draws no install, try or check control for builds it cannot put
/// there. Linux and Windows have them.
#[test]
fn macos_draws_no_build_control_that_opens_nothing() {
    let opened = Opened::new(&on(Platform::Linux, screens::found()), SIZES[0]);
    let linux_card = opened.control("Build: larp (official)").edges;
    let arrow_in = |opened: &Opened| {
        tree::stroked_paths(&opened.window).into_iter().any(|path| {
            let (x, y) = path.centre();
            x > linux_card.right - 40.0
                && x < linux_card.right
                && y > linux_card.top
                && y < linux_card.bottom
        })
    };
    assert!(arrow_in(&opened), "the arrow of the build card");
    opened.headless.click(linux_card.centre());
    assert_eq!(opened.events(), [Event::OpenBuildSheet]);

    opened.display(&on(Platform::MacOs, screens::found()));
    assert!(
        !opened.control("Build: larp (official)").enabled,
        "macOS: the build card opens nothing, yet can be pressed"
    );
    assert!(
        !arrow_in(&opened),
        "macOS: an arrow on a card that opens nothing"
    );
    let name = opened.text("larp (official)");
    opened.headless.click(name.edges.centre());
    assert_eq!(opened.events(), Vec::<Event>::new());

    // The Builds page: a maker build to install, a gray one to try, and the check glyph.
    let maker = |id: &str, name: &str, gray: bool, reason: &str| BuildCard {
        id: BuildRef::Id(id.to_owned()),
        name: name.to_owned(),
        source: BuildSource::Maker,
        gray,
        reason: reason.to_owned(),
        ask_first: true,
        ..BuildCard::official(None, false)
    };
    let mut screen = screens::found();
    screen.page = Page::Builds;
    screen.builds.cards.push(maker("fast", "Fast", false, ""));
    screen
        .builds
        .cards
        .push(maker("old", "Old", true, "Made for Windows."));
    screen.builds.consents = vec![String::new(), "fast".to_owned(), "old".to_owned()];
    let names = |opened: &Opened| -> Vec<String> {
        opened
            .controls()
            .into_iter()
            .map(|node| node.name)
            .collect()
    };
    opened.display(&on(Platform::Windows, screen.clone()));
    for name in ["Install Fast", "Try Old anyway", "Check for updates"] {
        assert!(
            names(&opened).iter().any(|known| known == name),
            "Windows: no {name}: {:?}",
            names(&opened)
        );
    }
    opened.display(&on(Platform::MacOs, screen));
    for name in ["Install Fast", "Try Old anyway", "Check for updates"] {
        assert!(
            names(&opened).iter().all(|known| known != name),
            "macOS: {name}: {:?}",
            names(&opened)
        );
    }
}

/// On macOS the Graphics page's presets and settings files work, because presets are a list of
/// values and need no game: the three controls are enabled and report their events.
#[test]
fn macos_graphics_presets_and_settings_files_work() {
    let opened = Opened::new(
        &on(Platform::MacOs, screens::settings(Section::Graphics)),
        SIZES[0],
    );
    for (name, event) in [
        ("Save as new preset", Event::OpenSavePreset),
        ("Import settings", Event::Import),
        ("Export settings", Event::Export),
    ] {
        let control = opened.control(name);
        assert!(control.enabled, "macOS: {name} is dimmed");
        opened.headless.click(control.edges.centre());
        assert_eq!(opened.events(), [event], "macOS: {name}");
    }
}

/// The question before unlisted settings names the sandbox and an older Proton only on Linux,
/// which has both; on Windows and macOS it says what it costs there.
#[test]
fn the_unlisted_settings_question_names_only_what_the_system_has() {
    let opened = Opened::new(
        &on(Platform::Linux, screens::settings(Section::Safety)),
        SIZES[0],
    );
    let linux_text = "The game may run badly or not start. With the sandbox off, an older Proton \
                      may download its own runtime, which SixStar doesn't check.";
    let elsewhere_text =
        "The game may run badly or not start. SixStar doesn't check settings it doesn't know.";
    for (platform, expected) in [
        (Platform::Linux, linux_text),
        (Platform::Windows, elsewhere_text),
        (Platform::MacOs, elsewhere_text),
    ] {
        let mut screen = on(platform, screens::settings(Section::Safety));
        screen.more.advanced.lists_off = false;
        opened.display(&screen);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        opened
            .headless
            .click(opened.control("Unlisted settings").edges.centre());
        opened.settle();
        opened.text("Turn on unlisted settings?");
        let expected = expected.split_whitespace().collect::<Vec<_>>().join(" ");
        let words = opened.words();
        let question = words
            .iter()
            .find(|word| word.contains("The game may run badly or not start."))
            .unwrap_or_else(|| panic!("{platform:?}: no question among {words:?}"));
        assert_eq!(
            question.split_whitespace().collect::<Vec<_>>().join(" "),
            expected,
            "{platform:?}"
        );
        opened
            .headless
            .click(opened.control("Keep off").edges.centre());
        opened.settle();
        assert_eq!(opened.events(), Vec::<Event>::new(), "{platform:?}");
    }
}

/// Sources shows only the parts each system downloads, and the repository link row is gone on
/// every system.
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
        assert!(!shown("larp repository"), "{platform:?}: {words:?}");
        assert_eq!(shown("larp (official)"), larp, "{platform:?}: {words:?}");
        assert_eq!(shown("SDL3.dll"), larp, "{platform:?}: {words:?}");
        assert_eq!(shown("d3dcompiler_47.dll"), larp, "{platform:?}: {words:?}");
        let link = opened.controls().iter().any(|node| {
            matches!(
                node.name.as_str(),
                "Use this larp source" | "Use the official larp"
            )
        });
        assert!(!link, "{platform:?}: {:?}", opened.controls());
        let field = opened
            .nodes()
            .iter()
            .any(|node| node.name == "Larp repository link");
        assert!(!field, "{platform:?}: {:?}", opened.nodes());
    }
}
