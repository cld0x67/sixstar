use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use sixstar::ui::{Event, Match, Origin, Readiness, Screen, Slot, Which};
use slint::platform::Key;

use crate::common::screens::{self, SIZES, filled};
use crate::common::tree::{DrawnText, Edges, drawn_over, painted, scroll_boxes};
use crate::opened::Opened;

const SHORT: &str = "/mnt/games/my-game-exe/game.exe";

/// The keyboard's ring.
const WHITE: [u8; 3] = [0xF9; 3];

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
        opened.tab_to("Change game folder");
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
fn whole_path_with_no_room_below_its_row_moves_up_instead_of_losing_its_end() {
    let path = format!("/mnt{}/game.exe", "/0123456789/abcdefgh".repeat(34));
    let opened = Opened::new(&with_exe(&path), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let [start, _] = path_texts(&opened).try_into().expect("two texts");
        opened.headless.point_at(start.edges.centre());
        opened.settle();
        let what = format!("{width}x{height}");
        let whole = assert_drawn_whole(&opened, &path, (width, height), &what);
        // At the small size the window ends before the box would.
        if (width, height) == SIZES[1] {
            assert!(whole.edges.top < start.edges.top, "{what}: {whole:?}");
        }
    }
}

/// The whole path is read over the stars at the page's bottom, which never paint across it.
#[test]
fn whole_path_reads_over_the_stars() {
    let path = format!("/mnt{}/game.exe", "/0123456789/abcdefgh".repeat(34));
    let mut screen = with_exe(&path);
    screen.ready = Readiness {
        checked: true,
        have: 100,
        total: 100,
    };
    let opened = Opened::new(&screen, (760, 560));
    let [start, _] = path_texts(&opened).try_into().expect("two texts");
    opened.headless.point_at(start.edges.centre());
    opened.settle();
    let whole = opened.text(&path);
    let box_of_path = box_of(&opened, &whole);
    let stars = opened.stars().edges;
    assert!(
        box_of_path.overlaps(stars),
        "the path's box {box_of_path:?} does not reach the stars {stars:?}"
    );
    let picture = opened.headless.picture(760, 560);
    for y in box_of_path.top as usize..(box_of_path.bottom as usize).min(stars.bottom as usize) {
        for x in box_of_path.left as usize..box_of_path.right as usize {
            assert_ne!(
                picture.pixel(x, y),
                [0xFD, 0x8A, 0xB4],
                "a filled star is drawn over the whole path at {x},{y}"
            );
        }
    }
}

/// Where a list's paths start: long enough that no row of either size shows past it.
const DRIVE: &str = "/run/media/someone/Games Drive/Collected Copies Sorted By Date Of Copying";

/// Paths of a list, each with the part that tells it from the others: three that differ only in
/// their middle, one of non-ASCII letters and bytes that are not UTF-8, one of 400 characters, and
/// last one too long to unfold below its row at the small size.
fn far_apart(which: Which) -> Vec<(OsString, String, String)> {
    let end = match which {
        Which::Folder => "/Game Folder",
        Which::Exe => "/Game Folder/game.exe",
    };
    let mut paths: Vec<(OsString, String, String)> = [
        "old copy from last year",
        "new copy from this week",
        "a copy on the backup disk",
    ]
    .into_iter()
    .map(|part| {
        let path = format!("{DRIVE}/{part}{end}");
        (path.clone().into(), path, part.to_owned())
    })
    .collect();
    let mut bytes = format!("{DRIVE}/Übungsstücke ").into_bytes();
    bytes.extend(b"\xFF");
    bytes.extend(format!(" Žluťoučký kůň{end}").into_bytes());
    paths.push((
        OsString::from_vec(bytes),
        format!("{DRIVE}/Übungsstücke \u{fffd} Žluťoučký kůň{end}"),
        "Übungsstücke \u{fffd} Žluťoučký kůň".to_owned(),
    ));
    for length in [400, 700] {
        let filler: String = "0123456789/abcdefgh/"
            .chars()
            .cycle()
            .take(length - "/mnt/".len() - end.len())
            .collect();
        let long = format!("/mnt/{filler}{end}");
        assert_eq!(long.chars().count(), length);
        assert!(!long.contains("//"), "{long}");
        paths.push((long.clone().into(), long.clone(), long));
    }
    paths
}

fn list_of(which: Which, paths: &[(OsString, String, String)]) -> (Screen, &'static str) {
    let matches = paths
        .iter()
        .map(|(path, _, _)| Match {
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
                    path: Some(PathBuf::from(DRIVE)),
                    sentence: "Several folders in here hold the game's files. Pick one from the \
                               list."
                        .to_owned(),
                    matches,
                },
                ..Screen::default()
            },
            "Change game folder",
        ),
        Which::Exe => (
            Screen {
                folder: filled(DRIVE, Origin::Chosen),
                exe: Slot::Several {
                    path: None,
                    sentence: "Several files here could be the game's exe. Pick one from the list."
                        .to_owned(),
                    matches,
                },
                ..Screen::default()
            },
            "Choose exe",
        ),
    }
}

