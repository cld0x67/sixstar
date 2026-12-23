use std::fs;
use std::path::Path;

use sixstar::ui::{Event, Picture, Reason, Screen, Section};

use crate::common::screens::{self, SIZES};
use crate::common::tree::{Edges, painted, scroll_boxes};
use crate::opened::Opened;

const CONTROLS: [&str; 2] = ["Previous preset", "Next preset"];

fn with_profiles(profiles: &[&str], chosen: usize) -> Screen {
    let profiles = profiles.iter().copied().map(String::from).collect();
    Screen {
        picture: Picture {
            profiles,
            chosen,
            ..screens::empty().picture
        },
        ..screens::found()
    }
}

#[test]
fn arrows_go_round_at_both_ends() {
    let cases = [
        (0, [Event::PickProfile(2), Event::PickProfile(1)]),
        (1, [Event::PickProfile(0), Event::PickProfile(2)]),
        (2, [Event::PickProfile(1), Event::PickProfile(0)]),
        // Left over from a longer list: the last one counts.
        (usize::MAX, [Event::PickProfile(1), Event::PickProfile(0)]),
    ];
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (chosen, events) in cases {
        opened.display(&with_profiles(&["Sharp", "Balanced", "Light"], chosen));
        for arrow in CONTROLS {
            opened.headless.click(opened.control(arrow).edges.centre());
        }
        assert_eq!(opened.events(), events, "from {chosen}");
    }
}

#[test]
fn picture_part_is_left_out_without_a_profile() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    opened.display(&Screen::default());
    let words = opened.words();
    assert!(
        !words
            .iter()
            .any(|text| text == "GRAPHICS" || text == "Chosen by you."),
        "{words:?}"
    );
    opened.assert_tidy("no profile");
}

#[test]
fn single_profile_has_nothing_to_choose() {
    let opened = Opened::new(&with_profiles(&["Balanced"], 0), SIZES[0]);
    opened.text("Balanced");
    for name in CONTROLS.into_iter().chain(["Balanced"]) {
        assert!(
            opened.controls().iter().all(|control| control.name != name),
            "{name}"
        );
    }
}

#[test]
fn own_choice_marks_the_preset() {
    let mut screen = with_profiles(&["Sharp", "Balanced"], 0);
    screen.picture.reason = Reason::ChosenByPerson;
    let opened = Opened::new(&screen, SIZES[0]);
    opened.text("Sharp *");
    assert!(
        !opened
            .words()
            .iter()
            .any(|text| text == "Chosen by you." || text.starts_with("Recommended for your")),
        "{:?}",
        opened.words()
    );
}

#[test]
fn own_choice_marks_the_preset_on_the_graphics_page() {
    let mut screen = screens::settings(Section::Graphics);
    screen.picture.reason = Reason::ChosenByPerson;
    let opened = Opened::new(&screen, SIZES[0]);
    opened.text("Very High *");
    assert!(
        !opened
            .words()
            .iter()
            .any(|text| text == "Chosen by you." || text.starts_with("Recommended for your")),
        "{:?}",
        opened.words()
    );
}

/// F5, W8-a, W1-e: a long preset name is shortened in its middle so its end stays readable, and
/// the whole name shows while the pointer is on it and while the keyboard is in the picker.
#[test]
fn long_names_shorten_in_the_middle_and_read_whole_on_hover_and_focus() {
    let name = "Low memory, lower picture quality";
    let split = name.len() - 12;
    let (head, tail) = name.split_at(split);
    let mut screen = with_profiles(&[name, "Balanced"], 0);
    screen.picture.reason = Reason::PickedFor {
        card: "GeForce RTX 4090 Laptop GPU".into(),
        memory_gb: 16,
    };
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.display(&screen);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let previous = opened.control("Previous preset").edges;
        let next = opened.control("Next preset").edges;
        let first = opened.text(head);
        let last = opened.text(tail);
        assert!(
            first.is_cut,
            "{what}: the name's beginning is not elided: {first:?}"
        );
        assert!(
            !last.is_cut && !last.is_clipped,
            "{what}: the name's end is not whole: {last:?}"
        );
        assert!(
            first.edges.left >= previous.right && last.edges.right <= next.left,
            "{what}: {first:?} and {last:?} between {previous:?} and {next:?}"
        );
        assert!(
            !opened.words().iter().any(|word| word == name),
            "{what}: the whole name shows at rest"
        );
        opened.assert_tidy_in_view_cutting(&format!("{what} long name"), |text| {
            text.text == head || text.text == tail
        });

        // The pointer on the name shows the whole name over the picker.
        opened.headless.point_at(first.edges.centre());
        opened.settle();
        let whole = opened.text(name);
        assert!(
            !whole.is_cut && !whole.is_clipped,
            "{what}: hover: {whole:?}"
        );
        assert!(
            whole.edges.left >= 0.0
                && whole.edges.right <= f32::from(width)
                && whole.edges.bottom <= f32::from(height),
            "{what}: hover leaves the window: {whole:?}"
        );
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        assert!(
            !opened.words().iter().any(|word| word == name),
            "{what}: the whole name stayed after the pointer left"
        );

        // The keyboard on the picker's arrow shows the whole name too.
        opened.clear_focus();
        opened.tab_to("Next preset");
        opened.settle();
        let whole = opened.text(name);
        assert!(
            !whole.is_cut && !whole.is_clipped,
            "{what}: focus: {whole:?}"
        );
        opened.clear_focus();
        opened.settle();
    }
}

