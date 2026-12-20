use i_slint_core::items::AccessibleRole;
use sixstar::ui::{Access, BuildRef, Event, Screen, Slot, Stage};
use slint::platform::Key;

use crate::common::screens::{self, SIZES};
use crate::common::tree::{Edges, Node};
use crate::opened::Opened;

/// The rail's rows, top to bottom, with what each asks for.
pub(crate) const RAIL: [(&str, Event); 5] = [
    ("Play", Event::Back),
    ("Builds", Event::OpenBuilds),
    ("Mods", Event::OpenMods),
    ("Saves", Event::OpenSaves),
    ("Settings", Event::OpenSettings),
];
const RIGHT_COLUMN: [(&str, Event); 10] = [
    ("Change build", Event::OpenBuildSheet),
    ("larp (official)", Event::ChooseBuild(BuildRef::Official)),
    ("Sound", Event::Allow(Access::Sound, false)),
    ("Controller", Event::Allow(Access::Controller, false)),
    ("Microphone", Event::Allow(Access::Microphone, true)),
    ("Previous picture setting", Event::PickProfile(0)),
    ("Next picture setting", Event::PickProfile(2)),
    ("Sharp", Event::PickProfile(0)),
    ("Balanced", Event::PickProfile(1)),
    ("Light", Event::PickProfile(2)),
];

/// Where a stop of the keyboard stands: in the rail or on the page beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Rail,
    Page,
}

