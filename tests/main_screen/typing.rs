//! The boxes to type in: who has the keyboard while one opens and closes, and that a text longer than
//! its box follows the caret.

use std::fs;
use std::path::Path;

use sixstar::engine::state::Settings;
use sixstar::ui::{
    Access, Event, ExtraFolder, FolderBox, Origin, Page, Screen, Section, Slot, Stage, Which,
};
use slint::ComponentHandle;
use slint::platform::{Key, WindowEvent};

use crate::common::screens::{self, SIZES};
use crate::common::tree::Edges;
use crate::harness::{FakeCheck, Home, Run};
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

/// A way out of an open box without a key in it.
struct WayOut {
    how: &'static str,
    go: fn(&Opened),
    /// What it asks for besides, after the box is closed.
    asks: Option<Event>,
    /// Where it leaves the keyboard; `None` at the box's own field.
    keyboard: Option<&'static str>,
}

fn ways_out() -> [WayOut; 5] {
    [
        WayOut {
            how: "a click beside every control",
            // Below the last row of the rail at both sizes.
            go: |opened| opened.headless.click((20.0, 420.0)),
            asks: None,
            keyboard: None,
        },
        // Play is off while a box is open: the click closes the box and starts nothing.
        WayOut {
            how: "a click on Play",
            go: |opened| {
                opened.headless.click(opened.control("Play").edges.centre());
            },
            asks: None,
            keyboard: None,
        },
        WayOut {
            how: "a click on a switch",
            go: |opened| {
                opened
                    .headless
                    .click(opened.control("Sound").edges.centre());
            },
            asks: Some(Event::Allow(Access::Sound, false)),
            keyboard: Some("Sound"),
        },
        WayOut {
            how: "Tab",
            go: |opened| opened.headless.press(Key::Tab),
            asks: None,
            keyboard: None,
        },
        WayOut {
            how: "another page",
            go: |opened| opened.go_to("Builds"),
            asks: Some(Event::OpenBuilds),
            keyboard: Some("Builds"),
        },
    ]
}

/// A box that is left closes by itself: a new path in it is taken as with Enter, before whatever
/// the click asked for, and the path that stood there or none gives the field back.
#[test]
fn a_box_closes_however_it_is_left() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        for field in fields() {
            let typed = Event::Typed(field.which, "/mnt/other".into());
            let unchanged = Event::StopTyping(field.which);
            for way in ways_out() {
                for (text, closes) in [
                    (Some("/mnt/other"), &typed),
                    (Some(""), &unchanged),
                    (None, &unchanged),
                ] {
                    let what = format!(
                        "{} at {width}x{height}, {} with {text:?} typed",
                        field.title, way.how
                    );
                    open(&opened, &field, false, &what);
                    if let Some(text) = text {
                        opened.headless.press(Key::Backspace);
                        opened.headless.type_text(text);
                    }
                    (way.go)(&opened);
                    let expected: Vec<Event> =
                        [closes].into_iter().chain(&way.asks).cloned().collect();
                    assert_eq!(opened.events(), expected, "{what}");
                    let keyboard = way.keyboard.unwrap_or(field.button);
                    assert_eq!(opened.focused().as_deref(), Some(keyboard), "{what}");
                }
            }
        }
    }
}

/// The window's own close button takes a new path too, before the window is gone.
#[test]
fn a_window_that_closes_takes_what_stands_in_an_open_box() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for field in fields() {
        open(&opened, &field, false, field.title);
        opened.headless.type_text("/mnt/other");
        opened.headless.close();
        assert_eq!(
            opened.events(),
            [Event::Typed(field.which, "/mnt/other".into())],
            "{}",
            field.title
        );
        opened.window.show().expect("show the window again");
    }
}

/// The two ways a box stays open with what was typed: another window comes to the front, where the
/// path may be copied from, and the arrow beside the box asks for the chooser once more.
#[test]
fn a_box_keeps_its_text_behind_another_window_and_beside_its_own_arrow() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for field in fields() {
        open(&opened, &field, false, field.title);
        opened.headless.type_text("/mnt/oth");
        for is_in_front in [false, true] {
            opened
                .window
                .window()
                .dispatch_event(WindowEvent::WindowActiveChanged(is_in_front));
            opened.settle();
        }
        assert_eq!(opened.events(), [], "{}", field.title);
        opened.headless.type_text("er");

        let button = opened.control(field.button).edges;
        opened
            .headless
            .click((button.right - 8.0, button.centre().1));
        assert_eq!(
            opened.events(),
            std::slice::from_ref(&field.choose),
            "{}",
            field.title
        );
        assert_eq!(opened.focused().as_deref(), Some(field.name));
        assert_eq!(opened.field(field.name).value, "/mnt/other");
        opened.headless.press(Key::Escape);
        assert_eq!(opened.events(), [Event::StopTyping(field.which)]);
    }
}

