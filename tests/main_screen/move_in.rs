//! The move-in card, list, copy and result: pictures at both sizes, the keyboard alone, and the
//! pointer on every new control.

use std::fs;
use std::path::{Path, PathBuf};

use i_slint_core::items::AccessibleRole;
use sixstar::ui::{Event, MoveInAction};
use slint::platform::Key;

use crate::common::screens::{self, SIZES};
use crate::common::tree::{Edges, Node, painted, scroll_boxes};
use crate::opened::Opened;

fn pictures() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    dir
}

/// The controls of the move-in, and the rows with their check marks, in reading order.
fn move_in_controls(opened: &Opened) -> Vec<Node> {
    opened
        .controls()
        .into_iter()
        .chain(
            opened
                .nodes()
                .into_iter()
                .filter(|node| node.role == AccessibleRole::Checkbox),
        )
        .collect()
}

/// Every row the list shows, in its order.
fn rows(opened: &Opened) -> Vec<Node> {
    opened
        .nodes()
        .into_iter()
        .filter(|node| node.role == AccessibleRole::Checkbox)
        .collect()
}

fn inside(edges: Edges, (width, height): (u16, u16)) -> bool {
    edges.left >= 0.0
        && edges.top >= 0.0
        && edges.right <= f32::from(width)
        && edges.bottom <= f32::from(height)
}

/// `edges` with `by` pixels of room on every side: a control's ring reaches past its own edges.
fn around(edges: Edges, by: f32) -> Edges {
    Edges {
        left: edges.left - by,
        top: edges.top - by,
        right: edges.right + by,
        bottom: edges.bottom + by,
    }
}

/// M-10: each state is pictured at both sizes, and no text overlaps another, leaves the window or
/// is cut without its tip.
#[test]
fn move_in_states_are_pictured_and_tidy() {
    let dir = pictures();
    let opened = Opened::new(&screens::move_in_card_one(), SIZES[0]);
    for (name, screen) in screens::move_in_states() {
        opened.display(&screen);
        for (width, height) in SIZES {
            let what = format!("move-in-{name} at {width}x{height}");
            opened.headless.resize(width, height);
            opened.headless.point_at((1.0, 1.0));
            opened.clear_focus();
            opened.settle();
            let picture = opened.headless.picture(width, height);
            picture.write(&dir.join(format!("move-in-{name}-{width}x{height}.ppm")));
            let faults: Vec<String> = opened
                .untidy(&what)
                .into_iter()
                .filter(|fault| !fault.contains(": cut:"))
                .collect();
            assert!(faults.is_empty(), "{faults:?}");
            let mut markers: Vec<&str> = Vec::new();
            if let Some(card) = &screen.move_in.offer {
                markers.push(&card.line);
                markers.push(&card.summary);
                markers.push(&card.pick);
            }
            if let Some(list) = &screen.move_in.list {
                markers.extend(list.rows.iter().map(|row| row.name.as_str()));
            }
            if let Some(copying) = &screen.move_in.copying {
                markers.push(&copying.word);
            }
            if let Some(result) = &screen.move_in.result {
                markers.push(&result.line);
                markers.extend(result.notes.iter().map(String::as_str));
                markers.extend(result.missed.iter().map(String::as_str));
            }
            let words = opened.words();
            let shown = markers.iter().any(|marker| {
                let start: String = marker.chars().take(12).collect();
                !start.is_empty() && words.iter().any(|word| word.starts_with(&start))
            });
            assert!(shown, "{what}: none of the move-in's words is drawn");
            for node in move_in_controls(&opened) {
                assert!(
                    inside(node.edges, (width, height)),
                    "{what}: {} at {:?}",
                    node.name,
                    node.edges
                );
            }
        }
    }
}

/// The card stands under the two slots and above Play's bar; Play and the graphics column stay
/// in the window at the smallest size.
#[test]
fn the_card_stands_under_the_slots_and_keeps_play_in_view() {
    let opened = Opened::new(&screens::move_in_card_one(), SIZES[0]);
    for screen in [
        screens::move_in_card_one(),
        screens::move_in_card_three(),
        screens::move_in_card_no_game(),
    ] {
        opened.display(&screen);
        for (width, height) in SIZES {
            let what = format!("{width}x{height}");
            opened.headless.resize(width, height);
            opened.settle();
            let exe = opened
                .controls()
                .into_iter()
                .find(|node| node.name == "Change game exe" || node.name == "Choose game exe")
                .expect("the exe slot")
                .edges;
            let no_thanks = opened.control("No thanks").edges;
            assert!(
                no_thanks.top >= exe.bottom
                    && exe.left <= no_thanks.left
                    && no_thanks.right <= exe.right,
                "{what}: the card at {no_thanks:?} under the exe slot at {exe:?}"
            );
            let play = opened.control("Play").edges;
            assert!(
                play.top >= no_thanks.bottom && inside(play, (width, height)),
                "{what}: Play at {play:?}"
            );
            let build = opened.control("Build: larp (official)").edges;
            assert!(inside(build, (width, height)), "{what}: {build:?}");
            let brings = opened
                .controls()
                .into_iter()
                .find(|node| node.name == "Bring over");
            if screen
                .move_in
                .offer
                .as_ref()
                .is_some_and(|card| card.pick.is_empty())
            {
                let bring = brings.expect("BRING OVER").edges;
                assert!(
                    exe.left <= bring.left && bring.right <= exe.right && bring.bottom <= play.top,
                    "{what}: BRING OVER at {bring:?}"
                );
            } else {
                assert!(
                    brings.is_none(),
                    "{what}: BRING OVER stands without a known game"
                );
                opened.saying("Pick your game first");
            }
        }
        opened.headless.resize(1000, 680);
        opened.settle();
    }
}

