use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

use sixstar::ui::{Origin, Screen};
use slint::platform::Key;

use crate::common::screens::{self, SIZES, filled};
use crate::common::tree::{DrawnText, Edges};
use crate::opened::Opened;

const SHORT: &str = "/mnt/games/my-game-exe/game.exe";

fn with_exe(path: impl Into<PathBuf>) -> Screen {
    Screen {
        exe: filled(path.into(), Origin::FoundBeside),
        ..screens::found()
    }
}

/// 400 characters that end in `/game.exe`.
fn long_path() -> String {
    let path = format!(
        "/mnt/{}/game.exe",
        "0123456789/abcdefgh/".repeat(19) + "012345"
    );
    assert_eq!(path.chars().count(), 400);
    path
}

/// The texts that show the path: they stand between the row's title and its note.
fn path_texts(opened: &Opened) -> Vec<DrawnText> {
    let texts = opened.texts();
    let after = |text: &str| {
        let at = texts.iter().position(|drawn| drawn.text == text);
        at.expect("a text of the row")
    };
    texts[after("Game exe") + 1..after("Found beside your game folder.")].to_vec()
}

#[test]
fn long_path_loses_its_middle_and_keeps_its_last_part() {
    let long_name = "a-game-with-a-very-long-name-that-no-row-has-room-for-at-all.exe";
    let cases = [
        ("400 characters", long_path(), "/game.exe"),
        (
            "long name",
            format!("/mnt/games/{long_name}"),
            "for-at-all.exe",
        ),
        (
            "name of wide letters",
            format!("/mnt/games/{}.exe", "漢".repeat(40)),
            "漢漢漢漢漢漢漢漢漢漢.exe",
        ),
        (
            "non-ASCII letters",
            format!(
                "/mnt/{}/spiel-größe.exe",
                "Übungsstücke/Žluťoučký kůň/".repeat(4)
            ),
            "/spiel-größe.exe",
        ),
        (
            "trailing slash",
            format!("/mnt/{}/game/", "long-folder-name/".repeat(5)),
            "/game/",
        ),
    ];
    let opened = Opened::new(&with_exe(SHORT), SIZES[0]);
    for (width, height) in SIZES {
        opened.display(&with_exe(SHORT));
        opened.headless.resize(width, height);
        let [row] = path_texts(&opened).try_into().expect("one text");
        let button = opened.control("Change game exe").edges;
        let others = opened.texts().len();

        for (what, path, last_part) in &cases {
            opened.display(&with_exe(path));
            let what = format!("{what} at {width}x{height}");
            let [start, end] = path_texts(&opened)
                .try_into()
                .unwrap_or_else(|texts| panic!("{what}: not two texts: {texts:?}"));
            assert_eq!(end.text, *last_part, "{what}");
            assert!(!end.is_cut, "{what}: {end:?}");
            assert!(
                path.starts_with(&start.text) && start.edges.right - start.edges.left >= 39.0,
                "{what}: {start:?}"
            );
            assert_eq!(start.edges.right, end.edges.left, "{what}");
            assert_eq!(start.edges.left, row.edges.left, "{what}");
            assert_eq!(
                (start.edges.top, start.edges.bottom),
                (row.edges.top, row.edges.bottom),
                "{what}"
            );
            assert!(end.edges.right <= button.left - 19.0, "{what}: {end:?}");
            assert_eq!(opened.texts().len(), others + 1, "{what}");
        }
    }
}

