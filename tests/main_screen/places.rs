//! The rail and the places it opens: Play, Builds, Mods, Saves and Settings with its list of parts,
//! the lines that stay over every place, and the controls whose part of the program is still to
//! come.

use std::time::SystemTime;

use sixstar::ui::{Event, Page, Screen, Section, Slot};
use slint::platform::Key;

use crate::common::screens::{self, SIZES};
use crate::common::tree::{Edges, Node, painted};
use crate::controls::RAIL;
use crate::opened::Opened;

/// The mark a control shows while its part of the program is still to come, and what a screen
/// reader says about it.
const MARK: &str = "NOT BUILT";
const REASON: &str = "Not built yet.";
const SANDBOX_OFF: &str = "The sandbox is off: the game can read and change all your files.";
const RAIL_COLOUR: [u8; 3] = [0x15, 0x0B, 0x29];
const WHITE: [u8; 3] = [0xF9; 3];

/// Where the columns stand at each of `SIZES`: the left column from and to, the right one from
/// and to.
const COLUMNS: [[f32; 4]; 2] = [[216.0, 654.0, 684.0, 976.0], [168.0, 498.0, 520.0, 744.0]];
/// The list of Settings ends there, and the chosen part's controls start from there.
const SETTINGS_COLUMNS: [[f32; 2]; 2] = [[400.0, 438.0], [318.0, 342.0]];

/// Each place: the page that shows it, its row in the rail and its title.
fn places() -> [(Page, &'static str, &'static str); 6] {
    [
        (Page::Main, "Play", "PLAY"),
        (Page::Builds, "Builds", "BUILDS"),
        (Page::Mods, "Mods", "MODS"),
        (Page::Saves, "Saves", "SAVES"),
        (Page::Settings(Section::Proton), "Settings", "SETTINGS"),
        (Page::Logs, "Settings", "SETTINGS"),
    ]
}

fn on(page: Page, screen: Screen) -> Screen {
    Screen { page, ..screen }
}

/// W13-a: the window is the rail and one page beside it, and opens on Play.
#[test]
fn the_window_is_the_rail_and_one_page_and_opens_on_play() {
    let opened = Opened::new(&Screen::default(), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        let rows = opened.places();
        let told: Vec<(&str, Option<bool>, bool)> = rows
            .iter()
            .map(|row| (row.name.as_str(), row.selected, row.enabled))
            .collect();
        assert_eq!(
            told,
            [
                ("Play", Some(true), true),
                ("Builds", Some(false), true),
                ("Mods", Some(false), true),
                ("Saves", Some(false), true),
                ("Settings", Some(false), true),
            ],
            "{what}"
        );
        // One under the other, all as wide.
        for pair in rows.windows(2) {
            assert!(
                pair[0].edges.bottom <= pair[1].edges.top,
                "{what}: {pair:?}"
            );
            assert_eq!(
                (pair[0].edges.left, pair[0].edges.right),
                (pair[1].edges.left, pair[1].edges.right),
                "{what}"
            );
        }
        // The page stands beside the rail: every control of it starts right of every row.
        let rail = rows
            .iter()
            .map(|row| row.edges.right)
            .fold(0.0_f32, f32::max);
        for control in opened.controls() {
            assert!(control.edges.left > rail, "{what}: {control:?} in the rail");
        }
        assert!(opened.text("PLAY").edges.left > rail, "{what}: the title");
        opened.assert_tidy(&what);
    }
}