/// The keyboard walks each state in the order the eye reads it; Space and Enter press what has
/// the keyboard, and Escape is CANCEL.
#[test]
fn keyboard_walks_the_card_list_copy_and_result() {
    // The card: under the slots, above Play.
    let opened = Opened::new(&screens::move_in_card_one(), SIZES[0]);
    let mut reached = vec![opened.tab_past_rail().expect("a control")];
    for _ in 0..4 {
        opened.headless.press(Key::Tab);
        reached.push(opened.focused().expect("a control"));
    }
    assert_eq!(
        reached,
        [
            "Change game folder",
            "Change game exe",
            "Bring over",
            "No thanks",
            "Play"
        ]
    );
    opened.headless.press(Key::Backtab);
    opened.headless.press(Key::Backtab);
    opened.headless.press(Key::Space);
    assert_eq!(opened.events(), [Event::MoveIn(MoveInAction::OpenList)]);
    opened.tab_to("No thanks");
    opened.headless.press(Key::Return);
    assert_eq!(opened.events(), [Event::MoveIn(MoveInAction::NoThanks)]);

    // The list: the rows in their order, then the three buttons; CANCEL has the keyboard first.
    let screen = screens::move_in_list_settings_line();
    opened.display(&screen);
    let initial = opened.focused().expect("the keyboard");
    assert_eq!(initial, "Cancel");
    let row_names: Vec<String> = screen
        .move_in
        .list
        .iter()
        .flat_map(|list| list.rows.iter())
        .filter(|row| row.toggle)
        .map(|row| row.name.clone())
        .collect();
    let mut eye: Vec<String> = row_names.clone();
    eye.extend([
        "Choose a folder".to_owned(),
        "Cancel".to_owned(),
        "Bring over".to_owned(),
    ]);
    let start = eye
        .iter()
        .position(|name| *name == initial)
        .expect("in view");
    let expected: Vec<String> = eye[start..].iter().chain(&eye[..start]).cloned().collect();
    let mut seen = vec![initial];
    for _ in 1..expected.len() {
        opened.headless.press(Key::Tab);
        seen.push(opened.focused().expect("a control"));
    }
    assert_eq!(seen, expected);
    opened.tab_to(&row_names[0]);
    opened.headless.press(Key::Space);
    assert_eq!(
        opened.events(),
        [Event::MoveIn(MoveInAction::Toggle(0, false))]
    );
    opened.headless.press(Key::Escape);
    assert_eq!(opened.events(), [Event::MoveIn(MoveInAction::Cancel)]);

    // With forty mods the buttons keep their place and the rows scroll under them.
    let forty = screens::move_in_list_forty_mods();
    opened.display(&forty);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        for name in ["Choose a folder", "Cancel", "Bring over"] {
            let edges = opened.control(name).edges;
            assert!(
                inside(edges, (width, height)),
                "{width}x{height}: {name} {edges:?}"
            );
        }
        let visible = rows(&opened);
        assert!(!visible.is_empty(), "{width}x{height}: no row shows");
        assert!(
            visible.len() < 40,
            "{width}x{height}: all forty mods stand in view at once"
        );
        // The wheel brings the last mod into view while the buttons stay.
        let box_ = visible.first().expect("a row").edges;
        opened.headless.scroll(
            (
                f32::midpoint(box_.left, box_.right),
                f32::from(height) / 2.0,
            ),
            -4000.0,
        );
        opened.settle();
        assert!(
            rows(&opened)
                .iter()
                .any(|row| row.name.starts_with("mod-40.")),
            "{width}x{height}: the last mod comes into view"
        );
        for name in ["Choose a folder", "Cancel", "Bring over"] {
            let edges = opened.control(name).edges;
            assert!(
                inside(edges, (width, height)),
                "{width}x{height}: {name} left its place {edges:?}"
            );
        }
        opened.display(&forty);
    }
    opened.headless.resize(1000, 680);

    // The copy: CANCEL has the keyboard, and Escape and Space stop it.
    opened.display(&screens::found());
    opened.display(&screens::move_in_copying());
    // The card's place grows in first, and its bar is all in view once that ended.
    opened.nodes();
    opened.settle();
    opened.settle();
    assert_eq!(opened.focused().as_deref(), Some("Cancel"));
    opened.headless.press(Key::Escape);
    assert_eq!(opened.events(), [Event::MoveIn(MoveInAction::Stop)]);
    opened.headless.press(Key::Space);
    assert_eq!(opened.events(), [Event::MoveIn(MoveInAction::Stop)]);

    // The result: CLEAN UP and LATER stand where the clean-up is offered, and answer.
    let mut with_clean_up = screens::move_in_result_failure();
    if let Some(result) = with_clean_up.move_in.result.as_mut() {
        result.clean_up = true;
    }
    opened.display(&with_clean_up);
    opened.tab_to("Later");
    opened.headless.press(Key::Space);
    assert_eq!(opened.events(), [Event::MoveIn(MoveInAction::Later)]);
    opened.tab_to("Clean up");
    opened.headless.press(Key::Return);
    assert_eq!(opened.events(), [Event::MoveIn(MoveInAction::CleanUp)]);
    opened.display(&screens::move_in_result_failure());
    assert!(
        opened
            .controls()
            .iter()
            .all(|node| node.name != "Clean up" && node.name != "Later"),
        "the clean-up's buttons stand while the clean-up is not offered"
    );
}

