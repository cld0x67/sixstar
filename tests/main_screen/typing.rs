//! The boxes to type in: who has the keyboard while one opens and closes, and that a text longer than
//! its box follows the caret.

use std::fs;
use std::path::Path;

use sixstar::ui::{Event, Origin, Screen, Section, Slot, Which};
use slint::platform::Key;

use crate::common::screens::{self, SIZES};
use crate::common::tree::Edges;
use crate::opened::Opened;

const NO_CHOOSER: &str =
    "The file chooser needs xdg-desktop-portal. Until it's installed, type the path.";
const FOLDER: &str = "/mnt/games/my-game";
const EXE: &str = "/mnt/games/my-game-exe/game.exe";

/// `screen` with the box to type in open over this slot, as the launcher shows it when no chooser
/// answers.
fn typing(which: Which, screen: &Screen) -> Screen {
    let over = |slot: &Slot| Slot::Typing {
        sentence: NO_CHOOSER.to_owned(),
        earlier: Box::new(slot.clone()),
    };
    let mut open = screen.clone();
    match which {
        Which::Folder => open.folder = over(&screen.folder),
        Which::Exe => open.exe = over(&screen.exe),
    }
    open
}

#[derive(Clone)]
struct Field {
    which: Which,
    title: &'static str,
    button: &'static str,
    name: &'static str,
    path: &'static str,
    choose: Event,
}

fn fields() -> [Field; 2] {
    [
        Field {
            which: Which::Folder,
            title: "Game folder",
            button: "Change game folder",
            name: "Game folder path",
            path: FOLDER,
            choose: Event::ChooseFolder,
        },
        Field {
            which: Which::Exe,
            title: "Game exe",
            button: "Change game exe",
            name: "Game exe path",
            path: EXE,
            choose: Event::ChooseExe,
        },
    ]
}

/// Opens the box the way a person does: by a click on the field or by a key on its button.
fn open(opened: &Opened, field: &Field, by_key: bool, what: &str) {
    let found = screens::found();
    opened.display(&found);
    opened.clear_focus();
    let button = opened.control(field.button).edges;
    if by_key {
        opened.tab_to(field.button);
        opened.headless.press(Key::Return);
    } else {
        // Left of the arrow, where the path stands.
        opened
            .headless
            .click((button.left + 40.0, button.centre().1));
    }
    assert_eq!(
        opened.events(),
        std::slice::from_ref(&field.choose),
        "{what}"
    );
    opened.display(&typing(field.which, &found));
    assert_eq!(
        opened.focused().as_deref(),
        Some(field.name),
        "{what}: the box takes the typing at once"
    );
    assert_eq!(opened.field(field.name).value, field.path, "{what}");
}

#[test]
fn a_box_that_opens_takes_the_typing_and_gives_the_keyboard_back_to_its_field() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        for (field, by_key) in fields()
            .into_iter()
            .flat_map(|field| [false, true].map(|by_key| (field.clone(), by_key)))
        {
            let what = format!("{} at {width}x{height}, by key: {by_key}", field.title);
            let stop = [Event::StopTyping(field.which)];
            let closes = |how: &str| {
                assert_eq!(opened.events(), stop, "{what}: {how}");
                opened.display(&screens::found());
                assert_eq!(
                    opened.focused().as_deref(),
                    Some(field.button),
                    "{what}: {how} keeps the keyboard at the field"
                );
                assert_eq!(
                    opened.control(field.button).description,
                    field.path,
                    "{what}: {how}"
                );
            };

            open(&opened, &field, by_key, &what);
            opened
                .headless
                .picture(width, height)
                .write(&dir.join(format!("typing-{:?}-{width}x{height}.ppm", field.which)));
            opened.headless.press(Key::Return);
            closes("Enter on the unchanged path");

            open(&opened, &field, by_key, &what);
            opened.headless.press(Key::Backspace);
            assert_eq!(opened.field(field.name).value, "", "{what}: selected");
            opened.headless.press(Key::Return);
            closes("Enter on nothing");

            open(&opened, &field, by_key, &what);
            opened.headless.type_text("/mnt/other");
            assert_eq!(opened.field(field.name).value, "/mnt/other", "{what}");
            opened.headless.press(Key::Escape);
            closes("Escape");

            open(&opened, &field, by_key, &what);
            opened.headless.type_text("/mnt/other");
            opened.headless.press(Key::Return);
            assert_eq!(
                opened.events(),
                [Event::Typed(field.which, "/mnt/other".into())],
                "{what}"
            );
            let mut searched = screens::found();
            let found = screens::filled("/mnt/other", Origin::Chosen);
            match field.which {
                Which::Folder => searched.folder = found,
                Which::Exe => searched.exe = found,
            }
            opened.display(&searched);
            assert_eq!(opened.focused().as_deref(), Some(field.button), "{what}");
        }
    }
}

/// A box that opens while the keyboard is elsewhere takes it from nobody.
#[test]
fn a_box_that_opens_late_leaves_the_keyboard_where_it_went() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    opened.tab_to("Sound");
    opened.display(&typing(Which::Folder, &screens::found()));
    assert_eq!(opened.focused().as_deref(), Some("Sound"));
}

/// Types more into the box of this name than it has room for: its end stands in view, and the
/// caret at the other end brings that into view.
fn follows_the_caret(opened: &Opened, name: &str, what: &str) {
    let long = "/mnt/games/a folder with a long name".repeat(6);
    let room = opened.field(name).edges;
    let near = |one: f32, other: f32| (one - other).abs() <= 1.0;
    opened.headless.type_text(&long);
    let at_end = |field: Edges| near(field.right, room.right) && field.left < room.left - 100.0;
    let field = opened.field(name);
    assert_eq!(field.value, long, "{what}");
    assert!(at_end(field.edges), "{what}: {field:?} in {room:?}");
    opened.headless.press(Key::Home);
    let start = opened.field(name).edges;
    assert!(near(start.left, room.left), "{what}: {start:?} in {room:?}");
    opened.headless.press(Key::End);
    let end = opened.field(name).edges;
    assert!(at_end(end), "{what}: {end:?} in {room:?}");
    // Short again, the text starts where the box does.
    for _ in 0..long.len() - 3 {
        opened.headless.press(Key::Backspace);
    }
    let short = opened.field(name).edges;
    assert!(near(short.left, room.left), "{what}: {short:?} in {room:?}");
}

#[test]
fn a_long_path_follows_the_caret_in_both_fields() {
    let opened = Opened::new(&screens::empty(), SIZES[0]);
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        for field in fields() {
            let what = format!("{} at {width}x{height}", field.title);
            opened.display(&screens::empty());
            opened.display(&typing(field.which, &screens::empty()));
            opened
                .headless
                .click(opened.field(field.name).edges.centre());
            follows_the_caret(&opened, field.name, &what);
            opened.headless.type_text(&format!("{EXE}/").repeat(4));
            opened.settle();
            opened
                .headless
                .picture(width, height)
                .write(&dir.join(format!(
                    "typing-long-{:?}-{width}x{height}.ppm",
                    field.which
                )));
        }
    }
}

#[test]
fn a_long_name_or_value_of_a_variable_follows_the_caret() {
    let opened = Opened::new(&screens::settings(Section::Proton), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        opened.invoke("Add variable");
        opened.settle();
        for name in ["Variable name", "Variable value"] {
            let what = format!("{name} at {width}x{height}");
            assert_eq!(opened.focused().as_deref(), Some(name), "{what}");
            follows_the_caret(&opened, name, &what);
            opened.headless.press(Key::Tab);
        }
        opened.invoke("Cancel");
        opened.settle();
    }
}