/// W13-a: a click or the keyboard on a row asks for its place, from every place, and the open
/// place's row is the active one.
#[test]
fn each_rail_row_asks_for_its_place_and_the_open_ones_row_is_active() {
    let (width, height) = SIZES[0];
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (page, active, title) in places() {
        let what = format!("{page:?}");
        opened.display(&on(page, screens::found()));
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        opened.text(title);
        let picture = opened.headless.picture(width, height);
        for row in opened.places() {
            assert_eq!(row.selected, Some(row.name == active), "{what}: {row:?}");
            // The active row is the white bar; the others show the rail.
            let fill = picture.pixel(row.edges.left as usize + 6, row.edges.top as usize + 4);
            let expected = if row.name == active {
                WHITE
            } else {
                RAIL_COLOUR
            };
            assert_eq!(fill, expected, "{what}: the row of {}", row.name);
        }
        for (name, event) in RAIL {
            opened.go_to(name);
            assert_eq!(
                opened.events(),
                std::slice::from_ref(&event),
                "{what}: click {name}"
            );
            opened.invoke_place(name);
            assert_eq!(
                opened.events(),
                std::slice::from_ref(&event),
                "{what}: a screen reader on {name}"
            );
            for key in [Key::Return, Key::Space] {
                opened.clear_focus();
                opened.tab_to_place(name);
                opened.headless.press(key);
                assert_eq!(
                    opened.events(),
                    std::slice::from_ref(&event),
                    "{what}: {key:?} on {name}"
                );
            }
        }
    }
}

/// W13-a: opening another place and coming back leaves what the first one held: a path being
/// typed, a download's panel.
#[test]
fn a_place_keeps_what_it_holds_while_another_one_is_open() {
    let (width, height) = SIZES[0];
    let typing = Screen {
        folder: Slot::Typing {
            sentence: "No window to choose a folder opened. Type the path of the game folder."
                .to_owned(),
        },
        ..screens::empty()
    };
    let opened = Opened::new(&typing, SIZES[0]);
    opened
        .headless
        .click(opened.field("Game folder path").edges.centre());
    opened.headless.type_text("/mnt/games/my-ga");
    assert_eq!(opened.events(), []);
    for (page, _, _) in places() {
        opened.display(&on(page, typing.clone()));
        opened.display(&typing);
        assert_eq!(
            opened.field("Game folder path").value,
            "/mnt/games/my-ga",
            "back from {page:?}"
        );
    }

    // The panel of a download stands as it stood.
    opened.display(&screens::getting());
    opened.headless.point_at((1.0, 1.0));
    opened.clear_focus();
    opened.settle();
    let before = opened.headless.picture(width, height);
    for (page, _, _) in places() {
        opened.display(&on(page, screens::getting()));
        opened.display(&screens::getting());
        opened.clear_focus();
        opened.settle();
        assert_eq!(
            opened.headless.picture(width, height).difference(&before),
            None,
            "back from {page:?}"
        );
    }
}