/// The whole path is drawn in one text on top of everything else, inside the window, and nothing
/// cuts any of it off.
fn assert_drawn_whole(
    opened: &Opened,
    path: &str,
    (width, height): (u16, u16),
    what: &str,
) -> DrawnText {
    let whole = opened.text(path);
    assert!(!whole.is_cut && !whole.is_clipped, "{what}: cut: {whole:?}");
    let window = Edges {
        left: 0.0,
        top: 0.0,
        right: f32::from(width),
        bottom: f32::from(height),
    };
    assert!(
        window.contains(whole.edges),
        "{what}: leaves the window: {whole:?}"
    );
    assert_eq!(
        drawn_over(&opened.window, &whole),
        [],
        "{what}: drawn over {whole:?}"
    );
    whole
}

/// The box the whole path is drawn in: the last shape that paints all around it.
fn box_of(opened: &Opened, whole: &DrawnText) -> Edges {
    painted(&opened.window)
        .into_iter()
        .rev()
        .find(|shape| shape.contains(whole.edges))
        .unwrap_or_else(|| panic!("{whole:?}: in no box"))
}

#[test]
fn each_listed_path_unfolds_whole_under_the_pointer_and_for_the_keyboard() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("paths");
    fs::create_dir_all(&dir).expect("create the picture folder");
    let opened = Opened::new(&Screen::default(), SIZES[0]);
    for which in [Which::Folder, Which::Exe] {
        let paths = far_apart(which);
        let (screen, before) = list_of(which, &paths);
        let note = match which {
            Which::Folder => None,
            Which::Exe => Some("Found in your game folder."),
        };
        for (width, height) in SIZES {
            let size = format!("{which:?} list at {width}x{height}");
            opened.headless.resize(width, height);
            opened.display(&Screen::default());
            opened.display(&screen);

            // Each row shows its path shortened, which leaves out the part that tells it from the
            // others, and none loses the end of its path.
            for (_, shown, part) in &paths {
                assert!(
                    !opened.words().contains(shown),
                    "{size}: {shown} not shortened"
                );
                for text in opened.texts() {
                    assert!(
                        !text.text.contains(part.as_str()) || text.is_cut,
                        "{size}: {part} shown unasked: {text:?}"
                    );
                }
            }

            // A short turn of the wheel leaves the first row half in the list's box, which cuts
            // its letters off: the reading of cut texts sees it.
            let row = opened.control(&paths[0].1).edges;
            let list = scroll_boxes(&opened.window)
                .into_iter()
                .find(|list| list.contains(row))
                .unwrap_or_else(|| panic!("{size}: in no list"));
            opened.headless.scroll(list.centre(), -20.0);
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
            let half: Vec<DrawnText> = opened
                .texts()
                .into_iter()
                .filter(|text| text.edges.overlaps(list) && text.edges.top < list.top)
                .collect();
            assert!(
                !half.is_empty() && half.iter().all(|text| text.is_clipped),
                "{size}: {half:?}"
            );
            opened.display(&Screen::default());
            opened.display(&screen);

            for (index, (_, shown, part)) in paths.iter().enumerate() {
                let what = format!("{size}, row {index}");

                // The keyboard: the row unfolds in the white ring, over the rows it covers.
                opened.clear_focus();
                opened.tab_to(before);
                // A frame after each key, as a person's presses get.
                for _ in 0..=index {
                    opened.headless.press(Key::Tab);
                    opened.settle();
                }
                assert_eq!(opened.focused().as_deref(), Some(shown.as_str()), "{what}");
                let row = opened.control(shown).edges;
                let whole = assert_drawn_whole(&opened, shown, (width, height), &what);
                assert!(whole.text.contains(part.as_str()), "{what}");
                let unfolded = box_of(&opened, &whole);
                if let Some(note) = note {
                    let again = opened
                        .texts()
                        .into_iter()
                        .rev()
                        .find(|text| text.text == note && unfolded.contains(text.edges))
                        .unwrap_or_else(|| panic!("{what}: no note in {unfolded:?}"));
                    assert_eq!(
                        (again.edges.left, again.edges.top),
                        (whole.edges.left, whole.edges.bottom),
                        "{what}"
                    );
                    assert_eq!(drawn_over(&opened.window, &again), [], "{what}");
                }
                let picture = opened.headless.picture(width, height);
                let name = format!("unfolded-{which:?}-{index}-{width}x{height}.ppm");
                picture.write(&dir.join(name.to_lowercase()));
                let (middle, _) = unfolded.centre();
                for y in [unfolded.top + 1.0, (unfolded.bottom - 2.0).ceil()] {
                    assert_eq!(
                        picture.pixel(middle as usize, y as usize),
                        WHITE,
                        "{what}: no ring at {y} around {unfolded:?}"
                    );
                }
                // The last row near the window's bottom: the window ends before the box would.
                if index == paths.len() - 1 && which == Which::Exe && (width, height) == SIZES[1] {
                    assert!(unfolded.top < row.top, "{what}: {unfolded:?} at {row:?}");
                }
                // A click on what it covers presses nothing; Enter still takes the row.
                let x = row.centre().0;
                let covered = if unfolded.bottom > row.bottom + 4.0 {
                    (x, row.bottom + 3.0)
                } else {
                    (x, row.top - 3.0)
                };
                let point = Edges {
                    left: covered.0,
                    top: covered.1,
                    right: covered.0,
                    bottom: covered.1,
                };
                assert!(
                    unfolded.contains(point),
                    "{what}: {covered:?} outside {unfolded:?}"
                );
                opened.headless.click(covered);
                assert_eq!(opened.events(), [], "{what}: pressed a row it covers");
                opened.headless.press(Key::Return);
                assert_eq!(opened.events(), [Event::PickMatch(which, index)], "{what}");

                // The pointer: the row unfolds while the pointer is anywhere on it, without the
                // ring, and folds when the pointer leaves.
                opened.clear_focus();
                opened.headless.point_at((1.0, 1.0));
                opened.settle();
                assert!(!opened.words().contains(shown), "{what}: still unfolded");
                let on_row: Vec<DrawnText> = opened
                    .texts()
                    .into_iter()
                    .filter(|text| text.edges.overlaps(row))
                    .collect();
                for text in &on_row {
                    assert!(row.contains(text.edges), "{what}: leaves its row: {text:?}");
                }
                assert!(
                    on_row.iter().any(|text| {
                        !text.is_cut && text.text.len() > 4 && shown.ends_with(&text.text)
                    }),
                    "{what}: lost its end: {on_row:?}"
                );
                for at in [
                    row.centre(),
                    (row.centre().0 + 1.0, row.centre().1),
                    (row.left + 4.0, row.bottom - 2.0),
                ] {
                    opened.headless.point_at(at);
                    opened.settle();
                    let pointed = format!("{what}, pointer at {at:?}");
                    let whole = assert_drawn_whole(&opened, shown, (width, height), &pointed);
                    let unfolded = box_of(&opened, &whole);
                    let picture = opened.headless.picture(width, height);
                    let name = format!("pointed-{which:?}-{index}-{width}x{height}.ppm");
                    picture.write(&dir.join(name.to_lowercase()));
                    let (middle, _) = unfolded.centre();
                    assert_ne!(
                        picture.pixel(middle as usize, (unfolded.top + 1.0) as usize),
                        WHITE,
                        "{pointed}: a ring for the pointer"
                    );
                }
                opened.headless.click(row.centre());
                assert_eq!(opened.events(), [Event::PickMatch(which, index)], "{what}");
                opened.headless.point_at((1.0, 1.0));
                opened.settle();
                assert!(
                    !opened.words().contains(shown),
                    "{what}: unfolded after the pointer left"
                );
            }
        }
    }
}

