use std::fs;
use std::path::Path;

use i_slint_core::items::AccessibleRole;
use sixstar::ui::{Access, Origin, Progress, Reason, Screen, Slot, Stage, Step, Which};

use crate::common::screens::{self, SIZES, filled};
use crate::opened::Opened;

/// The rail's words and the page's title, before anything of Play's own. The launcher's version
/// stands between the word mark and the places.
const RAIL: [&str; 6] = ["SIXSTAR", "Play", "Builds", "Mods", "Saves", "Settings"];
const TITLE: &str = "PLAY";
/// The builds at the top of the right column: larp's official release alone, before its version
/// is known.
const BUILD: [&str; 3] = ["BUILD", "CHANGE", "larp (official)"];
const SWITCHES: [&str; 5] = [
    "THE GAME MAY USE",
    "Sound",
    "Controller",
    "Microphone",
    "Don't allow the game to access your microphone.",
];
const PROFILE: [&str; 5] = [
    "GRAPHICS",
    "Balanced",
    "Recommended for your Radeon RX 7900 XTX, 24\u{a0}GB.",
    "NOT BUILT",
    "OPEN GRAPHICS",
];
const FOUND_SLOTS: [&str; 7] = [
    "Game folder",
    "/mnt/games/my-game",
    "CHANGE",
    "Game exe",
    "/mnt/games/my-game-exe/game.exe",
    "Auto-detected.",
    "CHANGE",
];
const STUCK_SLOTS: [&str; 6] = [
    "Game folder",
    "/mnt/games/my-game",
    "CHANGE",
    "Game exe",
    "No exe found.",
    "CHOOSE EXE",
];
const EMPTY_SLOTS: [&str; 6] = [
    "Game folder",
    "The folder with game files (~208GB).",
    "CHOOSE FOLDER",
    "Game exe",
    "The game executable (game_scarlett_master.exe).",
    "CHOOSE EXE",
];
const GETTING: [&str; 9] = [
    "GETTING READY",
    "CANCEL",
    "Launcher 1.3.0",
    "Done",
    "Proton 9.0",
    "41%",
    "Proton runtime",
    "Controller support",
    "Shader compiler",
];
/// The panel after a crash: the log's last three lines, and the two buttons whose part of the
/// program is still to come.
const CRASH: [&str; 9] = [
    "THE GAME STOPPED",
    "OPEN FULL LOG",
    "00:14:26 game   scene loaded",
    "00:14:41 game   stopped, exit 1",
    "00:14:41 save   log kept",
    "APPLY FIX AND START",
    "NOT BUILT",
    "NOT BUILT",
    "COPY REPORT",
];
const CHOOSE_ONE: &str = "Choose the game folder or exe. The other is auto-detected.";

/// The words before Play's own: the rail with the launcher's version, and the title.
fn head() -> Vec<String> {
    let version = format!("Launcher {}", env!("CARGO_PKG_VERSION"));
    let [mark, places @ ..] = RAIL;
    [mark, version.as_str()]
        .into_iter()
        .chain(places)
        .chain([TITLE])
        .map(String::from)
        .collect()
}

/// A state's name and its words: the slots, Play with its status, and the panel.
type StateWords = (
    &'static str,
    &'static [&'static str],
    [&'static str; 2],
    &'static [&'static str],
);

#[test]
fn every_state_says_its_words_in_reading_order() {
    let states: [StateWords; 6] = [
        ("empty", &EMPTY_SLOTS, ["Play", CHOOSE_ONE], &[]),
        ("found", &FOUND_SLOTS, ["Play", "Ready to play!"], &[]),
        (
            "getting",
            &FOUND_SLOTS,
            ["Play", "Getting Proton 9.0: 41%."],
            &GETTING,
        ),
        ("stuck", &STUCK_SLOTS, ["Play", "Choose the game exe."], &[]),
        (
            "crash",
            &FOUND_SLOTS,
            ["Play again", "The game crashed."],
            &CRASH,
        ),
        (
            "running",
            &FOUND_SLOTS,
            ["Stop", "The game is running!"],
            &[],
        ),
    ];
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("main-screen");
    fs::create_dir_all(&dir).expect("create the picture directory");

    let opened = Opened::new(&Screen::default(), SIZES[0]);
    for ((state, screen), (expected_state, slots, play, panel)) in
        screens::all().into_iter().zip(states)
    {
        assert_eq!(state, expected_state);
        opened.display(&screen);
        // The rail, then the left column with the panel under Play, then the right column, at
        // every size.
        let page = [slots, &play, panel, &BUILD, &SWITCHES, &PROFILE].concat();
        let expected: Vec<String> = head()
            .into_iter()
            .chain(page.into_iter().map(String::from))
            .collect();
        for (width, height) in SIZES {
            let picture = opened.headless.picture(width, height);
            picture.write(&dir.join(format!("{state}-{width}x{height}.ppm")));
            assert_eq!(opened.words(), expected, "{state} at {width}x{height}");
        }
    }
}