/// A list taller than its box opens at its top, with the first row whole.
#[test]
fn a_list_taller_than_its_box_opens_at_its_top() {
    let opened = Opened::new(&screens::move_in_list_forty_mods(), SIZES[0]);
    opened.settle();
    opened.settle();
    let texts = opened.texts();
    let heading = texts
        .iter()
        .find(|text| text.text == "SAVES")
        .expect("the SAVES heading stands in view");
    let first = texts
        .iter()
        .find(|text| text.text == "Last played 2 hours ago")
        .expect("the first save row stands in view");
    assert!(!heading.is_clipped, "the SAVES heading is cut");
    assert!(!first.is_clipped, "the first row is cut");
    assert!(heading.edges.top < first.edges.top);
}

/// Every row the keyboard reaches stands whole inside the scrolling box, downward and upward.
#[test]
fn the_row_with_the_keyboard_scrolls_whole_into_view() {
    let screen = screens::move_in_list_forty_mods();
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        opened.display(&screen);
        opened.headless.resize(width, height);
        opened.settle();
        let boxes: Vec<Edges> = scroll_boxes(&opened.window)
            .into_iter()
            .filter(|box_| box_.bottom > box_.top)
            .collect();
        let [box_] = boxes[..] else {
            panic!("{width}x{height}: not one scrolling box: {boxes:?}");
        };
        let check = |what: &str| {
            opened.nodes();
            let node = opened.focused_node().expect("a control");
            assert_eq!(node.role, AccessibleRole::Checkbox, "{what}: {}", node.name);
            assert!(
                box_.contains(around(node.edges, 1.0)),
                "{width}x{height} {what}: {} at {:?} with its ring outside {box_:?}",
                node.name,
                node.edges
            );
        };
        let mut down = 0;
        loop {
            opened.headless.press(Key::Tab);
            opened.settle();
            let name = opened.focused().expect("a control");
            if !matches!(name.as_str(), "Choose a folder" | "Cancel" | "Bring over") {
                check("down");
            }
            down += 1;
            if name == "Choose a folder" {
                break;
            }
            assert!(down < 60, "{width}x{height}: Tab never reached the end");
        }
        assert!(down > 20, "{width}x{height}: {down} stops over the list");
        let mut up = 0;
        loop {
            opened.headless.press(Key::Backtab);
            opened.settle();
            let name = opened.focused().expect("a control");
            if !matches!(name.as_str(), "Choose a folder" | "Cancel" | "Bring over") {
                check("up");
            }
            up += 1;
            if name == "Last played 2 hours ago" && up > 1 {
                break;
            }
            assert!(up < 60, "{width}x{height}: Backtab never returned");
        }
        assert!(up > 20, "{width}x{height}: {up} stops back over the list");
    }
}