/// Folders with this box open, as the launcher shows it when no chooser answers.
fn typing_folder(folder: FolderBox) -> Screen {
    let mut open = screens::settings(Section::Folders);
    open.more.folders.typing = Some((folder, NO_CHOOSER.to_owned()));
    open
}

/// The arrow beside a box asks for the chooser once more. When that one answers, the launcher takes
/// the box away, and a path half typed in it does not come after the chosen one.
#[test]
fn a_chosen_path_outlives_one_half_typed() {
    let found = screens::found();
    let folders = screens::settings(Section::Folders);
    let chosen = || screens::filled("/mnt/chosen", Origin::Chosen);
    let mut data = folders.clone();
    data.more.folders.data_folder = Some("/mnt/chosen".into());
    let mut extra = folders.clone();
    extra.more.folders.extra.push(ExtraFolder {
        path: "/mnt/chosen".into(),
        writable: false,
        problem: None,
    });
    let opened = Opened::new(&found, SIZES[0]);
    for (shown, open, button, field, choose, after) in [
        (
            &found,
            typing(Which::Folder, &found),
            "Change game folder",
            "Change game folder",
            Event::ChooseFolder,
            Screen {
                folder: chosen(),
                ..found.clone()
            },
        ),
        (
            &found,
            typing(Which::Exe, &found),
            "Change game exe",
            "Change game exe",
            Event::ChooseExe,
            Screen {
                exe: chosen(),
                ..found.clone()
            },
        ),
        (
            &folders,
            typing_folder(FolderBox::Data),
            "Change data folder",
            "Change data folder",
            Event::ChooseDataFolder,
            data,
        ),
        (
            &folders,
            typing_folder(FolderBox::Extra),
            "Add folder",
            "Choose folder",
            Event::AddExtraFolder,
            extra,
        ),
    ] {
        opened.display(shown);
        opened.clear_focus();
        opened.headless.click(opened.control(button).edges.centre());
        opened.display(&open);
        opened.headless.type_text("/mnt/oth");
        let edges = opened.control(field).edges;
        opened.headless.click((edges.right - 8.0, edges.centre().1));
        assert_eq!(opened.events(), [choose.clone(), choose], "{button}");
        opened.display(&after);
        assert_eq!(opened.events(), [], "{button}");
        assert_eq!(opened.focused().as_deref(), Some(button));
    }
}

/// The two lines that say why there is a box move neither the fields nor Play.
#[test]
fn a_box_that_opens_moves_nothing_on_play() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        let places = |opened: &Opened| {
            ["Change game folder", "Change game exe", "Play"].map(|name| opened.control(name).edges)
        };
        opened.display(&screens::found());
        let before = places(&opened);
        for field in fields() {
            let what = format!("{} at {width}x{height}", field.title);
            open(&opened, &field, false, &what);
            assert_eq!(places(&opened), before, "{what}");
            let why = opened.text(NO_CHOOSER);
            assert!(!why.is_cut && !why.is_clipped, "{what}: {why:?}");
            opened.assert_tidy(&what);
        }
    }
}