#[test]
fn status_names_the_one_missing_thing() {
    let exe = filled("/mnt/games/my-game-exe/game.exe", Origin::Chosen);
    let blocked = Stage::Blocked("Install bubblewrap to play.".into());
    let cases = [
        ("both", screens::empty(), CHOOSE_ONE),
        ("exe", screens::stuck(), "Choose the game exe."),
        (
            "folder",
            Screen {
                folder: Slot::NotFound,
                exe: exe.clone(),
                ..screens::empty()
            },
            "Choose the game folder.",
        ),
        (
            "something else",
            Screen {
                stage: blocked.clone(),
                ..screens::found()
            },
            "Install bubblewrap to play.",
        ),
        (
            "something else before the folder",
            Screen {
                stage: blocked.clone(),
                exe: exe.clone(),
                ..screens::empty()
            },
            "Install bubblewrap to play.",
        ),
        (
            "something else before both",
            Screen {
                stage: blocked,
                ..screens::empty()
            },
            "Install bubblewrap to play.",
        ),
        (
            "the folder before advice",
            Screen {
                stage: Stage::Advised("The game runs faster on Linux 6.14 or newer.".into()),
                exe: exe.clone(),
                ..screens::empty()
            },
            "Choose the game folder.",
        ),
        (
            "the folder before the check",
            Screen {
                stage: Stage::Checking,
                exe,
                ..screens::empty()
            },
            "Choose the game folder.",
        ),
        (
            "the folder after a crash",
            Screen {
                folder: Slot::Empty,
                ..screens::crash()
            },
            "Choose the game folder.",
        ),
        (
            "the exe after a crash",
            Screen {
                exe: Slot::NotFound,
                ..screens::crash()
            },
            "Choose the game exe.",
        ),
    ];
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (missing, screen, sentence) in cases {
        opened.display(&screen);
        let play = if matches!(screen.stage, Stage::Crashed(_)) {
            "Play again"
        } else {
            "Play"
        };
        assert!(!opened.control(play).enabled, "{missing}");
        assert!(
            opened.words().iter().any(|text| text == sentence),
            "{missing}: {:?}",
            opened.words()
        );
        // What stops the game stands in the error colour; the slots still ask for their files.
        let colour = if matches!(screen.stage, Stage::Blocked(_)) {
            [0xFE, 0xC4, 0xD7]
        } else {
            [0xE1, 0xDE, 0xE0]
        };
        assert_eq!(opened.text(sentence).color, colour, "{missing}");
        for (slot, choose) in [
            (&screen.folder, "CHOOSE FOLDER"),
            (&screen.exe, "CHOOSE EXE"),
        ] {
            if slot.path().is_none() {
                assert!(
                    opened.words().iter().any(|text| text == choose),
                    "{missing}: {choose}"
                );
            }
        }
    }
}

#[test]
fn download_between_two_steps_says_getting_ready() {
    let steps = |progress: &[Progress]| {
        let step = |&progress: &Progress| Step {
            name: "Proton".into(),
            progress,
        };
        screens::getting_of(progress.iter().map(step).collect())
    };
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for stage in [
        steps(&[]),
        steps(&[Progress::Waiting]),
        steps(&[Progress::Done, Progress::Waiting]),
        steps(&[Progress::Done]),
    ] {
        opened.display(&Screen {
            stage: stage.clone(),
            ..screens::found()
        });
        // After the rail and the title, the slots and Play's own word.
        let status = &opened.words()[head().len() + FOUND_SLOTS.len() + 1];
        assert_eq!(status, "Getting everything ready...", "{stage:?}");
    }
}

#[test]
fn text_from_outside_stays_on_one_line() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    // A Windows program ends its lines with a carriage return and lines them up with tabs.
    opened.display(&Screen {
        stage: Stage::Crashed(vec!["boot\tready \r".into(), "odd\x1Bline".into()]),
        ..screens::found()
    });
    opened.text("boot    ready");
    opened.text("odd\u{fffd}line");

    let mut screen = screens::found();
    screen.picture.profiles = vec!["Low\nmemory".into()];
    screen.picture.reason = Reason::PickedFor {
        card: "Radeon\nRX".into(),
        memory_gb: 8,
    };
    screen.stage = screens::getting_of(vec![Step {
        name: "Pro\nton".into(),
        progress: Progress::Active { done: 0, total: 0 },
    }]);
    opened.display(&screen);
    for shown in [
        "Low\u{fffd}memory",
        "Recommended for your Radeon\u{fffd}RX, 8\u{a0}GB.",
        "Getting Pro\u{fffd}ton.",
        "Pro\u{fffd}ton",
    ] {
        opened.text(shown);
    }
}