/// W13-b: Play holds the main screen's parts in two columns: the slots, Play, its line and the
/// panel under it on the left, the build, the switches and the preset on the right, and the stars
/// under the left column.
#[test]
fn play_holds_its_parts_in_two_columns_with_the_panel_under_its_line() {
    // Each state: its controls of the left column top to bottom, the panel's controls among
    // them last, and the status.
    let states: [(&str, Screen, &[&str], &str); 5] = [
        (
            "empty",
            screens::empty(),
            &["Choose folder", "Choose exe", "Play"],
            "Choose your game folder or the exe. The other one is found for you.",
        ),
        (
            "found",
            screens::found(),
            &["Change game folder", "Change game exe", "Play"],
            "Ready to play.",
        ),
        (
            "getting",
            screens::getting(),
            &["Change game folder", "Change game exe", "Play", "Cancel"],
            "Getting Proton 9.0: 41%.",
        ),
        (
            "crash",
            screens::crash(),
            &[
                "Change game folder",
                "Change game exe",
                "Play again",
                "Open full log",
                "Apply fix and start",
            ],
            "The game stopped by itself.",
        ),
        (
            "running",
            screens::running(),
            &["Change game folder", "Change game exe", "Stop"],
            "The game is running.",
        ),
    ];
    let right = [
        "Change build",
        "Sound",
        "Controller",
        "Microphone",
        "Previous picture setting",
        "Open graphics",
    ];
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (state, screen, left, status) in states {
        opened.display(&screen);
        for ((width, height), [left_from, left_to, right_from, right_to]) in
            SIZES.into_iter().zip(COLUMNS)
        {
            let what = format!("{state} at {width}x{height}");
            opened.headless.resize(width, height);
            opened.settle();
            let mut above = 0.0_f32;
            for name in left {
                let control = opened.control(name).edges;
                assert!(
                    left_from <= control.left && control.right <= left_to,
                    "{what}: {name} at {control:?} leaves the left column"
                );
                assert!(control.top >= above, "{what}: {name} above {above}");
                above = control.top;
            }
            let line = opened.text(status).edges;
            assert!(
                (line.left - left_from).abs() < 0.01 && line.right <= left_to,
                "{what}: the status at {line:?}"
            );
            let play = opened.control(left[2]).edges;
            assert_eq!((play.left, play.right), (left_from, left_to), "{what}");
            assert!(
                play.bottom <= line.top,
                "{what}: Play at {play:?} over its line at {line:?}"
            );
            // What stands in the panel stands under the line, and over the stars.
            let stars = opened.stars().edges;
            assert!(
                (stars.left - left_from).abs() < 0.01 && stars.right <= left_to,
                "{what}: the stars at {stars:?}"
            );
            for name in &left[3..] {
                let control = opened.control(name).edges;
                assert!(
                    line.bottom <= control.top && control.bottom <= stars.top,
                    "{what}: {name} at {control:?}, between {line:?} and {stars:?}"
                );
            }
            let mut above = 0.0_f32;
            for name in right {
                let control = opened.control(name).edges;
                assert!(
                    right_from <= control.left && control.right <= right_to,
                    "{what}: {name} at {control:?} leaves the right column"
                );
                assert!(control.top >= above, "{what}: {name} above {above}");
                above = control.top;
            }
        }
    }
}

/// W13-c: Settings shows its parts in a list at the columns' left edge, and the chosen part's
/// controls beside it; Logs is the last of them.
#[test]
fn settings_shows_its_list_at_the_left_and_the_chosen_parts_controls_beside_it() {
    let list = [
        "Graphics",
        "Proton",
        "Folders",
        "Updates",
        "Sources",
        "Advanced",
        "Storage",
        "Key bindings",
        "Release notes",
        "Add to Steam",
        "Interface size",
        "Start maximized",
        "Logs",
    ];
    let shown = Section::ALL
        .map(|section| (screens::settings(section), format!("{section:?}")))
        .into_iter()
        .chain([(screens::logs(SystemTime::now()), "Logs".to_owned())]);
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (screen, part) in shown {
        opened.display(&screen);
        for (((width, height), columns), [list_to, part_from]) in
            SIZES.into_iter().zip(COLUMNS).zip(SETTINGS_COLUMNS)
        {
            let what = format!("{part} at {width}x{height}");
            opened.headless.resize(width, height);
            opened.settle();
            let controls = opened.controls();
            let names: Vec<&str> = controls.iter().map(|node| node.name.as_str()).collect();
            assert_eq!(names[..list.len()], list, "{what}");
            let chosen: Vec<&str> = controls[..list.len()]
                .iter()
                .filter(|row| row.checked == Some(true))
                .map(|row| row.name.as_str())
                .collect();
            let expected = if let Page::Settings(section) = screen.page {
                crate::settings::name(section)
            } else {
                "Logs"
            };
            assert_eq!(chosen, [expected], "{what}");
            let mut above = 0.0_f32;
            for row in &controls[..list.len()] {
                assert!(
                    (row.edges.left - columns[0]).abs() < 0.01
                        && (row.edges.right - list_to).abs() < 0.01
                        && row.edges.top >= above,
                    "{what}: the row of {} at {:?}",
                    row.name,
                    row.edges
                );
                above = row.edges.bottom;
            }
            for control in &controls[list.len()..] {
                assert!(
                    part_from <= control.edges.left && control.edges.right <= columns[3] + 0.01,
                    "{what}: {} at {:?} is not beside the list",
                    control.name,
                    control.edges
                );
            }
            opened.assert_tidy_in_view(&what);
        }
    }
}

