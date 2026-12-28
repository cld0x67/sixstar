use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sixstar::ui::{Event, Match, Origin, Screen, Slot, Which};
use slint::platform::Key;

use crate::common::screens::{self, SIZES, filled};
use crate::common::tree::{DrawnText, Edges};
use crate::opened::Opened;

const SHORT: &str = "/mnt/games/my-game-exe/game.exe";
/// Where a line of a tip may break, and where it may not; neither takes room.
const BREAK: char = '\u{200b}';
const HOLD: char = '\u{2060}';

fn with_exe(path: impl Into<PathBuf>) -> Screen {
    Screen {
        exe: filled(path.into(), Origin::FoundBeside),
        ..screens::found()
    }
}

/// 400 characters that end in `/game.exe`.
pub(crate) fn long_path() -> String {
    let path = format!(
        "/mnt/{}/game.exe",
        "0123456789/abcdefgh/".repeat(19) + "012345"
    );
    assert_eq!(path.chars().count(), 400);
    path
}

/// The text that shows the exe's path inside its field.
fn path_text(opened: &Opened) -> DrawnText {
    let field = opened.control("Change game exe").edges;
    let texts: Vec<DrawnText> = opened
        .texts()
        .into_iter()
        .filter(|text| !text.text.is_empty() && field.contains(text.edges))
        .collect();
    let [text] = texts
        .try_into()
        .unwrap_or_else(|texts| panic!("not one text: {texts:?}"));
    text
}

/// The words of the tip that shows, without the marks for its line breaks, and its box.
fn tip(opened: &Opened) -> Option<(String, Edges)> {
    let edges = opened.tip()?;
    let words = opened.words().pop()?;
    let plain = words.replace([BREAK, HOLD], "").replace('\u{a0}', " ");
    Some((plain, edges))
}

