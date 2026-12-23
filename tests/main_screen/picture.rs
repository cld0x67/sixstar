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

#[test]
fn long_names_shrink_into_their_room_and_are_cut_with_an_ellipsis() {
    let name = "Low memory, lower picture quality";
    let mut screen = with_profiles(&[name, "Balanced"], 0);
    screen.picture.reason = Reason::PickedFor {
        card: "GeForce RTX 4090 Laptop GPU".into(),
        memory_gb: 16,
    };
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        let drawn = opened.text(name);
        let previous = opened.control("Previous preset").edges;
        let next = opened.control("Next preset").edges;
        assert!(
            drawn.edges.left >= previous.right && drawn.edges.right <= next.left,
            "{width}x{height}: {drawn:?} between {previous:?} and {next:?}"
        );
        opened.assert_tidy_in_view_cutting(&format!("{width}x{height}"), |text| text.text == name);
    }
}