/// A row of the rail or a control of the page, with what it asks for.
type Stop = (Part, &'static str, Event);

/// A state's name, its screen and what can be used in it.
type StateControls = (&'static str, Screen, Vec<Stop>);

/// Everything that can be used in each state, in reading order, with what it asks for: the rail,
/// then Play's left column with the panel under it, then its right column.
fn controls_of_states() -> [StateControls; 6] {
    let choose_folder = ("Choose folder", Event::ChooseFolder);
    let choose_exe = ("Choose exe", Event::ChooseExe);
    let change_folder = ("Change game folder", Event::ChooseFolder);
    let change_exe = ("Change game exe", Event::ChooseExe);
    let cancel = ("Cancel", Event::CancelGetting);
    let full_log = ("Open full log", Event::OpenFullLog);
    let copy = ("Copy report", Event::CopyReport);
    let order = |left: &[(&'static str, Event)], panel: &[(&'static str, Event)]| {
        let rail = RAIL
            .iter()
            .cloned()
            .map(|(name, event)| (Part::Rail, name, event));
        let page = [left, panel, &RIGHT_COLUMN]
            .concat()
            .into_iter()
            .map(|(name, event)| (Part::Page, name, event));
        rail.chain(page).collect::<Vec<Stop>>()
    };
    [
        (
            "empty",
            screens::empty(),
            order(&[choose_folder, choose_exe.clone()], &[]),
        ),
        (
            "found",
            screens::found(),
            order(
                &[
                    change_folder.clone(),
                    change_exe.clone(),
                    ("Play", Event::Play),
                ],
                &[],
            ),
        ),
        (
            "getting",
            screens::getting(),
            order(&[change_folder.clone(), change_exe.clone()], &[cancel]),
        ),
        (
            "stuck",
            screens::stuck(),
            order(&[change_folder.clone(), choose_exe], &[]),
        ),
        (
            "crash",
            screens::crash(),
            order(
                &[
                    change_folder.clone(),
                    change_exe.clone(),
                    ("Play again", Event::Play),
                ],
                &[full_log, copy],
            ),
        ),
        (
            "running",
            screens::running(),
            order(&[change_folder, change_exe, ("Stop", Event::Stop)], &[]),
        ),
    ]
}

/// The row of the rail or the control of the page of this name.
fn node(opened: &Opened, part: Part, name: &str) -> Node {
    match part {
        Part::Rail => opened.place(name),
        Part::Page => opened.control(name),
    }
}

#[test]
fn click_on_each_control_reports_its_event() {
    let opened = Opened::new(&screens::empty(), SIZES[0]);
    for (state, screen, controls) in controls_of_states() {
        opened.display(&screen);
        for (part, name, event) in controls {
            let edges = node(&opened, part, name).edges;
            opened.headless.click(edges.centre());
            assert_eq!(opened.events(), [event], "{state}: {name}");
        }
    }
}

#[test]
fn tab_walks_the_controls_and_space_or_enter_presses_them() {
    let opened = Opened::new(&screens::empty(), SIZES[0]);
    for (state, screen, controls) in controls_of_states() {
        opened.display(&screen);
        for (part, name, event) in controls {
            opened.headless.press(Key::Tab);
            let on = opened.focused_node().expect("the keyboard on something");
            assert_eq!(
                (on.name.as_str(), on.is_place()),
                (name, part == Part::Rail),
                "{state}"
            );
            opened.headless.press(Key::Space);
            assert_eq!(
                opened.events(),
                std::slice::from_ref(&event),
                "{state}: Space on {name}"
            );
            opened.headless.press(Key::Return);
            assert_eq!(opened.events(), [event], "{state}: Enter on {name}");
        }
        // Past the last control the walk starts over at the first one.
        opened.headless.press(Key::Tab);
        assert!(opened.focus_is_in_rail(), "{state}: not back in the rail");
        opened.headless.press(Key::Backtab);
        assert_eq!(opened.focused().as_deref(), Some("Light"), "{state}");
    }
}

#[test]
fn tab_reaches_the_panel_right_after_play_where_it_stands_under_it() {
    let opened = Opened::new(&screens::crash(), (760, 560));
    let mut reached = vec![opened.tab_past_rail().expect("a control")];
    for _ in 0..5 {
        opened.headless.press(Key::Tab);
        reached.push(opened.focused().expect("a control"));
    }
    assert_eq!(
        reached,
        [
            "Change game folder",
            "Change game exe",
            "Play again",
            "Open full log",
            "Copy report",
            "Change build",
        ]
    );
}

#[test]
fn held_key_presses_once() {
    let opened = Opened::new(&screens::empty(), SIZES[0]);
    opened.headless.press(Key::Tab);
    opened.headless.repeat(Key::Space);
    opened.headless.repeat(Key::Return);
    assert_eq!(opened.events(), []);
}

#[test]
fn disabled_play_reports_nothing() {
    let blocked = Screen {
        stage: Stage::Blocked("Install bubblewrap to play.".into()),
        ..screens::found()
    };
    let crashed_without_folder = Screen {
        folder: Slot::Empty,
        ..screens::crash()
    };
    let cases = [
        ("empty", screens::empty(), "Play"),
        ("stuck", screens::stuck(), "Play"),
        ("getting", screens::getting(), "Play"),
        ("blocked", blocked, "Play"),
        (
            "crash without a folder",
            crashed_without_folder,
            "Play again",
        ),
    ];
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (state, screen, name) in cases {
        // The keyboard stood on Play when it got disabled.
        opened.display(&screens::found());
        opened.tab_to("Play");
        opened.display(&screen);
        opened.headless.press(Key::Space);
        opened.headless.press(Key::Return);

        let play = opened.control(name);
        assert!(!play.enabled, "{state}");
        opened.headless.click(play.edges.centre());
        opened.invoke(name);
        assert_eq!(opened.events(), [], "{state}");
    }
}

#[test]
fn screen_reader_presses_the_controls() {
    let opened = Opened::new(&screens::crash(), SIZES[0]);
    let [.., (_, screen, controls), _] = controls_of_states();
    opened.display(&screen);
    for (part, name, event) in controls {
        match part {
            Part::Rail => opened.invoke_place(name),
            Part::Page => opened.invoke(name),
        }
        assert_eq!(opened.events(), [event], "{name}");
    }
}

#[test]
fn ring_goes_around_the_control_the_keyboard_is_on() {
    const WHITE: [u8; 3] = [0xF9; 3];

    let opened = Opened::new(&screens::empty(), SIZES[0]);
    for (state, screen, controls) in controls_of_states() {
        opened.display(&screen);
        opened.headless.click((5.0, 5.0));
        opened.clear_focus();
        let without = opened.headless.picture(1000, 680);
        for (part, name, _) in controls {
            opened.headless.press(Key::Tab);
            let with = opened.headless.picture(1000, 680);
            let edges = node(&opened, part, name).edges;
            let drawn = with
                .difference(&without)
                .unwrap_or_else(|| panic!("{state}: no ring at {name}"));
            let room = Edges {
                left: edges.left - 6.0,
                top: edges.top - 6.0,
                right: edges.right + 6.0,
                bottom: edges.bottom + 6.0,
            };
            assert!(room.contains(drawn), "{state}: {name}: {drawn:?}");
            let (middle, _) = drawn.centre();
            assert_eq!(
                with.pixel(middle as usize, drawn.top as usize),
                WHITE,
                "{state}: {name}"
            );
        }
    }
}

#[test]
fn click_shows_no_ring_and_tab_goes_on_from_there() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    let play = opened.control("Play").edges.centre();
    opened.headless.point_at(play);
    opened.settle();
    let before = opened.headless.picture(1000, 680);
    opened.headless.click(play);
    assert_eq!(
        opened.headless.picture(1000, 680).difference(&before),
        None,
        "a ring nobody asked for"
    );
    opened.headless.press(Key::Tab);
    assert_eq!(opened.focused().as_deref(), Some("Change build"));
}

#[test]
fn keyboard_stays_on_a_control_when_the_next_screen_is_shown() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    opened.tab_to("Microphone");
    opened.headless.press(Key::Space);
    assert_eq!(opened.events(), [Event::Allow(Access::Microphone, true)]);
    let mut next = screens::found();
    next.allowed.insert(Access::Microphone);
    opened.display(&next);
    assert_eq!(opened.focused().as_deref(), Some("Microphone"));
    opened.headless.press(Key::Space);
    assert_eq!(opened.events(), [Event::Allow(Access::Microphone, false)]);
}

