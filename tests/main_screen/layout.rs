use sixstar::ui::{Progress, Screen, Stage, Step};

use crate::common::screens::{self, SIZES};
use crate::common::tree::Edges;
use crate::opened::Opened;

#[test]
fn parts_stand_where_the_design_puts_them() {
    let opened = Opened::new(&screens::found(), (1000, 680));
    let edges = |left, top, right, bottom| Edges {
        left,
        top,
        right,
        bottom,
    };
    assert_eq!(
        opened.control("Play").edges,
        edges(46.0, 321.0, 526.0, 399.0)
    );
    assert_eq!(opened.text("Ready to play.").edges.top, 414.0);
    for right_aligned in ["Change game folder", "Change game exe"] {
        assert_eq!(opened.control(right_aligned).edges.right, 526.0);
    }
    for name in ["Sound", "Controller", "Network", "Microphone"] {
        let row = opened.control(name).edges;
        assert_eq!((row.left, row.right), (588.0, 956.0), "{name}");
    }
    let footer = opened.control("More settings").edges;
    assert_eq!((footer.right, footer.bottom), (956.0, 656.0));

    opened.headless.resize(760, 560);
    assert_eq!(
        opened.control("Play").edges,
        edges(28.0, 237.0, 380.0, 295.0)
    );
    let sound = opened.control("Sound").edges;
    assert_eq!((sound.left, sound.right), (408.0, 732.0));
    assert_eq!(opened.control("More settings").edges.right, 732.0);
}

#[test]
fn switch_rows_have_room_around_their_words() {
    let rows = [
        ("Sound", "The game can play sound."),
        ("Controller", "The game can use a controller."),
        ("Network", "The game can't go online."),
        ("Microphone", "The game can't hear you."),
    ];
    let opened = Opened::new(&screens::crash(), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        for (name, line) in rows {
            let row = opened.control(name).edges;
            let above = opened.text(name).edges.top - row.top;
            let below = row.bottom - opened.text(line).edges.bottom;
            assert!(row.bottom - row.top >= 52.0, "{width}x{height}: {name}");
            assert!(above >= 8.0, "{width}x{height}: {above} above {name}");
            assert!(below >= 8.0, "{width}x{height}: {below} below {name}");
        }
    }
}

#[test]
fn nothing_is_cut_or_runs_into_another_at_any_size() {
    let opened = Opened::new(&Screen::default(), SIZES[0]);
    for (state, screen) in screens::all() {
        opened.display(&screen);
        opened.headless.resize(1000, 680);
        let mut expected = opened.words();
        expected.sort();
        for width in [760, 880, 881, 1000, 1120, 1121, 2560] {
            for height in [560, 600, 601, 620, 640, 679, 680, 780, 781, 1440] {
                opened.headless.resize(width, height);
                let what = format!("{state} at {width}x{height}");
                let mut words = opened.words();
                words.sort();
                assert_eq!(words, expected, "{what}");
                opened.assert_tidy(&what);
            }
        }
    }
}

#[test]
fn large_window_keeps_the_page_together_in_its_middle() {
    let opened = Opened::new(&screens::found(), (2560, 1440));
    let play = opened.control("Play").edges;
    let footer = opened.control("More settings").edges;
    assert_eq!(play.left, (2560.0 - 1120.0) / 2.0 + 46.0);
    assert_eq!(footer.right, 2560.0 - (2560.0 - 1120.0) / 2.0 - 44.0);
    assert_eq!(footer.bottom, 1440.0 - (1440.0 - 780.0) / 2.0 - 24.0);
}

#[test]
fn long_sentence_for_something_missing_wraps() {
    let sentence = "The sandbox cannot start on this system. Install bubblewrap with your \
                    system's package manager, then start the launcher again.";
    let opened = Opened::new(&screens::found(), SIZES[0]);
    opened.display(&Screen {
        stage: Stage::Blocked(sentence.into()),
        ..screens::found()
    });
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.text(sentence);
        opened.assert_tidy(&format!("{width}x{height}"));
    }
}

#[test]
fn long_step_name_leaves_the_panel_where_it_can_be_used() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for name in ["D".repeat(300), "Proton runtime ".repeat(20)] {
        let status = format!("Getting {name}. 0.1 of 2.9 MB.");
        opened.display(&Screen {
            stage: Stage::Getting(vec![Step {
                name,
                progress: Progress::Active {
                    done: 100_000,
                    total: 2_900_000,
                },
            }]),
            ..screens::found()
        });
        for (width, height) in [(760, 560), (760, 600), (1000, 679), (1000, 680)] {
            opened.headless.resize(width, height);
            let footer = opened.control("Logs").edges;
            let cancel = opened.control("Cancel").edges;
            assert!(
                cancel.bottom < footer.top,
                "{width}x{height}: {cancel:?} beside {footer:?}"
            );
            let heading = opened.text("GETTING READY").edges;
            let status = opened.text(&status).edges;
            assert!(!status.overlaps(heading), "{width}x{height}: {status:?}");
            assert!(status.bottom < f32::from(height), "{width}x{height}");
        }
    }
}

#[test]
fn layout_is_the_same_at_every_display_scale() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (state, screen) in screens::all() {
        opened.display(&screen);
        for (width, height) in SIZES {
            opened.headless.set_scale(1.0);
            opened.headless.resize(width, height);
            let unscaled = opened.texts();
            for (scale, (width, height)) in [
                (1.25, (width / 4 * 5, height / 4 * 5)),
                (1.5, (width / 2 * 3, height / 2 * 3)),
                (2.0, (width * 2, height * 2)),
            ] {
                opened.headless.set_scale(scale);
                opened.headless.resize(width, height);
                let what = format!("{state} at {width}x{height}, scale {scale}");
                opened.assert_tidy(&what);
                let scaled = opened.texts();
                assert_eq!(scaled.len(), unscaled.len(), "{what}");
                for (scaled, unscaled) in scaled.iter().zip(&unscaled) {
                    assert_eq!(scaled.text, unscaled.text, "{what}");
                    assert!(
                        scaled.edges.is_near(unscaled.edges),
                        "{what}: {scaled:?}, unscaled {unscaled:?}"
                    );
                }
            }
        }
    }
}