/// Without a chooser the two buttons of Folders open the box that Play's fields have: over the
/// whole width of the row, and left in the same ways, also where a screen reader pressed what comes
/// next and the keyboard stayed.
#[test]
fn the_buttons_of_folders_open_a_box_where_no_chooser_does() {
    let folders = screens::settings(Section::Folders);
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    let opened = Opened::new(&folders, SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        for (folder, button, name, path, choose, other, choose_other) in [
            (
                FolderBox::Data,
                "Change data folder",
                "Data folder",
                "/mnt/games/sixstar",
                Event::ChooseDataFolder,
                "Add folder",
                Event::AddExtraFolder,
            ),
            (
                FolderBox::Extra,
                "Add folder",
                "Extra folders",
                "",
                Event::AddExtraFolder,
                "Change data folder",
                Event::ChooseDataFolder,
            ),
        ] {
            let what = format!("{name} at {width}x{height}");
            let open = || {
                opened.display(&folders);
                opened.clear_focus();
                opened.headless.click(opened.control(button).edges.centre());
                assert_eq!(opened.events(), std::slice::from_ref(&choose), "{what}");
                opened.display(&typing_folder(folder));
                assert_eq!(opened.focused().as_deref(), Some(name), "{what}");
                assert_eq!(opened.field(name).value, path, "{what}");
            };
            let typed = [Event::TypedFolder(folder, "/mnt/other".into())];
            let closes = |events: &[Event], how: &str| {
                assert_eq!(opened.events(), events, "{what}: {how}");
                opened.display(&folders);
                assert_eq!(opened.focused().as_deref(), Some(button), "{what}: {how}");
            };

            open();
            // Under the data folder's box it also says what happens to the files.
            let why = opened.saying(NO_CHOOSER);
            assert!(!why.is_cut && !why.is_clipped, "{what}: {why:?}");
            opened.assert_tidy_in_view(&what);
            // The data folder's field is as wide as the section. In a field the text stands 36 from
            // its left edge, after the glyph, and ends 28 from its right one, where the caret takes
            // up to 2 more.
            let row = opened.control("Change data folder").edges;
            let room = opened.field(name).edges;
            assert!(
                (room.left - row.left - 36.0).abs() <= 0.1
                    && (27.9..=30.1).contains(&(row.right - room.right)),
                "{what}: {room:?} in {row:?}"
            );
            opened
                .headless
                .picture(width, height)
                .write(&dir.join(format!("typing-{folder:?}-{width}x{height}.ppm")));
            opened.headless.type_text("/mnt/other");
            opened.headless.press(Key::Return);
            closes(&typed, "Enter");

            open();
            opened.headless.type_text("/mnt/other");
            opened.headless.click((20.0, 420.0));
            closes(&typed, "a click elsewhere");

            open();
            opened.headless.type_text("/mnt/other");
            opened.display(&Screen {
                page: Page::Settings(Section::Updates),
                ..typing_folder(folder)
            });
            assert_eq!(opened.events(), typed, "{what}: another section");

            open();
            opened.headless.type_text("/mnt/other");
            opened.invoke(other);
            opened.settle();
            let [typed] = typed;
            assert_eq!(opened.events(), [choose_other, typed], "{what}: {other}");

            open();
            opened.headless.click(opened.field(name).edges.centre());
            assert_eq!(opened.events(), [], "{what}: a click in the box");
            assert_eq!(opened.focused().as_deref(), Some(name), "{what}");
            opened.headless.type_text("/mnt/other");
            opened.headless.press(Key::Escape);
            closes(&[Event::StopTypingFolder(folder)], "Escape");
        }
    }
}