#[test]
fn screen_reader_finds_role_name_and_state_of_every_control() {
    use AccessibleRole::{Button, RadioButton, Switch};

    let opened = Opened::new(&screens::crash(), SIZES[0]);
    let told = |node: Node| (node.role, node.name, node.checked, node.enabled);
    // The two that wait for a later part of the program stand in their place and are off; Copy
    // report is told on and nothing takes it up yet.
    let expected = [
        (Button, "Change game folder", None, true),
        (Button, "Change game exe", None, true),
        (Button, "Play again", None, true),
        (Button, "Open full log", None, true),
        (Button, "Apply fix and start", None, false),
        (Button, "Copy report", None, true),
        (Button, "Change build", None, true),
        (RadioButton, "larp (official)", Some(true), true),
        (Switch, "Sound", Some(true), true),
        (Switch, "Controller", Some(true), true),
        (Switch, "Microphone", Some(false), true),
        (Button, "Previous picture setting", None, true),
        (Button, "Next picture setting", None, true),
        (RadioButton, "Sharp", Some(false), true),
        (RadioButton, "Balanced", Some(true), true),
        (RadioButton, "Light", Some(false), true),
        (Button, "Open graphics", None, false),
    ];
    assert_eq!(
        opened.controls().into_iter().map(told).collect::<Vec<_>>(),
        expected.map(|(role, name, checked, enabled)| (role, name.to_owned(), checked, enabled))
    );
}

#[test]
fn screen_reader_hears_how_far_the_download_is() {
    let opened = Opened::new(&screens::getting(), SIZES[0]);
    let nodes = opened.nodes();
    let told = |role, name: &str| {
        let node = nodes
            .iter()
            .find(|node| node.role == role && node.name == name);
        node.map(|node| node.value.as_str())
    };
    let status = "Getting Proton 9.0: 41%.";
    assert_eq!(
        told(AccessibleRole::ProgressIndicator, status),
        Some("0.413")
    );
    assert_eq!(told(AccessibleRole::Text, "Launcher 1.3.0"), Some("Done"));
    assert_eq!(told(AccessibleRole::Text, "Proton 9.0"), Some("41%"));
    assert_eq!(told(AccessibleRole::Text, "Proton runtime"), Some(""));
}