#[test]
fn a_still_pointer_gives_way_to_the_keyboard_and_to_a_lower_window() {
    let paths = far_apart(Which::Folder);
    let (screen, before) = list_of(Which::Folder, &paths);
    let row = |index: usize| paths[index].1.as_str();
    let opened = Opened::new(&screen, SIZES[0]);
    let shown = || -> Vec<&str> {
        let words = opened.words();
        paths
            .iter()
            .map(|(_, shown, _)| shown.as_str())
            .filter(|shown| words.iter().any(|word| word == shown))
            .collect()
    };

    // The keyboard came last: its row unfolds, the pointer's folds.
    opened
        .headless
        .point_at(opened.control(row(0)).edges.centre());
    opened.settle();
    assert_eq!(shown(), [row(0)], "under the pointer");
    opened.clear_focus();
    opened.tab_to(before);
    for _ in 0..2 {
        opened.headless.press(Key::Tab);
        opened.settle();
    }
    assert_eq!(opened.focused().as_deref(), Some(row(1)));
    assert_eq!(shown(), [row(1)], "the keyboard after the pointer");

    // The pointer came last.
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    assert_eq!(shown(), [row(1)], "the pointer gone");
    opened
        .headless
        .point_at(opened.control(row(0)).edges.centre());
    opened.settle();
    assert_eq!(shown(), [row(0)], "the pointer after the keyboard");

    // A lower window leaves the third row out of the list's box: a pointer that stood on it
    // unfolds nothing there.
    opened.clear_focus();
    opened
        .headless
        .point_at(opened.control(row(2)).edges.centre());
    opened.settle();
    assert_eq!(shown(), [row(2)], "under the pointer at 680 high");
    opened.headless.resize(1000, 560);
    opened.settle();
    assert_eq!(
        shown(),
        Vec::<&str>::new(),
        "a row out of the box at 560 high"
    );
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
