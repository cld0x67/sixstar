//! The words that remain visible on Play, the slots and the crash panel: what is missing, how a
//! path was found, what the switches let the game do, which steps and log lines show, and the
//! errors that stand beside Play.

use i_slint_core::items::AccessibleRole;
use sixstar::ui::{
    Access, Origin, Progress, Reason, Recommended, Screen, Slot, Stage, Step, Which,
};

use crate::common::screens::{self, SIZES, filled};
use crate::opened::Opened;

const CHOOSE_ONE: &str = "Choose the game folder or exe. The other is auto-detected.";

#[test]
fn status_names_the_one_missing_thing() {
    let exe = filled("/mnt/games/my-game-exe/game.exe", Origin::Chosen);
    let blocked = Stage::Blocked("Install bubblewrap to play.".into());
    let cases = vec![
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
        assert!(!opened.control("Play").enabled, "{missing}");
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
            (&screen.folder, "Choose game folder"),
            (&screen.exe, "Choose game exe"),
        ] {
            if slot.path().is_none() {
                assert!(opened.control(choose).enabled, "{missing}: {choose}");
            }
        }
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
    screen.picture.chosen = 0;
    screen.picture.reason = Reason::PickedFor {
        card: "Radeon\nRX".into(),
        memory_gb: 8,
    };
    screen.picture.recommended = Some(Recommended {
        profile: 0,
        card: "Radeon\nRX".into(),
        memory_gb: 8,
    });
    screen.stage = screens::getting_of(vec![Step {
        name: "Pro\nton".into(),
        progress: Progress::Active { done: 0, total: 0 },
    }]);
    opened.display(&screen);
    opened.text("Low\u{fffd}memory");
    opened.text("Pro\u{fffd}ton");
    let nodes = opened.nodes();
    assert!(
        nodes
            .iter()
            .any(|node| node.description == "Recommended for your Radeon\u{fffd}RX, 8\u{a0}GB."),
        "{nodes:?}"
    );
}

type SlotNotes = (
    Slot,
    Option<&'static str>,
    Option<(&'static str, &'static str)>,
);

#[test]
fn slots_say_how_each_path_was_found() {
    let path = "/mnt/games/my-game";
    let cases: [SlotNotes; 5] = [
        (filled(path, Origin::Chosen), Some("Found"), None),
        (
            filled(path, Origin::FoundInside),
            Some("Found automatically."),
            None,
        ),
        (
            filled(path, Origin::FoundBeside),
            Some("Found automatically."),
            None,
        ),
        (
            filled(path, Origin::FoundAbove),
            Some("Found automatically."),
            None,
        ),
        (
            Slot::NotFound,
            None,
            Some(("No game folder found.", "No game exe found.")),
        ),
    ];
    let opened = Opened::new(&Screen::default(), (760, 560));
    for (slot, found, notes) in cases {
        opened.display(&Screen {
            folder: slot.clone(),
            exe: slot.clone(),
            ..Screen::default()
        });
        let names: Vec<String> = opened
            .nodes()
            .into_iter()
            .filter(|node| {
                node.role == AccessibleRole::Image
                    && (node.name == "Found" || node.name == "Found automatically.")
            })
            .map(|node| node.name)
            .collect();
        match found {
            Some(name) => assert_eq!(names, [name, name], "{slot:?}"),
            None => assert!(names.is_empty(), "{slot:?}: {names:?}"),
        }
        if let Some((folder, exe)) = notes {
            let words = opened.words();
            for note in [folder, exe] {
                assert!(
                    words.iter().any(|text| text == note),
                    "{slot:?}: no {note}: {words:?}"
                );
            }
        }
        opened.assert_tidy(&format!("{slot:?}"));
    }
}