/// The tip says `path` whole, right under `part`, from its left edge and no wider than it, inside
/// the window.
fn assert_whole_under(
    opened: &Opened,
    path: &str,
    part: Edges,
    (width, height): (u16, u16),
    what: &str,
) {
    let (words, edges) = tip(opened).unwrap_or_else(|| panic!("{what}: no tip"));
    assert_eq!(words, path, "{what}");
    let drawn = opened.texts().pop().expect("the tip's words");
    assert!(!drawn.is_cut && !drawn.is_clipped, "{what}: {drawn:?}");
    assert!(
        part.bottom < edges.top || edges.bottom < part.top,
        "{what}: {edges:?} over its own {part:?}"
    );
    assert_eq!(edges.left, part.left.round(), "{what}");
    assert!(
        edges.right <= part.right.max(part.left + 280.0) + 1.0
            && edges.right <= f32::from(width)
            && edges.top >= 0.0
            && edges.bottom <= f32::from(height),
        "{what}: {edges:?} for {part:?}"
    );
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
        let row = path_text(&opened);
        let field = opened.control("Change game exe").edges;
        let others = opened.texts().len();

        for (what, path, last_part) in &cases {
            opened.display(&with_exe(path));
            let what = format!("{what} at {width}x{height}");
            let drawn = path_text(&opened);
            let (start, end) = drawn
                .text
                .split_once('\u{2026}')
                .unwrap_or_else(|| panic!("{what}: nothing left out: {drawn:?}"));
            assert_eq!(end, *last_part, "{what}");
            assert!(
                path.starts_with(start) && !start.is_empty(),
                "{what}: {drawn:?}"
            );
            assert!(!drawn.is_cut && !drawn.is_clipped, "{what}: {drawn:?}");
            assert_eq!(drawn.edges.left, row.edges.left, "{what}");
            assert_eq!(
                (drawn.edges.top, drawn.edges.bottom),
                (row.edges.top, row.edges.bottom),
                "{what}"
            );
            // The next letter would not have had room: 24 px are kept for the widest one here.
            let unused = field.right - 52.0 - drawn.ink.right;
            assert!((0.0..=24.0).contains(&unused), "{what}: {unused} px unused");
            assert_eq!(opened.texts().len(), others, "{what}");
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
    let row = path_text(&opened);
    for (bytes, shown) in cases {
        opened.display(&with_exe(OsString::from_vec(bytes)));
        let drawn = path_text(&opened);
        assert_eq!(drawn.text, shown);
        assert_eq!(
            (drawn.edges.left, drawn.edges.top, drawn.edges.bottom),
            (row.edges.left, row.edges.top, row.edges.bottom),
            "{shown}"
        );
        opened.assert_tidy(shown);
    }
}

/// A path that its field cuts is whole in the tip under the field: once the pointer rested there,
/// at once for the keyboard, and gone the moment the pointer leaves.
#[test]
fn a_cut_path_is_whole_in_the_tip_under_its_field() {
    let path = long_path();
    let opened = Opened::new(&with_exe(&path), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let field = opened.control("Change game exe").edges;
        let shown = path_text(&opened);

        // The check beside the chevron has words of its own, at the field's place.
        let found = "Found automatically.";
        for (at, words) in [
            (shown.edges.centre(), path.as_str()),
            ((field.right - 40.0, field.centre().1), found),
            ((field.left + 3.0, field.top + 3.0), path.as_str()),
        ] {
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
            opened.headless.point_at(at);
            opened.headless.advance(Duration::from_millis(300));
            assert_eq!(tip(&opened), None, "{what}: a tip after 300 ms at {at:?}");
            opened.headless.advance(Duration::from_millis(200));
            let (said, edges) = tip(&opened).unwrap_or_else(|| panic!("{what}: no tip"));
            assert_eq!(said, words, "{what}");
            assert!(edges.top > field.bottom, "{what}: {edges:?} for {field:?}");
            assert_eq!(
                edges.left,
                field.left.round(),
                "{what}: the tip does not start at the slot's left edge: {edges:?} for {field:?}"
            );
            assert_eq!(
                path_text(&opened).text,
                shown.text,
                "{what}: the field changed"
            );
        }
        opened.headless.point_at((1.0, 1.0));
        assert_eq!(tip(&opened), None, "{what}: a tip after the pointer left");

        opened.tab_to("Change game folder");
        assert_eq!(tip(&opened), None, "{what}: a tip for a path that fits");
        opened.headless.press(Key::Tab);
        assert_whole_under(&opened, &path, field, (width, height), &what);
        opened.headless.press(Key::Tab);
        assert_eq!(tip(&opened), None, "{what}: a tip after the keyboard left");
    }
    // A screen reader gets the path itself, without marks for the lines.
    let field = opened.control("Change game exe");
    assert_eq!(field.description, path);
}

/// The longest path Linux opens has 4095 bytes. Its tip ends in dots inside the smallest window.
#[test]
fn the_longest_path_stays_in_the_window() {
    let path = "/0123456789/abcde".repeat(240) + "/game-01234.exe";
    assert_eq!(path.len(), 4095);
    let opened = Opened::new(&with_exe(&path), (760, 560));
    opened.headless.point_at(path_text(&opened).edges.centre());
    opened.settle();
    let window = Edges {
        left: 0.0,
        top: 0.0,
        right: 760.0,
        bottom: 560.0,
    };
    let (_, edges) = tip(&opened).expect("the tip");
    assert!(window.contains(edges), "{edges:?}");
    for text in opened.texts() {
        assert!(window.contains(text.edges), "{text:?}");
    }
}

/// T2: a resize under a pointer resting on a still-cut path hides the tip, and it comes back at
/// the new place after the usual 400 ms of rest.
#[test]
fn a_resize_under_the_resting_pointer_brings_the_tip_back_after_a_rest() {
    let path = long_path();
    let opened = Opened::new(&with_exe(&path), SIZES[0]);
    let at = path_text(&opened).edges.centre();
    opened.headless.point_at(at);
    opened.headless.advance(Duration::from_millis(450));
    assert!(
        tip(&opened).is_some(),
        "no tip under the pointer before the resize"
    );
    // Ten pixels wider, with the pointer resting on the still-cut field.
    opened.headless.resize(1010, 680);
    opened.headless.advance(Duration::from_millis(300));
    assert_eq!(tip(&opened), None, "a tip before the rest was over");
    opened.headless.advance(Duration::from_millis(150));
    let field = opened.control("Change game exe").edges;
    assert!(
        field.left <= at.0 && at.0 <= field.right && field.top <= at.1 && at.1 <= field.bottom,
        "the pointer left the field: {at:?} in {field:?}"
    );
    assert_whole_under(&opened, &path, field, (1010, 680), "after the resize");
}

/// T17: a tip that only stands there wakes the window for nothing.
#[test]
fn a_standing_tip_wakes_the_window_for_nothing() {
    let path = long_path();
    let opened = Opened::new(&with_exe(&path), SIZES[0]);
    opened.headless.point_at(path_text(&opened).edges.centre());
    opened.headless.advance(Duration::from_millis(450));
    assert!(tip(&opened).is_some(), "no tip under the resting pointer");
    assert_eq!(
        slint::platform::duration_until_next_timer_update(),
        None,
        "a timer wakes the window while the tip only stands"
    );
}

/// Where a list's paths start: long enough that no row of either size shows past it.
const DRIVE: &str = "/run/media/someone/Games Drive/Collected Copies Sorted By Date Of Copying";

/// Paths of a list, each with how it is shown: three that differ only in their middle, one of
/// non-ASCII letters and bytes that are not UTF-8, and one of 400 characters.
fn far_apart(which: Which) -> Vec<(OsString, String)> {
    let end = match which {
        Which::Folder => "/Game Folder",
        Which::Exe => "/Game Folder/game.exe",
    };
    let mut paths: Vec<(OsString, String)> = [
        "old copy from last year",
        "new copy from this week",
        "a copy on the backup disk",
    ]
    .into_iter()
    .map(|part| {
        let path = format!("{DRIVE}/{part}{end}");
        (path.clone().into(), path)
    })
    .collect();
    let mut bytes = format!("{DRIVE}/Übungsstücke ").into_bytes();
    bytes.extend(b"\xFF");
    bytes.extend(format!(" Žluťoučký kůň{end}").into_bytes());
    paths.push((
        OsString::from_vec(bytes),
        format!("{DRIVE}/Übungsstücke \u{fffd} Žluťoučký kůň{end}"),
    ));
    let filler: String = "0123456789/abcdefgh/"
        .chars()
        .cycle()
        .take(400 - "/mnt/".len() - end.len())
        .collect();
    let long = format!("/mnt/{filler}{end}");
    assert_eq!(long.chars().count(), 400);
    assert!(!long.contains("//"), "{long}");
    paths.push((long.clone().into(), long));
    paths
}

fn list_of(which: Which, paths: &[(OsString, String)]) -> (Screen, &'static str) {
    let matches = paths
        .iter()
        .map(|(path, _)| Match {
            path: PathBuf::from(path),
            origin: match which {
                Which::Folder => None,
                Which::Exe => Some(Origin::FoundInside),
            },
        })
        .collect();
    match which {
        Which::Folder => (
            Screen {
                folder: Slot::Several {
                    path: Some(PathBuf::from("/mnt/games")),
                    sentence: "Multiple game folders found.".to_owned(),
                    matches,
                },
                ..Screen::default()
            },
            "Change game folder",
        ),
        Which::Exe => (
            Screen {
                folder: filled("/mnt/games", Origin::Chosen),
                exe: Slot::Several {
                    path: None,
                    sentence: "Multiple exes found.".to_owned(),
                    matches,
                },
                ..Screen::default()
            },
            "Choose game exe",
        ),
    }
}

/// Paths that end alike are told apart in their list without a second look, and each is whole in
/// the tip under its row, for the pointer and for the keyboard.
#[test]
fn listed_paths_that_end_alike_are_told_apart_and_whole_in_a_tip() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("paths");
    fs::create_dir_all(&dir).expect("create the picture folder");
    let opened = Opened::new(&Screen::default(), SIZES[0]);
    for which in [Which::Folder, Which::Exe] {
        let paths = far_apart(which);
        let (screen, before) = list_of(which, &paths);
        for (width, height) in SIZES {
            let size = format!("{which:?} list at {width}x{height}");
            opened.headless.resize(width, height);
            opened.display(&Screen::default());
            opened.display(&screen);

            let short_forms: Vec<String> = opened
                .words()
                .into_iter()
                .filter(|words| words.contains('\u{2026}'))
                .collect();
            let different: BTreeSet<&String> = short_forms.iter().collect();
            assert!(
                short_forms.len() >= 3 && different.len() == short_forms.len(),
                "{size}: {short_forms:?}"
            );
            for part in ["old copy from last year", "new copy from this week"] {
                assert!(
                    short_forms.iter().any(|words| words.contains(part)),
                    "{size}: {part} left out: {short_forms:?}"
                );
            }

            for (index, (_, shown)) in paths.iter().enumerate() {
                let what = format!("{size}, row {index}");
                opened.headless.point_at((1.0, 1.0));
                opened.clear_focus();
                opened.tab_to(before);
                for _ in 0..=index {
                    opened.headless.press(Key::Tab);
                    opened.settle();
                }
                assert_eq!(opened.focused().as_deref(), Some(shown.as_str()), "{what}");
                let row = opened.control(shown).edges;
                assert_whole_under(&opened, shown, row, (width, height), &what);
                opened.headless.picture(width, height).write(
                    &dir.join(
                        format!("listed-{which:?}-{index}-{width}x{height}.ppm").to_lowercase(),
                    ),
                );

                opened.clear_focus();
                opened.headless.point_at(row.centre());
                opened.settle();
                assert_whole_under(&opened, shown, row, (width, height), &what);
                opened.headless.click(row.centre());
                assert_eq!(opened.events(), [Event::PickMatch(which, index)], "{what}");
            }
        }
    }
}

