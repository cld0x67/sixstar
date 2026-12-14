use std::fs;
use std::path::Path;

use sixstar::ui::{Access, Origin, Progress, Reason, Screen, Slot, Stage, Step};

use crate::common::screens::{self, SIZES, filled};
use crate::opened::Opened;

const SWITCHES: [&str; 9] = [
    "THE GAME MAY USE",
    "Sound",
    "The game can play sound.",
    "Controller",
    "The game can use a controller.",
    "Network",
    "The game can't go online.",
    "Microphone",
    "The game can't hear you.",
];
const PROFILE: [&str; 3] = [
    "PICTURE",
    "Balanced",
    "Picked for your Radeon RX 7900 XTX, 24\u{a0}GB.",
];
const FOOTER: [&str; 2] = ["LOGS", "MORE SETTINGS"];
const FOUND_SLOTS: [&str; 9] = [
    "SIXSTAR",
    "Game folder",
    "/mnt/games/my-game",
    "Chosen by you.",
    "CHANGE",
    "Game exe",
    "/mnt/games/my-game-exe/game.exe",
    "Found beside your game folder.",
    "CHANGE",
];
const STUCK_SLOTS: [&str; 8] = [
    "SIXSTAR",
    "Game folder",
    "/mnt/games/my-game",
    "Chosen by you.",
    "CHANGE",
    "Game exe",
    "No exe found in or beside this folder.\nChoose the exe yourself.",
    "CHOOSE EXE",
];
const EMPTY_SLOTS: [&str; 7] = [
    "SIXSTAR",
    "Game folder",
    "The folder with the game's files.",
    "CHOOSE FOLDER",
    "Game exe",
    "The file that starts the game.",
    "CHOOSE EXE",
];
const GETTING: [&str; 9] = [
    "GETTING READY",
    "CANCEL",
    "Launcher 1.3.0",
    "Done",
    "Proton 9.0",
    "1.2 of 2.9 GB",
    "Proton runtime",
    "Controller support",
    "Shader compiler",
];
const CRASH: [&str; 8] = [
    "00:14:02 boot   game.exe ready",
    "00:14:03 bind   sound, controller",
    "00:14:05 view   1280x720",
    "00:14:26 game   scene loaded",
    "00:14:41 game   stopped, exit 1",
    "00:14:41 save   log kept",
    "COPY REPORT",
    "OPEN FULL LOG",
];
const CHOOSE_ONE: &str = "Choose your game folder or the exe. The other one is found for you.";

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
        ("found", &FOUND_SLOTS, ["Play", "Ready to play."], &[]),
        (
            "getting",
            &FOUND_SLOTS,
            ["Play", "Getting Proton 9.0. 1.2 of 2.9 GB."],
            &GETTING,
        ),
        (
            "stuck",
            &STUCK_SLOTS,
            ["Play", "Choose the game exe to play."],
            &[],
        ),
        (
            "crash",
            &FOUND_SLOTS,
            ["Play again", "The game stopped by itself."],
            &CRASH,
        ),
        (
            "running",
            &FOUND_SLOTS,
            ["Stop", "The game is running."],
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
        // The small window has room for the panel only under Play.
        let expected = [
            [slots, &play, &SWITCHES, &PROFILE, panel, &FOOTER].concat(),
            [slots, &play, panel, &SWITCHES, &PROFILE, &FOOTER].concat(),
        ];
        for ((width, height), expected) in SIZES.into_iter().zip(expected) {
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
        ("exe", screens::stuck(), "Choose the game exe to play."),
        (
            "folder",
            Screen {
                folder: Slot::NotFound,
                exe: exe.clone(),
                ..screens::empty()
            },
            "Choose the game folder to play.",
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
                stage: Stage::Advised(
                    "The game runs faster on Linux 6.14 or newer. Install your system's updates \
                     to get it."
                        .into(),
                ),
                exe: exe.clone(),
                ..screens::empty()
            },
            "Choose the game folder to play.",
        ),
        (
            "the folder before the check",
            Screen {
                stage: Stage::Checking,
                exe,
                ..screens::empty()
            },
            "Choose the game folder to play.",
        ),
        (
            "the folder after a crash",
            Screen {
                folder: Slot::Empty,
                ..screens::crash()
            },
            "Choose the game folder to play.",
        ),
        (
            "the exe after a crash",
            Screen {
                exe: Slot::NotFound,
                ..screens::crash()
            },
            "Choose the game exe to play.",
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
        Stage::Getting(progress.iter().map(step).collect())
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
        let status = &opened.words()[FOUND_SLOTS.len() + 1];
        assert_eq!(status, "Getting ready.", "{stage:?}");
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
    screen.stage = Stage::Getting(vec![Step {
        name: "Pro\nton".into(),
        progress: Progress::Active { done: 0, total: 0 },
    }]);
    opened.display(&screen);
    for shown in [
        "Low\u{fffd}memory",
        "Picked for your Radeon\u{fffd}RX, 8\u{a0}GB.",
        "Getting Pro\u{fffd}ton.",
        "Pro\u{fffd}ton",
    ] {
        opened.text(shown);
    }
}

#[test]
fn slots_say_how_each_path_was_found() {
    let path = "/mnt/games/my-game";
    let cases = [
        (
            filled(path, Origin::Chosen),
            ["Chosen by you.", "Chosen by you."],
        ),
        (
            filled(path, Origin::FoundInside),
            ["Found in your exe's folder.", "Found in your game folder."],
        ),
        (
            filled(path, Origin::FoundBeside),
            [
                "Found beside your exe's folder.",
                "Found beside your game folder.",
            ],
        ),
        (
            filled(path, Origin::FoundAbove),
            [
                "Found above your exe's folder.",
                "Found next to your game folder.",
            ],
        ),
        (
            Slot::NotFound,
            [
                "No game folder near this exe.\nChoose the folder yourself.",
                "No exe found in or beside this folder.\nChoose the exe yourself.",
            ],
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
fn switches_say_what_they_let_the_game_do() {
    let opened = Opened::new(
        &Screen {
            allowed: [Access::Network, Access::Microphone].into(),
            ..Screen::default()
        },
        SIZES[0],
    );
    let lines = opened.controls().into_iter().filter_map(|node| {
        let checked = node.checked?;
        Some((node.name, checked, node.description))
    });
    let expected = [
        ("Sound", false, "The game can't play sound."),
        ("Controller", false, "The game can't use a controller."),
        ("Network", true, "The game can go online."),
        ("Microphone", true, "The game can hear you."),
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
        Stage::Getting(steps.collect())
    };
    let log = |count: usize| Stage::Crashed((1..=count).map(|n| format!("Line {n}")).collect());
    let cases: [(&str, Stage, &[&str]); 9] = [
        ("no step", Stage::Getting(vec![]), &[]),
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
        (
            "six lines",
            log(6),
            &["Line 1", "Line 2", "Line 3", "Line 4", "Line 5", "Line 6"],
        ),
        (
            "seven lines",
            log(7),
            &["Line 2", "Line 3", "Line 4", "Line 5", "Line 6", "Line 7"],
        ),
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
    for ((width, height), box_right) in SIZES.into_iter().zip([956.0, 380.0]) {
        opened.headless.resize(width, height);
        let (long, short) = (opened.text(&long).edges, opened.text(short).edges);
        assert_eq!((long.left, long.right), (short.left, box_right - 12.0));
        assert_eq!(long.bottom, short.top);
    }
}

#[test]
fn download_sizes_stay_short_and_never_look_finished_early() {
    let cases = [
        ((0, 2_900_000_000), "Getting Proton. 0.0 of 2.9 GB."),
        (
            (2_899_999_999, 2_900_000_000),
            "Getting Proton. 2.8 of 2.9 GB.",
        ),
        (
            (999_999_999, 1_000_000_000),
            "Getting Proton. 0.9 of 1.0 GB.",
        ),
        ((999_999_998, 999_999_999), "Getting Proton. 0.9 of 1.0 GB."),
        ((3_900_000, 40_000_000), "Getting Proton. 3 of 40 MB."),
        ((1_250_000, 9_990_000), "Getting Proton. 1.2 of 10.0 MB."),
        // A total just over a printed step never reads as reached while bytes are left.
        ((10_000_000, 10_900_000), "Getting Proton. 10 of 11 MB."),
        (
            (1_000_000_000, 1_050_000_000),
            "Getting Proton. 1.0 of 1.1 GB.",
        ),
        ((900_000, 999_000), "Getting Proton. 0.9 of 1.0 MB."),
        ((10_900_000, 10_900_000), "Getting Proton. 11 of 11 MB."),
        ((998_000_000, 999_000_000), "Getting Proton. 998 of 999 MB."),
        ((9_999_999, 10_000_000), "Getting Proton. 9 of 10 MB."),
        // A server that sends more than it announced.
        (
            (5_000_000_000, 2_900_000_000),
            "Getting Proton. 2.9 of 2.9 GB.",
        ),
        ((5, 0), "Getting Proton."),
        (
            (u64::MAX, u64::MAX),
            "Getting Proton. 18446744073.8 of 18446744073.8 GB.",
        ),
    ];
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for ((done, total), status) in cases {
        let step = Step {
            name: "Proton".into(),
            progress: Progress::Active { done, total },
        };
        opened.display(&Screen {
            stage: Stage::Getting(vec![step]),
            ..screens::found()
        });
        assert!(
            opened.words().iter().any(|text| text == status),
            "{done} of {total}: {:?}",
            opened.words()
        );
    }
}