#[test]
fn slots_say_how_each_path_was_found() {
    let path = "/mnt/games/my-game";
    let cases: [(Slot, &[&str]); 5] = [
        (filled(path, Origin::Chosen), &[]),
        (
            filled(path, Origin::FoundInside),
            &["Auto-detected.", "Auto-detected."],
        ),
        (
            filled(path, Origin::FoundBeside),
            &["Auto-detected.", "Auto-detected."],
        ),
        (
            filled(path, Origin::FoundAbove),
            &["Auto-detected.", "Auto-detected."],
        ),
        (
            Slot::NotFound,
            &["No game folder detected.", "No exe found."],
        ),
    ];
    let opened = Opened::new(&Screen::default(), (760, 560));
    for (slot, notes) in cases {
        opened.display(&Screen {
            folder: slot.clone(),
            exe: slot.clone(),
            ..Screen::default()
        });
        let said: Vec<String> = opened.words();
        let said: Vec<&String> = said
            .iter()
            .filter(|text| notes.contains(&text.as_str()))
            .collect();
        assert_eq!(said, notes, "{slot:?}");
        opened.assert_tidy(&format!("{slot:?}"));
    }
}

#[test]
fn a_slow_search_names_what_the_chosen_slot_looks_for() {
    let opened = Opened::new(&Screen::default(), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        for (which, note, slot) in [
            (
                Which::Folder,
                "Searching for the exe.",
                Slot::Searching {
                    path: "/mnt/games/my-game".into(),
                    slow: true,
                },
            ),
            (
                Which::Exe,
                "Searching for the game folder.",
                Slot::Searching {
                    path: "/mnt/games/my-game/game.exe".into(),
                    slow: true,
                },
            ),
        ] {
            let (folder, exe) = match which {
                Which::Folder => (slot, Slot::Empty),
                Which::Exe => (Slot::Empty, slot),
            };
            opened.display(&Screen {
                folder,
                exe,
                ..Screen::default()
            });
            opened.text(note);
            assert!(
                !opened
                    .words()
                    .iter()
                    .any(|text| text.starts_with("Searching for") && text != note),
                "{width}x{height}: {which:?}: {:?}",
                opened.words()
            );
            opened.assert_tidy(&format!("{which:?} at {width}x{height}"));
        }
    }
}

#[test]
fn switches_say_what_they_let_the_game_do() {
    // The game gets no network in this version: the window has no switch for it.
    let opened = Opened::new(
        &Screen {
            allowed: [Access::Network, Access::Microphone].into(),
            ..Screen::default()
        },
        SIZES[0],
    );
    // The build cards are radio buttons; only the switches say what the game may use.
    let lines = opened.controls().into_iter().filter_map(|node| {
        if node.role != AccessibleRole::Switch {
            return None;
        }
        let checked = node.checked?;
        Some((node.name, checked, node.description))
    });
    let expected = [
        ("Sound", false, ""),
        ("Controller", false, ""),
        (
            "Microphone",
            true,
            "Allow the game to access your microphone.",
        ),
    ];
    assert_eq!(
        lines.collect::<Vec<_>>(),
        expected.map(|(name, on, line)| (name.to_owned(), on, line.to_owned()))
    );
}

#[test]
fn steps_and_log_lines_past_the_room_make_place_for_the_newest() {
    let step = |number: usize, progress| Step {
        name: format!("Step {number}"),
        progress,
    };
    let reached = |active: usize, count: usize| {
        let progress = |number: usize| match number.cmp(&active) {
            std::cmp::Ordering::Less => Progress::Done,
            std::cmp::Ordering::Equal => Progress::Active {
                done: 3_000_000,
                total: 40_000_000,
            },
            std::cmp::Ordering::Greater => Progress::Waiting,
        };
        let steps = (1..=count).map(|number| step(number, progress(number)));
        screens::getting_of(steps.collect())
    };
    let log = |count: usize| Stage::Crashed((1..=count).map(|n| format!("Line {n}")).collect());
    // The panel under Play has room for five steps, and for three lines of a log.
    let cases: [(&str, Stage, &[&str]); 9] = [
        ("no step", screens::getting_of(vec![]), &[]),
        ("one step", reached(1, 1), &["Step 1"]),
        (
            "the first of seven",
            reached(1, 7),
            &["Step 1", "Step 2", "Step 3", "Step 4", "Step 5"],
        ),
        (
            "the fifth of seven",
            reached(5, 7),
            &["Step 2", "Step 3", "Step 4", "Step 5", "Step 6"],
        ),
        (
            "the last of seven",
            reached(7, 7),
            &["Step 3", "Step 4", "Step 5", "Step 6", "Step 7"],
        ),
        ("no line", log(0), &[]),
        ("one line", log(1), &["Line 1"]),
        ("three lines", log(3), &["Line 1", "Line 2", "Line 3"]),
        ("four lines", log(4), &["Line 2", "Line 3", "Line 4"]),
    ];
    let opened = Opened::new(&screens::found(), (760, 560));
    for (what, stage, expected) in cases {
        opened.display(&Screen {
            stage,
            ..screens::found()
        });
        let mut words = opened.words();
        words.retain(|text| text.starts_with("Step ") || text.starts_with("Line "));
        assert_eq!(words, expected, "{what}");
        opened.assert_tidy(what);
    }
}

