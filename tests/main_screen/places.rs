//! The rail and the places it opens: Play, Builds, Mods, Saves and Settings with its six tabs,
//! the lines that stay over every place, and that the removed pages show nowhere.

use std::time::SystemTime;

use sixstar::ui::{Event, Page, Screen, Section, Slot, Which};
use slint::platform::Key;

use crate::common::screens::{self, SIZES};
use crate::common::tree::{Edges, painted, stroked_paths};
use crate::controls::RAIL;
use crate::opened::Opened;

const SANDBOX_OFF: &str = "Sandbox off: the game can read and change all your files.";
const RAIL_COLOUR: [u8; 3] = [0x15, 0x0B, 0x29];
const WHITE: [u8; 3] = [0xF9; 3];

/// Where the columns stand at each of `SIZES`: the left column from and to, the right one from
/// and to.
const COLUMNS: [[f32; 4]; 2] = [[216.0, 654.0, 684.0, 976.0], [168.0, 498.0, 520.0, 744.0]];
/// The list of Settings ends there, and the chosen tab's controls start from there.
const SETTINGS_COLUMNS: [[f32; 2]; 2] = [[366.0, 398.0], [290.0, 310.0]];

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

/// W13-a: opening another place takes a path being typed, also where a screen reader opened that
/// place and the keyboard stayed; coming back to a download finds its panel as it was.
#[test]
fn a_place_keeps_what_it_holds_while_another_one_is_open() {
    let (width, height) = SIZES[0];
    let typing = Screen {
        folder: Slot::Typing {
            sentence: "No window to choose a folder opened. Type the path of the game folder."
                .to_owned(),
            earlier: Box::default(),
        },
        ..screens::empty()
    };
    let opened = Opened::new(&typing, SIZES[0]);
    opened
        .headless
        .click(opened.field("Game folder path").edges.centre());
    opened.headless.type_text("/mnt/games/my-ga");
    assert_eq!(opened.events(), []);
    opened.display(&on(Page::Builds, typing));
    assert_eq!(
        opened.events(),
        [Event::Typed(Which::Folder, "/mnt/games/my-ga".into())]
    );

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

/// W13-b: Play holds the main screen's parts in two columns: the slots, the Play bar, what it
/// says and the panel under it on the left, the build, the tiles and the preset on the right, and
/// the stars under the left column.
#[test]
fn play_holds_its_parts_in_two_columns_with_the_panel_under_its_line() {
    // Each state: its controls of the left column top to bottom, and what stands under the bar.
    let states: [(&str, Screen, &[&str], &[&str]); 5] = [
        (
            "empty",
            screens::empty(),
            &["Choose game folder", "Choose game exe", "Play"],
            &["Choose the game folder or exe. The other is auto-detected."],
        ),
        (
            "found",
            screens::found(),
            &["Change game folder", "Change game exe", "Play"],
            &[],
        ),
        (
            "getting",
            screens::getting(),
            &["Change game folder", "Change game exe", "Cancel"],
            // What is there is rounded down and the whole is rounded up, in units of 1024.
            &["Proton 9.0", "1.1 of 2.8\u{a0}GB", "~4 min"],
        ),
        (
            "crash",
            screens::crash(),
            &[
                "Change game folder",
                "Change game exe",
                "Play",
                "Copy report",
                "Open full log",
            ],
            &["The game crashed"],
        ),
        (
            "running",
            screens::running(),
            &["Change game folder", "Change game exe", "Stop"],
            &[],
        ),
    ];
    let right = [
        "Build: larp (official)",
        "Sound",
        "Controller",
        "Microphone",
        "Graphics settings",
        "Previous preset",
        "Next preset",
        "Sharp",
        "Balanced",
        "Light",
    ];
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (state, screen, left, under) in states {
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
            // The bar itself fills the column whether it is a button or fills with work.
            let bar = opened.control(left[2]).edges;
            if state == "getting" {
                let progress = opened
                    .nodes()
                    .into_iter()
                    .find(|node| {
                        node.role == i_slint_core::items::AccessibleRole::ProgressIndicator
                    })
                    .expect("the filling bar");
                assert!(
                    left_from <= progress.edges.left && progress.edges.right <= left_to,
                    "{what}: the bar at {:?}",
                    progress.edges
                );
            } else {
                // The button ends where the bar's white does.
                let end = 0.95_f32.mul_add(left_to - left_from, left_from);
                assert_eq!(bar.left, left_from, "{what}");
                assert!(end <= bar.right && bar.right <= left_to, "{what}: {bar:?}");
            }
            for text in under {
                let line = opened.saying(text).edges;
                assert!(
                    left_from <= line.left && line.right <= left_to,
                    "{what}: {text} at {line:?}"
                );
            }
            // What stands in the panel stands under the bar, and over the stars.
            let stars = opened.stars().edges;
            assert!(
                (stars.left - left_from).abs() < 0.01 && stars.right <= left_to,
                "{what}: the stars at {stars:?}"
            );
            let play_bottom = if state == "getting" {
                opened
                    .nodes()
                    .into_iter()
                    .find(|node| {
                        node.role == i_slint_core::items::AccessibleRole::ProgressIndicator
                    })
                    .expect("the filling bar")
                    .edges
                    .bottom
            } else {
                bar.bottom
            };
            for name in &left[3..] {
                let control = opened.control(name).edges;
                assert!(
                    play_bottom <= control.top && control.bottom <= stars.top,
                    "{what}: {name} at {control:?}, between {play_bottom} and {stars:?}"
                );
            }
            let mut above = 0.0_f32;
            for name in right {
                let control = drawn(&opened, opened.control(name).edges);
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

/// What a person sees of a control: the glyph of a button that is nothing else, which takes the
/// pointer up to nine pixels around it, and all of any other control.
fn drawn(opened: &Opened, control: Edges) -> Edges {
    if control.right - control.left > 32.1 {
        return control;
    }
    stroked_paths(&opened.window)
        .into_iter()
        .filter(|path| control.contains(*path))
        .reduce(|one, other| Edges {
            left: one.left.min(other.left),
            top: one.top.min(other.top),
            right: one.right.max(other.right),
            bottom: one.bottom.max(other.bottom),
        })
        .unwrap_or(control)
}

/// W13-c: Settings shows its six tabs in a list at the columns' left edge, and the chosen tab's
/// controls beside it; Logs is the last of them.
#[test]
fn settings_shows_its_list_at_the_left_and_the_chosen_parts_controls_beside_it() {
    let list = [
        "Graphics", "Proton", "Storage", "Updates", "Launcher", "Logs",
    ];
    let shown = crate::settings::LISTED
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
                let edges = drawn(&opened, control.edges);
                assert!(
                    part_from <= edges.left && edges.right <= columns[3] + 0.01,
                    "{what}: {} at {edges:?} is not beside the list",
                    control.name
                );
            }
            opened.assert_tidy_in_view(&what);
        }
    }
}

/// W13-c: a question stands over the page as before, and the rail waits for its answer.
#[test]
fn a_question_stands_over_the_page_and_the_rail_waits_for_its_answer() {
    let opened = Opened::new(&screens::settings(Section::Safety), SIZES[0]);
    opened
        .headless
        .click(opened.control("Sandbox").edges.centre());
    let names: Vec<String> = opened
        .controls()
        .into_iter()
        .map(|node| node.name)
        .collect();
    assert_eq!(names, ["Keep on", "Turn off"]);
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
            matches!(opened.focused().as_deref(), Some("Keep on" | "Turn off")),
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

#[test]
fn empty_mods_offers_both_local_choices() {
    let opened = Opened::new(&on(Page::Mods, screens::found()), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        let add = opened.control("Add mod");
        assert!(add.enabled);
        opened.headless.click(add.edges.centre());
        opened.settle();
        assert!(opened.control("Choose a mod file").enabled);
        assert!(opened.control("Choose a mod folder").enabled);
        opened.assert_tidy_in_view("choosing a local mod");
        opened.headless.press(Key::Escape);
        opened.settle();
        assert_eq!(opened.focused().as_deref(), Some("Add mod"));
        assert_eq!(opened.events(), []);
    }
}