/// Enter on the path that stands in the box searches again while the game is not whole: after a
/// restart that forgot an open list, and after the files were put there.
#[test]
fn enter_on_the_same_path_searches_again_until_the_game_is_whole() {
    let forward = |opened: &Opened, run: &Run| {
        for event in opened.events() {
            run.handle(event);
        }
    };
    let enter = |opened: &Opened, run: &mut Run| {
        opened.clear_focus();
        let button = opened.control("Change game folder").edges;
        opened
            .headless
            .click((button.left + 40.0, button.centre().1));
        forward(opened, run);
        opened.display(&run.until("the box", |screen| {
            matches!(screen.folder, Slot::Typing { .. })
        }));
        opened.headless.press(Key::Return);
        forward(opened, run);
    };
    let checked = |run: &mut Run| {
        run.until("the kept folder", |screen| {
            screen.folder.path().is_some() && screen.stage != Stage::Checking
        })
    };

    let home = Home::new("typed-again");
    let mut kept = Settings::default();
    kept.game_folder = Some(home.game_folder("box/twin"));
    kept.save(&home.folders().config).expect("keep the folder");
    home.exe("box/twin/game.exe");
    home.exe("box/twin/bin/game.exe");
    let mut run = Run::start(&home, &FakeCheck::default());
    let opened = Opened::new(&checked(&mut run), SIZES[0]);
    enter(&opened, &mut run);
    let list = run.until("the list", |screen| {
        matches!(screen.exe, Slot::Several { .. })
    });

    fs::remove_file(home.games.join("box/twin/bin/game.exe")).expect("remove the second exe");
    opened.display(&list);
    enter(&opened, &mut run);
    let whole = run.until("the only exe", |screen| screen.exe.path().is_some());
    assert_eq!(whole.folder.path(), kept.game_folder.as_deref());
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

/// U7: a typed game path that is refused keeps what was typed and its reason in the box, while
/// the saved folder and exe stay what Play uses and the page names the folder, until a good path
/// takes their place.
#[test]
fn a_refused_typed_game_path_keeps_the_saved_game() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (width, height) in SIZES {
        let home = Home::new(&format!("refused-path-{width}"));
        let saved = home.game_folder("earlier/box/game");
        let exe = home.exe("earlier/box/game/game.exe");
        let mut kept = Settings::default();
        kept.game_folder = Some(saved.clone());
        kept.game_exe = Some(exe.clone());
        kept.save(&home.folders().config)
            .expect("keep the saved game");
        let mut run = Run::start(&home, &FakeCheck::default());
        let found = run.until("the saved game", |screen| screen.stage == Stage::Ready);

        opened.headless.resize(width, height);
        opened.display(&found);
        opened.clear_focus();
        let button = opened.control("Change game folder").edges;
        opened.headless.click(button.centre());
        let events = opened.events();
        assert_eq!(events, [Event::ChooseFolder]);
        for event in events {
            run.handle(event);
        }
        let typing = run.until("the box", |screen| {
            matches!(screen.folder, Slot::Typing { .. })
        });
        opened.display(&typing);
        assert_eq!(opened.focused().as_deref(), Some("Game folder path"));
        opened.headless.type_text("/mnt/games/absent");
        opened.headless.press(Key::Return);
        let events = opened.events();
        assert_eq!(
            events,
            [Event::Typed(Which::Folder, "/mnt/games/absent".into())]
        );
        for event in events {
            run.handle(event);
        }

        let refused = run.until("the refusal", |screen| {
            matches!(screen.folder, Slot::Refused { .. })
        });
        assert_eq!(
            refused.folder,
            Slot::Refused {
                path: Some("/mnt/games/absent".into()),
                sentence: "folder not found.".to_owned(),
                kept: Some(saved.clone()),
            }
        );
        assert_eq!(refused.folder.path(), Some(saved.as_path()));
        assert_eq!(refused.exe.path(), Some(exe.as_path()));
        assert_eq!(refused.stage, Stage::Ready);
        opened.display(&refused);
        assert_eq!(opened.text("/mnt/games/absent").text, "/mnt/games/absent");
        let note = opened.text(&format!(
            "folder not found. Play still uses {}.",
            saved.display()
        ));
        assert!(!note.is_cut && !note.is_clipped, "{note:?}");
        assert!(
            opened.control("Play").enabled,
            "Play left the saved game off"
        );
        let settings = home.settings();
        assert_eq!(
            (settings.game_folder, settings.game_exe),
            (Some(saved), Some(exe))
        );
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        opened
            .headless
            .picture(width, height)
            .write(&dir.join(format!("refused-path-saved-{width}x{height}.ppm")));

        // A good path takes the refused one's place and the saved one's.
        let good = home.game_folder("new/box/game");
        let good_exe = home.exe("new/box/game/game.exe");
        let button = opened.control("Change game folder").edges;
        opened.headless.click(button.centre());
        let events = opened.events();
        assert_eq!(events, [Event::ChooseFolder]);
        for event in events {
            run.handle(event);
        }
        let typing = run.until("the box again", |screen| {
            matches!(screen.folder, Slot::Typing { .. })
        });
        opened.display(&typing);
        assert_eq!(opened.field("Game folder path").value, "/mnt/games/absent");
        opened.headless.press(Key::Backspace);
        opened.headless.type_text(&good.display().to_string());
        opened.headless.press(Key::Return);
        let events = opened.events();
        assert_eq!(events, [Event::Typed(Which::Folder, good.clone())]);
        for event in events {
            run.handle(event);
        }
        let filled = run.until("the good game", |screen| {
            matches!(screen.folder, Slot::Filled { .. })
                && matches!(screen.exe, Slot::Filled { .. })
        });
        assert_eq!(
            filled.folder,
            Slot::Filled {
                path: good.clone(),
                origin: Origin::Chosen,
            }
        );
        assert_eq!(
            filled.exe,
            Slot::Filled {
                path: good_exe.clone(),
                origin: Origin::FoundInside,
            }
        );
        let settings = home.settings();
        assert_eq!(
            (settings.game_folder, settings.game_exe),
            (Some(good), Some(good_exe))
        );
    }
}