/// The newest tip shows, and once it goes, the one the pointer or the keyboard still stands on. One
/// whose row the list's box leaves out goes with the row while the window keeps its size.
#[test]
fn the_newest_tip_shows_and_gives_way_to_the_one_before() {
    let paths = far_apart(Which::Folder);
    let (screen, before) = list_of(Which::Folder, &paths);
    let row = |index: usize| paths[index].1.as_str();
    let opened = Opened::new(&screen, SIZES[0]);
    let shown = || tip(&opened).map(|(words, _)| words);

    opened
        .headless
        .point_at(opened.control(row(0)).edges.centre());
    opened.settle();
    assert_eq!(shown().as_deref(), Some(row(0)), "under the pointer");
    opened.tab_to(before);
    for _ in 0..2 {
        opened.headless.press(Key::Tab);
        opened.settle();
    }
    assert_eq!(opened.focused().as_deref(), Some(row(1)));
    assert_eq!(
        shown().as_deref(),
        Some(row(1)),
        "the keyboard came after the pointer"
    );
    opened
        .headless
        .point_at(opened.control(row(2)).edges.centre());
    opened.settle();
    assert_eq!(
        shown().as_deref(),
        Some(row(2)),
        "the pointer came after the keyboard"
    );
    opened.headless.point_at((1.0, 1.0));
    assert_eq!(shown().as_deref(), Some(row(1)), "the pointer left");

    // The list scrolls under a standing tip while the window keeps its size: the row the pointer
    // still stands on leaves the box, and a row still in the box keeps its tip.
    opened.clear_focus();
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    let top_row = opened.control(row(0)).edges;
    let near_top = (top_row.centre().0, top_row.top + 0.5);
    opened.headless.point_at(near_top);
    opened.settle();
    assert_eq!(shown().as_deref(), Some(row(0)), "on the row's top");
    opened.headless.scroll(near_top, -35.0);
    assert_eq!(
        shown(),
        None,
        "the row the pointer still stands on left the box"
    );
    opened
        .headless
        .point_at(opened.control(row(1)).edges.centre());
    opened.settle();
    assert_eq!(
        shown().as_deref(),
        Some(row(1)),
        "a row still in the box keeps its tip"
    );
}
