use std::fs;
use std::path::Path;

use i_slint_core::items::AccessibleRole;
use sixstar::ui::{Progress, Reason, Screen, Section, Stage, Step};
use slint::platform::Key;

use crate::common::screens::{self, SIZES};
use crate::common::tree::{Edges, scroll_boxes};
use crate::finished::switch_box;
use crate::opened::Opened;

#[test]
fn parts_stand_where_the_design_puts_them() {
    let opened = Opened::new(&screens::found(), (1000, 680));
    // The rail of 190, the left column of 438 from 216, the right one of 292 from 684.
    let play = opened.control("Play").edges;
    assert_eq!((play.left, play.right), (216.0, 654.0));
    for aligned in ["Change game folder", "Change game exe"] {
        let field = opened.control(aligned).edges;
        assert_eq!((field.left, field.right), (216.0, 654.0), "{aligned}");
    }
    let tiles: Vec<Edges> = ["Sound", "Controller", "Microphone"]
        .map(|name| opened.control(name).edges)
        .to_vec();
    assert_eq!(tiles[0].left, 684.0);
    assert_eq!(tiles[2].right, 976.0);
    for pair in tiles.windows(2) {
        assert!(pair[0].right < pair[1].left, "{tiles:?}");
    }
    let settings = opened.place("Settings").edges;
    assert_eq!((settings.left, settings.right), (12.0, 176.0));

    // The rail of 148, the left column of 330 from 168, the right one of 224 from 520.
    opened.headless.resize(760, 560);
    let play = opened.control("Play").edges;
    assert_eq!((play.left, play.right), (168.0, 498.0));
    let tiles: Vec<Edges> = ["Sound", "Controller", "Microphone"]
        .map(|name| opened.control(name).edges)
        .to_vec();
    assert_eq!(tiles[0].left, 520.0);
    assert_eq!(tiles[2].right, 744.0);
    let settings = opened.place("Settings").edges;
    assert_eq!((settings.left, settings.right), (10.0, 136.0));
}

#[test]
fn switch_tiles_have_room_around_their_words() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        for name in ["Sound", "Controller", "Microphone"] {
            let tile = opened.control(name).edges;
            let words = opened.text(name).edges;
            let what = format!("{name} at {width}x{height}");
            assert!(
                tile.top + 4.0 <= words.top && words.bottom <= tile.bottom - 4.0,
                "{what}: {words:?} in {tile:?}"
            );
            assert!(
                tile.left + 2.0 <= words.left && words.right <= tile.right - 2.0,
                "{what}: {words:?} in {tile:?}"
            );
            assert!(
                tile.bottom - tile.top >= 48.0,
                "{what}: tile {tile:?} is too short"
            );
            let (tile_middle, words_middle) = (tile.centre().0, words.centre().0);
            assert!(
                (tile_middle - words_middle).abs() <= 1.0,
                "{what}: {words_middle} against the tile's middle {tile_middle}"
            );
        }
    }
}

/// Where the pictures of these checks go.
fn write_picture(opened: &Opened, name: &str, (width, height): (u16, u16)) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    opened
        .headless
        .picture(width, height)
        .write(&dir.join(format!("{name}-{width}x{height}.ppm")));
}

/// The only Proton there is ends where the switches under it end.
#[test]
fn a_single_proton_version_ends_where_the_switches_end() {
    let mut screen = screens::settings(Section::Proton);
    screen.more.proton.builds.truncate(1);
    screen.more.proton.builds[0].name = "GE-Proton11-19".into();
    screen.more.proton.chosen = 0;
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        let version = opened.text("GE-Proton11-19").ink;
        let switch = switch_box(&opened, "HDR");
        assert!(
            (version.right - switch.right).abs() <= 1.0,
            "{width}x{height}: {version:?}, {switch:?}"
        );
        write_picture(&opened, "proton-version", (width, height));
    }
}

/// The ring around the build card is as far below the button as above it: the card under it
/// covers none.
#[test]
fn the_ring_around_build_is_whole() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.clear_focus();
        opened.settle();
        let without = opened.headless.picture(width, height);
        opened.tab_to("Build: larp (official)");
        opened.settle();
        let ring = opened
            .headless
            .picture(width, height)
            .difference(&without)
            .expect("a ring");
        let button = opened.control("Build: larp (official)").edges;
        let reach = [
            button.left - ring.left,
            button.top - ring.top,
            ring.right - button.right,
            ring.bottom - button.bottom,
        ];
        assert!(
            reach
                .iter()
                .all(|side| (side - reach[1]).abs() <= 1.0 && *side >= 2.0),
            "{width}x{height}: {reach:?}"
        );
        write_picture(&opened, "change-ring", (width, height));
    }
}