/// F3: Enter on the path a refused box shows searches again, and finds the game once it is there.
#[test]
fn enter_on_the_refused_path_searches_again() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (width, height) in SIZES {
        let home = Home::new(&format!("refused-enters-{width}"));
        let saved = home.game_folder("earlier/box/game");
        let exe = home.exe("earlier/box/game/game.exe");
        let mut kept = Settings::default();
        kept.game_folder = Some(saved.clone());
        kept.game_exe = Some(exe);
        kept.save(&home.folders().config)
            .expect("keep the saved game");
        let mut run = Run::start(&home, &FakeCheck::default());
        let found = run.until("the saved game", |screen| screen.stage == Stage::Ready);
        let missing = home.games.join("new/box/absent");

        let open_box = |opened: &Opened, run: &mut Run, screen: &Screen| {
            opened.headless.resize(width, height);
            opened.display(screen);
            opened.clear_focus();
            let button = opened.control("Change game folder").edges;
            opened
                .headless
                .click((button.left + 40.0, button.centre().1));
            let events = opened.events();
            assert_eq!(events, [Event::ChooseFolder]);
            for event in events {
                run.handle(event);
            }
            run.until("the box", |screen| {
                matches!(screen.folder, Slot::Typing { .. })
            })
        };

        let typing = open_box(&opened, &mut run, &found);
        opened.display(&typing);
        assert_eq!(opened.focused().as_deref(), Some("Game folder path"));
        opened.headless.press(Key::Backspace);
        opened.headless.type_text(&missing.display().to_string());
        opened.headless.press(Key::Return);
        let events = opened.events();
        assert_eq!(events, [Event::Typed(Which::Folder, missing.clone())]);
        for event in events {
            run.handle(event);
        }
        let refused = run.until("the refusal", |screen| {
            matches!(screen.folder, Slot::Refused { .. })
        });
        assert!(matches!(
            &refused.folder,
            Slot::Refused { kept: Some(kept), .. } if kept == &saved
        ));

        let typing = open_box(&opened, &mut run, &refused);
        opened.display(&typing);
        assert_eq!(
            opened.field("Game folder path").value,
            missing.display().to_string()
        );
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        opened
            .headless
            .picture(width, height)
            .write(&dir.join(format!("refused-path-box-{width}x{height}.ppm")));

        opened.display(&typing);
        // A path longer than its box stands left of it, and the box shows its end.
        let field = opened.field("Game folder path").edges;
        opened.headless.click((field.right - 4.0, field.centre().1));
        assert_eq!(opened.focused().as_deref(), Some("Game folder path"));
        home.game_folder("new/box/absent");
        home.exe("new/box/absent/game.exe");
        opened.headless.press(Key::Return);
        let events = opened.events();
        assert_eq!(events, [Event::Typed(Which::Folder, missing.clone())]);
        for event in events {
            run.handle(event);
        }
        let filled = run.until("the game found", |screen| {
            screen.folder.path() == Some(missing.as_path())
        });
        assert!(matches!(filled.folder, Slot::Filled { .. }));
    }
}

/// F3: a folder whose config cannot be read shows why beside the refused path and names the game
/// Play keeps.
#[test]
fn a_refused_config_keeps_the_saved_game_shown() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    let opened = Opened::new(&screens::found(), SIZES[0]);
    let saved = Path::new(FOLDER);
    let bad = Path::new("/mnt/games/broken-game");
    let sentence = "Can't read the game's config file.";
    for (width, height) in SIZES {
        let mut screen = screens::found();
        screen.folder = Slot::Refused {
            path: Some(bad.to_path_buf()),
            sentence: sentence.to_owned(),
            kept: Some(saved.to_path_buf()),
        };
        opened.headless.resize(width, height);
        opened.display(&screen);
        let note = opened.text(&format!("{sentence} Play still uses {}.", saved.display()));
        assert!(!note.is_cut && !note.is_clipped, "{note:?}");
        assert!(opened.control("Play").enabled);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        opened
            .headless
            .picture(width, height)
            .write(&dir.join(format!("refused-config-saved-{width}x{height}.ppm")));
    }
}
