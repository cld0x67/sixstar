use std::fs;
use std::path::Path;

use sixstar::ui::{Event, Picture, Reason, Screen, Section};
use slint::platform::Key;

use crate::common::screens::{self, SIZES};
use crate::common::tree::{DrawnText, scroll_boxes};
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
    assert!(!words.iter().any(|text| text == "GRAPHICS"), "{words:?}");
    for name in CONTROLS.into_iter().chain(["Graphics settings"]) {
        assert!(
            opened.controls().iter().all(|control| control.name != name),
            "{name}"
        );
    }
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
    screen.picture.own = vec![true, false];
    screen.picture.reason = Reason::ChosenByPerson;
    let opened = Opened::new(&screen, SIZES[0]);
    opened.text("Sharp");
    assert!(opened.has_glyph("Your preset"), "{:?}", opened.nodes());
    assert!(!opened.has_glyph("Recommended"), "{:?}", opened.nodes());
    assert!(
        !opened
            .words()
            .iter()
            .any(|text| text.contains(" *") || text == "Chosen by you."),
        "{:?}",
        opened.words()
    );
}

#[test]
fn own_choice_marks_the_preset_on_the_graphics_page() {
    let mut screen = screens::settings(Section::Graphics);
    screen.picture.own = vec![false, false, false, false, true];
    screen.picture.reason = Reason::ChosenByPerson;
    let opened = Opened::new(&screen, SIZES[0]);
    opened.text("Very High");
    assert!(opened.has_glyph("Your preset"), "{:?}", opened.nodes());
    assert!(
        !opened
            .words()
            .iter()
            .any(|text| text.contains(" *") || text == "Chosen by you."),
        "{:?}",
        opened.words()
    );
}

/// The one line that shows a name of `head` and `tail` cut in its middle: a beginning of the head,
/// dots and all of the tail.
pub(crate) fn shortened(opened: &Opened, head: &str, tail: &str) -> DrawnText {
    let mut texts = opened.texts();
    texts.retain(|text| {
        text.text
            .strip_suffix(tail)
            .and_then(|start| start.strip_suffix('\u{2026}'))
            .is_some_and(|start| !start.is_empty() && head.starts_with(start))
    });
    let [text] = texts
        .try_into()
        .unwrap_or_else(|texts| panic!("not one line for {head}{tail}: {texts:?}"));
    assert!(!text.is_cut && !text.is_clipped, "{text:?}");
    text
}

/// F5, W8-a, W1-e: a long preset name is shortened in its middle so its end stays readable, and
/// the whole name shows in the tip while the pointer is on it. The arrows keep their names and
/// carry no tip of the preset's.
#[test]
fn long_names_shorten_in_the_middle_and_read_whole_on_hover() {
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
        let shown = shortened(&opened, head, tail);
        assert!(
            shown.edges.left >= previous.right && shown.edges.right <= next.left,
            "{what}: {shown:?} between {previous:?} and {next:?}"
        );
        assert!(
            !opened.words().iter().any(|word| word == name),
            "{what}: the whole name shows at rest"
        );
        opened.assert_tidy_in_view(&format!("{what} long name"));

        // The pointer on the name shows the whole name as its tip, inside the window.
        opened.headless.point_at(shown.edges.centre());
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

        // The arrows keep their accessible names and have no tip of the preset's.
        for arrow in CONTROLS {
            let arrow = opened.control(arrow);
            assert_eq!(arrow.description, "", "{what}: {arrow:?}");
        }
        opened.clear_focus();
        opened.tab_to("Next preset");
        opened.settle();
        assert_eq!(opened.focused().as_deref(), Some("Next preset"), "{what}");
        assert_eq!(opened.tip(), None, "{what}: the arrow shows a tip");
        assert!(
            !opened.words().iter().any(|word| word == name),
            "{what}: the whole name shows on the arrow"
        );
        opened.clear_focus();
        opened.settle();
    }
}

/// K2: a long own preset name is shortened in its middle with no trailing mark, and its whole
/// shows in the tip under the name row, inside the window, clear of the picker's controls; Escape
/// closes the tip.
#[test]
fn the_whole_preset_name_box_stands_under_the_picker_row() {
    const LONG: &str = "Evening Pier Nights: Six Settings Tuned By Hand, Saved For Dawn!";
    let screen = Screen {
        picture: Picture {
            profiles: vec![LONG.into(), "Balanced".into()],
            own: vec![true, false],
            chosen: 0,
            reason: Reason::ChosenByPerson,
            ..Picture::default()
        },
        ..screens::found()
    };
    let (head, tail) = LONG.split_at(LONG.len() - 12);
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    let opened = Opened::new(&screen, SIZES[0]);
    // Escape closes it for a person who has not used the keyboard yet as well.
    let shown = shortened(&opened, head, tail);
    opened.headless.point_at(shown.edges.centre());
    opened.settle();
    opened.text(LONG);
    opened.headless.press(Key::Escape);
    opened.settle();
    assert!(
        !opened.words().iter().any(|word| word == LONG),
        "the whole name stayed under the pointer after Escape"
    );
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.display(&screen);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let shown = shortened(&opened, head, tail);
        assert!(
            !opened.words().iter().any(|word| word.contains(" *")),
            "{what}: an old trailing mark"
        );
        let previous = opened.control("Previous preset").edges;
        let next = opened.control("Next preset").edges;
        let scroller = scroll_boxes(&opened.window)
            .into_iter()
            .find(|area| area.contains(previous))
            .expect("the preset picker's scroller");
        let check_tip = || {
            let whole = opened.text(LONG);
            assert!(!whole.is_cut && !whole.is_clipped, "{what}: {whole:?}");
            assert!(
                whole.edges.left >= 0.0
                    && whole.edges.top >= 0.0
                    && whole.edges.right <= f32::from(width)
                    && whole.edges.bottom <= f32::from(height),
                "{what}: the tip {whole:?} leaves the window"
            );
            assert!(
                whole.edges.right - whole.edges.left <= 280.0,
                "{what}: the tip {whole:?} is wider than 280"
            );
            assert!(
                !whole.edges.overlaps(previous)
                    && !whole.edges.overlaps(next)
                    && !whole.edges.overlaps(shown.edges),
                "{what}: the tip {whole:?} covers the picker's row"
            );
            assert!(
                scroller.overlaps(whole.edges) || whole.edges.top >= scroller.bottom,
                "{what}: the tip {whole:?} stands over the scroller {scroller:?}"
            );
        };
        // The arrows keep their names and show no tip of the preset's.
        for arrow in ["Previous preset", "Next preset"] {
            opened.clear_focus();
            opened.tab_to(arrow);
            opened.settle();
            assert_eq!(opened.focused().as_deref(), Some(arrow), "{what}");
            assert_eq!(opened.tip(), None, "{what}: {arrow}");
            assert!(
                !opened.words().iter().any(|word| word == LONG),
                "{what}: the whole name shows on {arrow}"
            );
        }
        // The pointer on the shortened name shows it under the row, and leaving closes it.
        opened.clear_focus();
        opened.headless.point_at(shown.edges.centre());
        opened.settle();
        check_tip();
        opened
            .headless
            .picture(width, height)
            .write(&dir.join(format!("play-picker-long-name-{width}x{height}.ppm")));
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        assert!(
            !opened.words().iter().any(|word| word == LONG),
            "{what}: the whole name stayed after the pointer left"
        );
    }
}