/// Where the column under a preset has no room for all it says, it ends between two lines.
#[test]
fn the_text_under_a_preset_ends_between_two_lines() {
    let mut plain = screens::full_picture(screens::found());
    plain.picture.short = None;
    plain.picture.frames = None;
    plain.picture.advice.clear();
    let opened = Opened::new(&plain, SIZES[1]);
    let mut ended = 0;
    for (what, screen) in [
        ("the preset", plain),
        ("everything", screens::full_picture(screens::found())),
    ] {
        opened.display(&screen);
        for height in (560..=680).step_by(4) {
            opened.headless.resize(760, height);
            opened.settle();
            let name = opened.text("Very High").edges;
            let page = scroll_boxes(&opened.window)
                .into_iter()
                .find(|page| page.contains(name))
                .expect("the box the preset scrolls in");
            for text in opened.texts() {
                let Edges { top, bottom, .. } = text.edges;
                let inside = page.left <= text.edges.left && text.edges.right <= page.right;
                if !inside || page.bottom <= top || bottom <= page.bottom {
                    continue;
                }
                ended += 1;
                let line = 1.2 * text.size;
                let over = (page.bottom - top) % line;
                assert!(
                    over.min(line - over) <= 0.6,
                    "{what} at 760x{height}: {over} of a line of {:?}",
                    text.text
                );
            }
        }
    }
    assert!(ended > 0, "the column never ended inside a text");
}

/// The page under a preset never ends inside the dots: it shows them whole or not yet.
#[test]
fn the_dots_under_a_preset_are_whole_at_any_height() {
    let mut screen = screens::full_picture(screens::found());
    screen.picture.reason = Reason::ChosenByPerson;
    screen.picture.frames = None;
    screen.picture.advice.clear();
    let opened = Opened::new(&screen, SIZES[1]);
    let mut shown = 0;
    for height in (560..=680).step_by(3) {
        opened.headless.resize(760, height);
        opened.settle();
        let name = opened.text("Very High").edges;
        let page = scroll_boxes(&opened.window)
            .into_iter()
            .find(|page| page.contains(name))
            .expect("the box the preset scrolls in");
        let Some(dot) = opened
            .controls()
            .into_iter()
            .find(|node| node.role == AccessibleRole::RadioButton && node.name == "Very High")
        else {
            continue;
        };
        // The chosen dot is 13 high, at the middle of its control.
        let (_, middle) = dot.edges.centre();
        let (top, bottom) = (middle - 6.5, middle + 6.5);
        assert!(
            page.bottom <= top + 0.1 || bottom <= page.bottom + 0.1,
            "760x{height}: the page ends at {}, inside the dot from {top} to {bottom}",
            page.bottom
        );
        if bottom <= page.bottom + 0.1 {
            shown += 1;
        }
    }
    assert!(shown > 0, "no height showed the dots");
    opened.headless.resize(SIZES[1].0, SIZES[1].1);
    opened.settle();
    write_picture(&opened, "preset-dots", SIZES[1]);
}

/// The keyboard goes from the end of a box that scrolls to the rail and on through what stands
/// beside the box, which stays where it was scrolled to.
#[test]
fn a_page_stands_still_when_the_keyboard_leaves_it() {
    let mut long = screens::settings(Section::Proton);
    long.more.proton.variables = (0..14)
        .map(|index| sixstar::ui::VariableRow {
            name: format!("LARP_GUARD_HOT_{index}"),
            value: "1".into(),
            line: String::new(),
            dimmed: false,
        })
        .collect();
    let opened = Opened::new(&long, SIZES[0]);
    for (width, height) in SIZES {
        for (screen, end, stops) in [
            (&long, "Unlisted settings", ["Play", "Proton", "Logs"]),
            (
                &screens::full_picture(screens::found()),
                "Graphics settings",
                ["Play", "Change game folder", "Build: larp (official)"],
            ),
        ] {
            opened.headless.resize(width, height);
            opened.display(screen);
            opened.clear_focus();
            opened.tab_to(end);
            opened.settle();
            let left = opened.control(end).edges;
            for stop in stops {
                for _ in 0..12 {
                    opened.headless.press(Key::Tab);
                    if opened.focused().as_deref() == Some(stop) {
                        break;
                    }
                }
                assert_eq!(opened.focused().as_deref(), Some(stop));
                opened.settle();
                assert_eq!(
                    opened.control(end).edges,
                    left,
                    "{width}x{height}: {end} with the keyboard on {stop}"
                );
            }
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
        opened.display(&Screen {
            stage: screens::getting_of(vec![Step {
                name: name.clone(),
                progress: Progress::Active {
                    done: 100_000,
                    total: 2_900_000,
                },
            }]),
            ..screens::found()
        });
        for (width, height) in [(760, 560), (760, 600), (1000, 679), (1000, 680)] {
            let what = format!("{width}x{height}");
            opened.headless.resize(width, height);
            opened.settle();
            // The bar and the work line stand over the stars, which rest at the bottom.
            let stars = opened.stars().edges;
            let cancel = opened.control("Cancel").edges;
            assert!(
                cancel.bottom < stars.top,
                "{what}: {cancel:?} beside {stars:?}"
            );
            let bar = opened
                .nodes()
                .into_iter()
                .find(|node| node.role == AccessibleRole::ProgressIndicator)
                .expect("the filling bar")
                .edges;
            assert!(
                bar.left >= 0.0 && bar.right <= f32::from(width) && bar.bottom <= f32::from(height),
                "{what}: the bar at {bar:?}"
            );
            // Only the long step's own name may be elided; nothing else is cut or runs into a
            // control.
            opened.assert_tidy_in_view_cutting(&what, |text| text.text == name);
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