/// W13-c: a question stands over the page as before, and the rail waits for its answer.
#[test]
fn a_question_stands_over_the_page_and_the_rail_waits_for_its_answer() {
    let opened = Opened::new(&screens::settings(Section::Advanced), SIZES[0]);
    opened
        .headless
        .click(opened.control("Sandbox").edges.centre());
    let names: Vec<String> = opened
        .controls()
        .into_iter()
        .map(|node| node.name)
        .collect();
    assert_eq!(names, ["Keep it on", "Turn it off"]);
    for row in opened.places() {
        assert!(!row.enabled, "{row:?} can be used under the question");
        opened.headless.click(row.edges.centre());
        opened.invoke_place(&row.name);
    }
    assert_eq!(opened.events(), [], "the rail answered under the question");
    // Tab stays on the two answers.
    for _ in 0..4 {
        opened.headless.press(Key::Tab);
        assert!(
            matches!(
                opened.focused().as_deref(),
                Some("Keep it on" | "Turn it off")
            ),
            "{:?}",
            opened.focused()
        );
    }
    opened.headless.press(Key::Escape);
    assert_eq!(opened.events(), []);
    assert!(opened.places().iter().all(|row| row.enabled));
    opened.go_to("Play");
    assert_eq!(opened.events(), [Event::Back]);
}

/// The red box a text stands in: the smallest shape that paints all around it.
fn box_around(opened: &Opened, text: Edges) -> Edges {
    painted(&opened.window)
        .into_iter()
        .filter(|shape| shape.contains(text) && shape.bottom - shape.top < 60.0)
        .min_by(|one, other| (one.right - one.left).total_cmp(&(other.right - other.left)))
        .expect("a box around the line")
}

/// W13-d: the line that says the sandbox is off stands at the top of the page across both
/// columns, above the title, on Play and on every other place.
#[test]
fn the_sandbox_off_line_stands_above_the_title_across_both_columns_on_every_place() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (page, _, title) in places() {
        let mut screen = on(page, screens::settings(Section::Proton));
        screen.more.advanced.sandbox_off = true;
        opened.display(&screen);
        for ((width, height), [left_from, _, _, right_to]) in SIZES.into_iter().zip(COLUMNS) {
            let what = format!("{page:?} at {width}x{height}");
            opened.headless.resize(width, height);
            opened.settle();
            let line = opened.text(SANDBOX_OFF);
            let red = box_around(&opened, line.edges);
            assert!(
                (red.left - left_from).abs() < 0.01 && (red.right - right_to).abs() < 0.01,
                "{what}: the line's box at {red:?}"
            );
            let title = opened.text(title).edges;
            assert!(
                red.bottom <= title.top && red.top >= 0.0,
                "{what}: the box at {red:?}, the title at {title:?}"
            );
            let picture = opened.headless.picture(width, height);
            let [r, g, b] = picture.pixel(red.left as usize + 3, red.top as usize + 3);
            assert!(r > 140 && g < 60 && b < 80, "{what}: not red: {r} {g} {b}");
            // Nothing of the page stands on it, and nothing closes it.
            for control in opened.controls().into_iter().chain(opened.places()) {
                assert!(
                    !control.edges.overlaps(red),
                    "{what}: {control:?} on the line"
                );
            }
            opened.assert_tidy_in_view(&what);
        }
    }
}

/// The controls of the page that wait for a later part of the program: off, and saying so to a
/// screen reader.
fn waiting(opened: &Opened) -> Vec<Node> {
    opened
        .controls()
        .into_iter()
        .filter(|node| node.description == REASON)
        .collect()
}