#[test]
fn a_slow_search_names_what_the_chosen_slot_looks_for() {
    let opened = Opened::new(&Screen::default(), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        for (which, slot) in [
            (
                Which::Folder,
                Slot::Searching {
                    path: "/mnt/games/my-game".into(),
                    slow: true,
                },
            ),
            (
                Which::Exe,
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
            let searching: Vec<_> = opened
                .nodes()
                .into_iter()
                .filter(|node| node.role == AccessibleRole::Image && node.name == "Searching")
                .collect();
            assert_eq!(searching.len(), 1, "{width}x{height}: {which:?}");
            let field = opened
                .controls()
                .into_iter()
                .find(|control| control.edges.contains(searching[0].edges))
                .unwrap_or_else(|| panic!("{width}x{height}: {which:?}: spinner outside a field"));
            assert!(
                field.name.starts_with("Change") || field.name.starts_with("Choose"),
                "{width}x{height}: {which:?}: spinner in {}",
                field.name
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
    let lines = opened.controls().into_iter().filter_map(|node| {
        if node.role != AccessibleRole::Switch {
            return None;
        }
        let checked = node.checked?;
        Some((node.name, checked, node.description))
    });
    let expected = [
        ("Sound", false, "The game stays silent."),
        ("Controller", false, "The game sees no controllers."),
        ("Microphone", true, "The game can hear your microphone."),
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
    let reached = |active: usize, count: usize| -> Vec<Step> {
        let progress = |number: usize| match number.cmp(&active) {
            std::cmp::Ordering::Less => Progress::Done,
            std::cmp::Ordering::Equal => Progress::Active {
                done: 3_000_000,
                total: 40_000_000,
            },
            std::cmp::Ordering::Greater => Progress::Waiting,
        };
        (1..=count)
            .map(|number| step(number, progress(number)))
            .collect()
    };
    let opened = Opened::new(&screens::found(), (760, 560));
    // Every step of the work stands as a segment, whichever is under way.
    for (what, active, count) in [
        ("no step", 0, 0),
        ("one step", 1, 1),
        ("the first of seven", 1, 7),
        ("the fifth of seven", 5, 7),
        ("the last of seven", 7, 7),
    ] {
        let steps: Vec<Step> = if count == 0 {
            vec![]
        } else {
            reached(active, count)
        };
        let expected: Vec<String> = (1..=count).map(|number| format!("Step {number}")).collect();
        opened.display(&Screen {
            stage: screens::getting_of(steps),
            ..screens::found()
        });
        let names: Vec<String> = opened
            .nodes()
            .into_iter()
            // The line under the segments names the one under way once more.
            .filter(|node| node.role == AccessibleRole::Image && node.name.starts_with("Step "))
            .map(|node| node.name)
            .collect();
        assert_eq!(names, expected, "{what}");
        opened.assert_tidy(what);
    }
    // The crash panel keeps the last three lines of the log.
    let log = |count: usize| Stage::Crashed((1..=count).map(|n| format!("Line {n}")).collect());
    for (what, count, expected) in [
        ("no line", 0, &[][..]),
        ("one line", 1, &["Line 1"][..]),
        ("three lines", 3, &["Line 1", "Line 2", "Line 3"][..]),
        ("four lines", 4, &["Line 2", "Line 3", "Line 4"][..]),
    ] {
        opened.display(&Screen {
            stage: log(count),
            ..screens::found()
        });
        let mut words = opened.words();
        words.retain(|text| text.starts_with("Line "));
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
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (share, percent) in [(412_u16, "41%"), (0, "0%"), (999, "99%"), (1000, "100%")] {
        let stage = Stage::Getting(sixstar::ui::Getting {
            share,
            left: None,
            // Without a step nobody knows how much there is, and the bar only moves.
            steps: vec![Step {
                name: "larp v1.3.1".into(),
                progress: Progress::Unpacking,
            }],
        });
        opened.display(&Screen {
            stage,
            ..screens::found()
        });
        let words = opened.words();
        assert!(
            words.iter().any(|word| word == percent),
            "{share}: no {percent} in {words:?}"
        );
        if share < 1000 {
            assert!(
                !words.iter().any(|word| word == "100%"),
                "{share}: looks finished early: {words:?}"
            );
        }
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

const FLATPAK_STEAM: &str = "To play, open SixStar outside Flatpak Steam’s sandbox.";
const FLATPAK: &str = "To play, open SixStar outside the Flatpak sandbox.";