/// K2: the whole name box of Play's picker stands under its row, over the dots, so the arrows,
/// their ring and the shortened name stay visible, the box stays inside the column's scroller and
/// the window, and a trailing ` *` never breaks onto a line of its own.
#[test]
fn the_whole_preset_name_box_stands_under_the_picker_row() {
    const LONG: &str = "Evening Pier Nights: Six Settings Tuned By Hand, Saved For Dawn!";
    let whole_name = format!("{LONG}\u{a0}*");
    let screen = Screen {
        picture: Picture {
            profiles: vec![LONG.into(), "Balanced".into()],
            own: vec![true, false],
            chosen: 0,
            reason: Reason::ChosenByPerson,
            computer: Some(
                "Your PC: AMD Radeon RX 7900 XTX, 24 GB VRAM, 64 GB RAM, 24 threads, 1000x680."
                    .into(),
            ),
            ..Picture::default()
        },
        ..screens::found()
    };
    let shown_line = format!("{LONG} *");
    let (head, tail) = shown_line.split_at(shown_line.len() - 12);
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.display(&screen);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let first = opened.text(head);
        let last = opened.text(tail);
        assert!(first.is_cut, "{what}: the name's beginning is not elided");
        assert!(
            !last.is_cut && !last.is_clipped,
            "{what}: the name's end is not whole: {last:?}"
        );
        let previous = opened.control("Previous preset").edges;
        let next = opened.control("Next preset").edges;
        let scroller = scroll_boxes(&opened.window)
            .into_iter()
            .find(|area| area.contains(previous))
            .expect("the preset picker's scroller");
        let check_box = || {
            let whole = opened.text(&whole_name);
            assert!(!whole.is_cut && !whole.is_clipped, "{what}: {whole:?}");
            let box_edges = painted(&opened.window)
                .into_iter()
                .filter(|shape| shape.contains(whole.edges))
                .min_by(|one, other| {
                    let area =
                        |edges: Edges| (edges.right - edges.left) * (edges.bottom - edges.top);
                    area(*one).total_cmp(&area(*other))
                })
                .expect("the box around the whole name");
            // The arrows' ring reaches 5 px past their row (3 px gap and a 2 px border).
            assert!(
                box_edges.top >= previous.bottom + 5.0 && box_edges.top >= next.bottom + 5.0,
                "{what}: the box {box_edges:?} covers the arrows' ring under {previous:?} {next:?}"
            );
            assert!(
                !box_edges.overlaps(previous)
                    && !box_edges.overlaps(next)
                    && !box_edges.overlaps(first.edges)
                    && !box_edges.overlaps(last.edges),
                "{what}: the box {box_edges:?} covers the picker's row"
            );
            assert!(
                box_edges.left >= 0.0
                    && box_edges.top >= 0.0
                    && box_edges.right <= f32::from(width)
                    && box_edges.bottom <= f32::from(height),
                "{what}: the box {box_edges:?} leaves the window"
            );
            assert!(
                scroller.contains(box_edges),
                "{what}: the box {box_edges:?} leaves the scroller {scroller:?}"
            );
        };
        // The keyboard on either arrow shows the box under the row.
        for arrow in ["Previous preset", "Next preset"] {
            opened.clear_focus();
            opened.tab_to(arrow);
            opened.settle();
            assert_eq!(opened.focused().as_deref(), Some(arrow), "{what}");
            check_box();
            if arrow == "Previous preset" {
                opened
                    .headless
                    .picture(width, height)
                    .write(&dir.join(format!("play-picker-long-name-{width}x{height}.ppm")));
            }
        }
        // The pointer on the shortened name shows it under the row too.
        opened.clear_focus();
        opened.headless.point_at(first.edges.centre());
        opened.settle();
        check_box();
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        assert!(
            !opened.words().iter().any(|word| word == &whole_name),
            "{what}: the whole name stayed after the pointer left"
        );
    }
}