/// Every place and part, with the controls on it that wait for a later part of the program, in
/// reading order.
fn places_with_waiting_controls() -> Vec<(&'static str, Screen, Vec<&'static str>)> {
    let settings = |section| screens::settings(section);
    vec![
        (
            "play",
            screens::found(),
            vec!["Change build", "Open graphics"],
        ),
        (
            "play-after-a-crash",
            screens::crash(),
            vec![
                "Apply fix and start",
                "Copy report",
                "Change build",
                "Open graphics",
            ],
        ),
        (
            "builds",
            on(Page::Builds, screens::found()),
            vec!["Check for updates of the builds"],
        ),
        ("mods", on(Page::Mods, screens::found()), vec![]),
        (
            "saves",
            on(Page::Saves, screens::found()),
            vec!["Back up now", "Back up after each game"],
        ),
        (
            "graphics",
            settings(Section::Graphics),
            vec![
                "Save as preset",
                "Graphics back to recommended",
                "Import",
                "Export",
            ],
        ),
        ("sources", settings(Section::Sources), vec!["Add source"]),
        ("storage", settings(Section::Storage), vec!["Clear caches"]),
        ("key-bindings", settings(Section::KeyBindings), vec![]),
        ("release-notes", settings(Section::ReleaseNotes), vec![]),
        (
            "add-to-steam",
            settings(Section::AddToSteam),
            vec!["Add Sixstar to Steam"],
        ),
        // The parts whose engine is there hold no such control.
        ("proton", settings(Section::Proton), vec![]),
        ("folders", settings(Section::Folders), vec![]),
        ("updates", settings(Section::Updates), vec![]),
        ("advanced", settings(Section::Advanced), vec![]),
        ("interface-size", settings(Section::InterfaceSize), vec![]),
        ("start-maximized", settings(Section::StartMaximized), vec![]),
        ("logs", screens::logs(SystemTime::now()), vec![]),
    ]
}

/// W13-h: every control whose part of the program is still to come stands in its place with the
/// mark, says why to a screen reader, and does nothing by pointer, keyboard or screen reader.
#[test]
fn controls_that_wait_for_a_later_part_are_marked_and_do_nothing() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (place, screen, expected) in places_with_waiting_controls() {
        opened.display(&screen);
        for (width, height) in SIZES {
            let what = format!("{place} at {width}x{height}");
            opened.headless.resize(width, height);
            opened.clear_focus();
            opened.settle();
            let waiting = waiting(&opened);
            let names: Vec<&str> = waiting.iter().map(|node| node.name.as_str()).collect();
            assert_eq!(names, expected, "{what}");
            let marks: Vec<Edges> = opened
                .texts()
                .into_iter()
                .filter(|text| text.text == MARK)
                .map(|text| {
                    assert_eq!(text.color, [0xFE, 0xC4, 0xD7], "{what}: the mark's colour");
                    text.edges
                })
                .collect();
            for control in &waiting {
                assert_eq!(
                    marks
                        .iter()
                        .filter(|mark| control.edges.contains(**mark))
                        .count(),
                    1,
                    "{what}: the mark on {}",
                    control.name
                );
                // Copy report is told on as before, and nothing takes it up yet.
                let told_on = control.name == "Copy report";
                assert_eq!(control.enabled, told_on, "{what}: {control:?}");
                opened.headless.click(control.edges.centre());
                opened.invoke(&control.name);
                let events = opened.events();
                if told_on {
                    assert_eq!(events, [Event::CopyReport, Event::CopyReport], "{what}");
                } else {
                    assert_eq!(events, [], "{what}: {} did something", control.name);
                }
            }
            // A mark stands on a control that waits, or on the card where a list will be.
            let on_cards = marks
                .iter()
                .filter(|mark| !waiting.iter().any(|control| control.edges.contains(**mark)))
                .count();
            let cards = usize::from(matches!(
                place,
                "builds"
                    | "mods"
                    | "saves"
                    | "graphics"
                    | "sources"
                    | "storage"
                    | "key-bindings"
                    | "release-notes"
            ));
            assert_eq!(on_cards, cards, "{what}: marks on no control");

            // The keyboard passes them: Tab goes once round, through the rail first, without
            // standing on one.
            opened.clear_focus();
            let stops = opened.places().len() + opened.controls().len();
            let mut in_rail = 0;
            for _ in 0..stops {
                opened.headless.press(Key::Tab);
                let on = opened.focused_node().expect("the keyboard on something");
                in_rail += usize::from(on.is_place());
                assert!(
                    on.description != REASON || on.name == "Copy report",
                    "{what}: Tab stands on {on:?}"
                );
            }
            assert!(
                in_rail >= opened.places().len(),
                "{what}: Tab left out the rail"
            );
            assert_eq!(opened.events(), [], "{what}: Tab pressed something");
            opened.assert_tidy_in_view(&what);
        }
    }
}