/// With five saves and one mod at the smallest window, the mod warning stands under the
/// scrolling rows and inside the box, so BRING OVER is never pressed with it out of sight.
#[test]
fn the_mod_warning_stands_between_the_rows_and_the_buttons() {
    let screen = screens::move_in_list_five_saves_one_mod();
    let opened = Opened::new(&screen, SIZES[1]);
    opened.display(&screen);
    opened.headless.resize(760, 560);
    opened.settle();
    let warning = opened.text(screens::MOD_WARNING);
    assert!(
        !warning.is_clipped && !warning.is_cut,
        "the warning is cut: {warning:?}"
    );
    assert!(inside(warning.edges, (760, 560)), "{:?}", warning.edges);
    let boxes: Vec<Edges> = scroll_boxes(&opened.window)
        .into_iter()
        .filter(|box_| box_.bottom > box_.top)
        .collect();
    assert!(!boxes.is_empty(), "no rows scroll");
    assert!(
        boxes
            .iter()
            .all(|box_| !box_.overlaps(warning.edges) && warning.edges.top >= box_.bottom),
        "the warning at {:?} against the scrolling rows at {boxes:?}",
        warning.edges
    );
    let buttons: Vec<Edges> = ["Choose a folder", "Cancel", "Bring over"]
        .map(|name| opened.control(name).edges)
        .to_vec();
    assert!(
        buttons
            .iter()
            .all(|edges| edges.top >= warning.edges.bottom),
        "the warning at {:?} over the buttons at {buttons:?}",
        warning.edges
    );
    let box_ = painted(&opened.window)
        .into_iter()
        .filter(|shape| buttons.iter().all(|edges| shape.contains(*edges)))
        .min_by(|one, other| {
            let area = |edges: Edges| (edges.right - edges.left) * (edges.bottom - edges.top);
            area(*one).total_cmp(&area(*other))
        })
        .expect("the question's box around the buttons");
    assert!(
        box_.contains(warning.edges),
        "the warning at {:?} outside the box at {box_:?}",
        warning.edges
    );
}

/// The only source is named once in the title; with several each row names its own.
#[test]
fn one_source_is_named_in_the_title_and_several_on_the_rows() {
    let opened = Opened::new(&screens::move_in_list_one_mod(), SIZES[0]);
    opened.display(&screens::move_in_list_one_mod());
    let words = opened.words();
    assert!(
        words.iter().any(|word| word == "Bring over from larp"),
        "{words:?}"
    );
    assert!(
        words.iter().all(|word| word != "larp"),
        "a row names the only source: {words:?}"
    );
    opened.display(&screens::move_in_list_two_sources());
    let words = opened.words();
    assert!(
        words
            .iter()
            .any(|word| word == "Bring over from another port?"),
        "{words:?}"
    );
    for source in ["Vodka Continued", "larp"] {
        assert!(
            words.iter().any(|word| word == source),
            "{source} on the rows: {words:?}"
        );
    }
}

/// Every new control answers the pointer and stops when it leaves.
#[test]
fn every_new_control_answers_the_pointer() {
    let click = |opened: &Opened, at: (f32, f32)| {
        opened.headless.point_at(at);
        opened.settle();
    };
    // A button of a state: the pointer lights it, and leaving puts it back.
    let button = |opened: &Opened, name: &str| {
        let edges = opened.control(name).edges;
        click(opened, (1.0, 1.0));
        let rest = opened.headless.picture(1000, 680);
        click(opened, edges.centre());
        let hovered = opened.headless.picture(1000, 680);
        let changed = hovered
            .difference_beside(&rest, opened.tip())
            .unwrap_or_else(|| panic!("{name} does not answer the pointer"));
        assert!(around(edges, 6.0).contains(changed), "{name}: {changed:?}");
        click(opened, (1.0, 1.0));
        assert_eq!(
            opened.headless.picture(1000, 680).difference(&rest),
            None,
            "{name}: the picture differs once the pointer left"
        );
    };
    let opened = Opened::new(&screens::move_in_card_one(), SIZES[0]);
    for name in ["Bring over", "No thanks"] {
        button(&opened, name);
    }

    // Each row of the list: a check mark, and the words of the same row.
    opened.display(&screens::move_in_list_one_mod());
    let row = rows(&opened).remove(0);
    click(&opened, (1.0, 1.0));
    let rest = opened.headless.picture(1000, 680);
    let mut seen = Vec::new();
    for at in [
        (row.edges.left + 18.0, row.edges.centre().1),
        row.edges.centre(),
    ] {
        click(&opened, at);
        let hovered = opened.headless.picture(1000, 680);
        let changed = hovered
            .difference_beside(&rest, opened.tip())
            .unwrap_or_else(|| panic!("the row does not answer at {at:?}"));
        assert!(around(row.edges, 6.0).contains(changed), "{changed:?}");
        seen.push(hovered);
    }
    assert_eq!(
        seen[0].difference(&seen[1]),
        None,
        "the mark answers as the words do"
    );
    for name in ["Bring over", "Choose a folder", "Cancel"] {
        button(&opened, name);
    }

    // CANCEL of the copy bar.
    opened.display(&screens::move_in_copying());
    button(&opened, "Cancel");
}