#[test]
fn path_with_unprintable_bytes_stays_on_its_line() {
    let cases = [
        (
            b"/mnt/ga\xFFmes/\xC3/game.exe".to_vec(),
            "/mnt/ga\u{fffd}mes/\u{fffd}/game.exe",
        ),
        (
            b"/mnt/ga\nmes\x1B/game.exe".to_vec(),
            "/mnt/ga\u{fffd}mes\u{fffd}/game.exe",
        ),
        (b"/".to_vec(), "/"),
        (b"game.exe".to_vec(), "game.exe"),
    ];
    let opened = Opened::new(&with_exe(SHORT), SIZES[0]);
    let [row] = path_texts(&opened).try_into().expect("one text");
    for (bytes, shown) in cases {
        opened.display(&with_exe(OsString::from_vec(bytes)));
        let [drawn] = path_texts(&opened).try_into().expect("one text");
        assert_eq!(drawn.text, shown);
        assert_eq!(
            (drawn.edges.left, drawn.edges.top, drawn.edges.bottom),
            (row.edges.left, row.edges.top, row.edges.bottom),
            "{shown}"
        );
        opened.assert_tidy(shown);
    }
}

#[test]
fn whole_path_shows_under_the_pointer_and_for_the_keyboard() {
    let path = long_path();
    let opened = Opened::new(&with_exe(&path), SIZES[0]);
    let is_shown = || opened.words().contains(&path);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        assert!(!is_shown(), "shown without being asked for");

        let [start, end] = path_texts(&opened).try_into().expect("two texts");
        let pointer = start.edges.centre();
        opened.headless.point_at(pointer);
        let whole = opened.text(&path);
        assert!(!whole.is_cut, "{width}x{height}: {whole:?}");
        // It unfolds where the short form stands: beside the row's button and over both of its
        // lines, with the note again at its end.
        assert_eq!(
            (whole.edges.left, whole.edges.top, whole.edges.right),
            (start.edges.left, start.edges.top, end.edges.right),
            "{width}x{height}"
        );
        let notes: Vec<DrawnText> = opened
            .texts()
            .into_iter()
            .filter(|drawn| drawn.text == "Found beside your game folder.")
            .collect();
        let [covered, again] = notes.try_into().expect("the note twice");
        assert!(covered.edges.top < whole.edges.bottom, "{covered:?}");
        assert_eq!(
            (again.edges.left, again.edges.top),
            (whole.edges.left, whole.edges.bottom),
            "{width}x{height}"
        );
        assert!(again.edges.bottom <= f32::from(height));
        opened.headless.point_at((pointer.0 + 1.0, pointer.1));
        assert!(is_shown(), "gone while the pointer is still on the path");

        opened.headless.point_at((1.0, 1.0));
        assert!(!is_shown(), "still shown after the pointer left");

        opened.clear_focus();
        opened.headless.press(Key::Tab);
        assert!(!is_shown(), "shown for the other row");
        opened.headless.press(Key::Tab);
        assert!(is_shown(), "not shown for the keyboard");
        let play = opened.control("Play").edges;
        assert!(opened.text(&path).edges.overlaps(play), "nothing to cover");
        opened.headless.click((play.left + 30.0, play.top + 5.0));
        assert_eq!(opened.events(), [], "pressed a control it covers");
        opened.headless.press(Key::Tab);
        assert!(!is_shown(), "still shown after the keyboard left");
    }

    // A screen reader gets it without asking.
    assert!(opened.nodes().iter().any(|node| node.name == path));
}

#[test]
fn whole_path_never_leaves_the_window() {
    // The longest path Linux opens has 4095 bytes.
    let path = "/0123456789/abcde".repeat(240) + "/game-01234.exe";
    assert_eq!(path.len(), 4095);
    let opened = Opened::new(&with_exe(&path), (760, 560));
    opened
        .headless
        .point_at(path_texts(&opened)[0].edges.centre());
    let window = Edges {
        left: 0.0,
        top: 0.0,
        right: 760.0,
        bottom: 560.0,
    };
    for text in opened.texts() {
        assert!(window.contains(text.edges), "{text:?}");
    }
}

#[test]
fn short_path_needs_no_second_look() {
    let opened = Opened::new(&with_exe(SHORT), SIZES[0]);
    opened
        .headless
        .point_at(path_texts(&opened)[0].edges.centre());
    opened.headless.press(Key::Tab);
    opened.headless.press(Key::Tab);
    opened.text(SHORT);
}