#[test]
fn long_log_line_stays_on_its_row_in_the_box() {
    let short = "00:14:41 save   log kept";
    let long = " 0123456789".repeat(40);
    let opened = Opened::new(&screens::found(), SIZES[0]);
    opened.display(&Screen {
        stage: Stage::Crashed(vec![long.clone(), short.into()]),
        ..screens::found()
    });
    // The box ends a pad short of the left column's right edge, at 654 and at 498; its lines
    // end 10 short of it.
    for ((width, height), box_right) in SIZES.into_iter().zip([644.0, 490.0]) {
        opened.headless.resize(width, height);
        let (long, short) = (opened.text(&long).edges, opened.text(short).edges);
        assert_eq!((long.left, long.right), (short.left, box_right - 10.0));
        assert_eq!(long.bottom, short.top);
    }
}

#[test]
fn download_progress_counts_in_percent_and_never_looks_finished_early() {
    let cases = [
        ((1_200_000_000, 2_900_000_000), Some("41%")),
        ((0, 2_900_000_000), Some("0%")),
        ((2_899_999_999, 2_900_000_000), Some("99%")),
        ((999_999_999, 1_000_000_000), Some("99%")),
        ((3_900_000, 40_000_000), Some("9%")),
        ((1_250_000, 9_990_000), Some("12%")),
        ((2_900_000_000, 2_900_000_000), Some("100%")),
        // A server that sends more than it announced.
        ((5_000_000_000, 2_900_000_000), Some("100%")),
        ((u64::MAX - 1, u64::MAX), Some("99%")),
        ((u64::MAX, u64::MAX), Some("100%")),
        // A total nobody knows.
        ((5, 0), None),
    ];
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for ((done, total), percent) in cases {
        let step = Step {
            name: "Proton 9.0".into(),
            progress: Progress::Active { done, total },
        };
        opened.display(&Screen {
            stage: screens::getting_of(vec![step]),
            ..screens::found()
        });
        let words = opened.words();
        let status = percent.map_or_else(
            || "Getting Proton 9.0.".to_owned(),
            |percent| format!("Getting Proton 9.0: {percent}."),
        );
        // A row without an amount is followed by the right column's first word.
        let row = words.iter().position(|text| text == "Proton 9.0");
        assert_eq!(
            (
                words.get(head().len() + FOUND_SLOTS.len() + 1),
                row.and_then(|row| words.get(row + 1))
            ),
            (Some(&status), Some(&percent.unwrap_or("BUILD").to_owned())),
            "{done} of {total}: {words:?}"
        );
    }
}

/// The sentence of a Flatpak sandbox stands under the disabled Play in the error colour, fits at
/// both sizes, and a screen reader reads it there.
#[test]
fn a_flatpak_sandbox_is_named_beside_play_for_eyes_and_screen_readers() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for sentence in [FLATPAK_STEAM, FLATPAK] {
        let screen = Screen {
            stage: Stage::Blocked(sentence.into()),
            ..screens::found()
        };
        opened.display(&screen);
        for (width, height) in SIZES {
            opened.headless.resize(width, height);
            assert_eq!(
                opened.text(sentence).color,
                [0xFE, 0xC4, 0xD7],
                "{width}x{height}"
            );
            opened.assert_tidy(&format!("{sentence} at {width}x{height}"));
        }
        let nodes = opened.nodes();
        assert!(
            nodes.iter().any(|node| {
                node.role == i_slint_core::items::AccessibleRole::Text && node.name == sentence
            }),
            "{nodes:?}"
        );
        assert!(!opened.control("Play").enabled);
    }
}

const FLATPAK_STEAM: &str = "SixStar runs inside Flatpak Steam's sandbox, where it can't build its \
                             own: start SixStar outside Flatpak.";
const FLATPAK: &str = "SixStar runs inside a Flatpak sandbox, where it can't build its own: start \
                       SixStar outside Flatpak.";
