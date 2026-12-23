use sixstar::ui::{Event, Picture, Reason, Screen, Section};

use crate::common::screens::{self, SIZES};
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