/// W13-h: a place whose whole engine is still to come opens on its final layout, empty: what it
/// is for, the card where its list will stand, and its note.
#[test]
fn a_place_whose_engine_is_still_to_come_opens_on_its_empty_layout() {
    let settings = |section| screens::settings(section);
    // The place, its title or its part's heading, and the lines it shows.
    let places: [(Screen, &str, &[&str]); 9] = [
        (
            on(Page::Builds, screens::found()),
            "BUILDS",
            &[
                "Choose what Play starts.",
                "No builds to show yet.",
                "Removing a build keeps your saves.",
            ],
        ),
        (
            on(Page::Mods, screens::found()),
            "MODS",
            &[
                "Mods for the game, from a curated list.",
                "No mods to show yet.",
                "Nothing installs without your click.",
            ],
        ),
        (
            on(Page::Saves, screens::found()),
            "SAVES",
            &[
                "Backups of your game's saves.",
                "Back up after each game",
                "No backups yet.",
                "Restoring a backup keeps a copy of your current saves first.",
            ],
        ),
        (
            settings(Section::Graphics),
            "GRAPHICS",
            &[
                "PRESET",
                "Balanced",
                "Picked for your Radeon RX 7900 XTX, 24\u{a0}GB.",
                "larp's settings show up here.",
            ],
        ),
        (
            settings(Section::Sources),
            "SOURCES",
            &[
                "larp comes from its official releases.",
                "No other sources yet.",
            ],
        ),
        (
            settings(Section::Storage),
            "STORAGE",
            &[
                "Data folder: /mnt/games/sixstar",
                "WHAT TAKES THE SPACE",
                "Sizes show up here.",
            ],
        ),
        (
            settings(Section::KeyBindings),
            "KEY BINDINGS",
            &[
                "Keys and controller buttons that drive Sixstar.",
                "No bindings to show yet.",
            ],
        ),
        (
            settings(Section::ReleaseNotes),
            "RELEASE NOTES",
            &[
                "What changed in each version of Sixstar.",
                "No notes to show yet.",
            ],
        ),
        (
            settings(Section::AddToSteam),
            "ADD TO STEAM",
            &["Puts Sixstar into your Steam library as a non-Steam game."],
        ),
    ];
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (screen, heading, lines) in places {
        opened.display(&screen);
        for (width, height) in SIZES {
            let what = format!("{heading} at {width}x{height}");
            opened.headless.resize(width, height);
            opened.settle();
            // The part's heading comes before its controls, whose words may match it.
            let mut below = opened
                .texts()
                .into_iter()
                .find(|text| text.text == heading)
                .unwrap_or_else(|| panic!("{what}: no heading {heading}"))
                .edges
                .bottom;
            for line in lines {
                let shown = opened.text(line).edges;
                assert!(shown.top >= below - 0.01, "{what}: {line} at {shown:?}");
                below = shown.top;
            }
            // No part of Settings that is still to come offers its own Back to recommended.
            assert!(
                opened
                    .controls()
                    .iter()
                    .all(|control| control.name != "Back to recommended"),
                "{what}: a Back to recommended with nothing to set back"
            );
            opened.assert_tidy_in_view(&what);
        }
    }
}
