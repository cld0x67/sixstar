//! The Storage page: the six parts, their sizes, the bar, the clear question, what a clear left,
//! and the rows that open their folder.

use std::fs;
use std::path::{Path, PathBuf};

use sixstar::ui::{
    Event, Screen, Section, StorageClear, StorageKind, StorageLine, StoragePage, StoragePart,
};
use slint::platform::Key;

use crate::common::screens::{self, SIZES, STORAGE_BYTES, STORAGE_TOTAL};
use crate::common::tree::DrawnText;
use crate::common::{Picture, Rgb};
use crate::look::lowest_contrast;
use crate::opened::Opened;

const PINK: Rgb = [0xFD, 0x8A, 0xB4];
const PURPLE: Rgb = [0xA6, 0x8A, 0xD8];
const WINDOWS: Rgb = [0xFE, 0xC4, 0xD7];
const SHADER: Rgb = [0xFF, 0xD2, 0x7A];
const UPDATES: Rgb = [0xE1, 0xDE, 0xE0];
const LOGS: Rgb = [0xAB, 0xAB, 0xAB];
const WHITE: Rgb = [0xF9, 0xF9, 0xF9];
const BODY: Rgb = [0xE1, 0xDE, 0xE0];
const ERROR: Rgb = [0xFE, 0xC4, 0xD7];

fn pictures() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    dir
}

fn with_storage(storage: StoragePage) -> Screen {
    let mut screen = screens::settings(Section::Storage);
    screen.storage = Box::new(storage);
    screen
}

/// Scrolls the Storage tab's box down to its parts, which stand under the data folder and the
/// extra folders.
fn scroll_parts(opened: &Opened) {
    let Some(view) = crate::common::tree::scroll_boxes(&opened.window)
        .into_iter()
        .max_by(|one, other| (one.right - one.left).total_cmp(&(other.right - other.left)))
    else {
        return;
    };
    for _ in 0..6 {
        opened.headless.scroll(view.centre(), -400.0);
    }
    opened.settle();
}

fn at_storage(screen: &Screen, size: (u16, u16)) -> Opened {
    let opened = Opened::new(screen, size);
    scroll_parts(&opened);
    opened
}

fn drawn(opened: &Opened, text: &str) -> Vec<DrawnText> {
    let find = || {
        opened
            .texts()
            .into_iter()
            .filter(|drawn| drawn.text == text)
            .collect::<Vec<_>>()
    };
    let found = find();
    if found.is_empty() {
        scroll_parts(opened);
        return find();
    }
    found
}

fn one(opened: &Opened, text: &str) -> DrawnText {
    let mut all = drawn(opened, text);
    assert_eq!(all.len(), 1, "not exactly one {text:?}: {all:?}");
    all.remove(0)
}

/// The row's own text of this name, right of the Settings list, which names some parts too.
fn row_text(opened: &Opened, text: &str) -> DrawnText {
    let mut all = drawn(opened, text);
    all.sort_by(|one, other| one.edges.left.total_cmp(&other.edges.left));
    all.pop()
        .unwrap_or_else(|| panic!("no row text {text:?} in {:?}", opened.words()))
}

/// The row of the bar: the one with the most pixels of Proton's purple, which no other shape
/// paints more than a swatch of.
fn bar_row(picture: &Picture) -> Option<usize> {
    let count = |y: usize| {
        (0..picture.width)
            .filter(|&x| picture.pixel(x, y) == PURPLE)
            .count()
    };
    (0..picture.height)
        .map(|y| (count(y), y))
        .max_by_key(|(count, _)| *count)
        .filter(|&(count, _)| count >= 20)
        .map(|(_, y)| y)
}

/// The span of pixels of `colour` in `row`, as first and last column.
fn span(picture: &Picture, row: usize, colour: Rgb) -> Option<(usize, usize)> {
    let columns: Vec<usize> = (0..picture.width)
        .filter(|&x| picture.pixel(x, row) == colour)
        .collect();
    Some((*columns.first()?, *columns.last()?))
}

fn save(picture: &Picture, name: &str, (width, height): (u16, u16)) {
    picture.write(&pictures().join(format!("{name}-{width}x{height}.ppm")));
}

/// All six parts in their order, the total, the sizes ending on one edge, the builds under Game
/// data, the bar's colours in the rows' order, and CLEAR on the three clearable rows only.
#[test]
fn the_page_shows_the_six_parts_their_sizes_and_their_bar() {
    let opened = at_storage(&with_storage(screens::storage_filled()), SIZES[0]);
    let names = [
        "Game data (larp)",
        "Proton",
        "Windows folder",
        "Shader cache",
        "Downloaded updates",
        "Logs",
    ];
    let lines = [
        "larp and its files",
        "downloaded Proton builds",
        "the Windows folder for the game",
        "rebuilt as you play",
        "kept for the next Play",
        "run logs and crash reports",
    ];
    let sizes = [
        "2.4\u{a0}GB",
        "1.8\u{a0}GB",
        "3.1\u{a0}GB",
        "620\u{a0}MB",
        "480\u{a0}MB",
        "34\u{a0}MB",
    ];
    let colours = [PINK, PURPLE, WINDOWS, SHADER, UPDATES, LOGS];
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        scroll_parts(&opened);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let picture = opened.headless.picture(width, height);
        save(&picture, "storage-filled", (width, height));

        one(&opened, "Data folder: /mnt/games/sixstar");
        one(&opened, "8.4\u{a0}GB used");
        one(&opened, "across 6 parts");
        one(&opened, "WHAT TAKES THE SPACE");
        one(
            &opened,
            "Clearing caches frees space. The game rebuilds or downloads what it needs on the \
             next Play.",
        );

        // The rows in their order, the small line under each name, and the swatch beside it.
        let mut above = 0.0;
        for ((name, line), colour) in names.iter().zip(lines).zip(colours) {
            let shown = row_text(&opened, name);
            assert!(
                shown.edges.top > above,
                "{what}: {name} above the row before it"
            );
            above = shown.edges.top;
            let quiet = one(&opened, line);
            assert!(
                quiet.edges.top >= shown.edges.bottom - 1.0
                    && quiet.edges.top < shown.edges.top + 34.0,
                "{what}: {line} under {name}: {quiet:?} against {shown:?}"
            );
            let swatch = (
                (shown.edges.left - 16.0) as usize,
                shown.edges.centre().1 as usize,
            );
            assert_eq!(
                picture.pixel(swatch.0, swatch.1),
                colour,
                "{what}: the swatch of {name}"
            );
        }

        // Every size ends on one edge, the builds under Game data among them.
        let mut ends: Vec<f32> = Vec::new();
        for size in sizes.iter().chain(["1.4\u{a0}GB", "620\u{a0}MB"].iter()) {
            let found = drawn(&opened, size);
            assert!(!found.is_empty(), "{what}: no size {size:?}");
            ends.extend(found.into_iter().map(|drawn| drawn.edges.right));
        }
        assert!(
            ends.len() >= sizes.len() && ends.iter().all(|end| (end - ends[0]).abs() < 0.01),
            "{what}: the sizes end at {ends:?}"
        );
        // The builds stand under Game data and above Proton, each with its own size.
        let game = row_text(&opened, "Game data (larp)").edges;
        let proton = row_text(&opened, "Proton").edges;
        for build in ["Alpine v5", "Fast v1.2"] {
            let shown = one(&opened, build).edges;
            assert!(
                shown.top >= game.top && shown.bottom <= proton.top,
                "{what}: {build} at {shown:?} between {game:?} and {proton:?}"
            );
        }

        // The bar: one run of each part's colour, in the rows' order, none for an empty part.
        let row = bar_row(&picture).expect("the bar");
        let mut previous_end = 0;
        for (name, colour) in names.iter().zip(colours) {
            let (first, last) = span(&picture, row, colour).unwrap_or_else(|| {
                panic!("{what}: no {colour:?} run for {name} in the bar at row {row}")
            });
            assert!(
                first >= previous_end,
                "{what}: {name}'s run starts at {first} before {previous_end}"
            );
            assert!(
                last - first + 1 >= 3,
                "{what}: {name} takes {} px of the bar",
                last - first + 1
            );
            previous_end = last;
        }

        // CLEAR stands on the three clearable rows only, each able to be pressed.
        let clearns: Vec<String> = opened
            .controls()
            .into_iter()
            .filter(|node| node.name.starts_with("Clear "))
            .map(|node| node.name)
            .collect();
        assert_eq!(
            clearns,
            [
                "Clear Shader cache",
                "Clear Downloaded updates",
                "Clear Logs"
            ],
            "{what}"
        );
        assert_eq!(
            drawn(&opened, "CLEAR")
                .iter()
                .filter(|text| !text.is_clipped)
                .count(),
            3,
            "{what}"
        );
        // CLEAR changes under the pointer: it looks clickable at rest.
        let clear = opened.control("Clear Shader cache").edges;
        opened.headless.point_at(clear.centre());
        opened.settle();
        let hovered = opened.headless.picture(width, height);
        assert!(
            hovered.difference(&picture).is_some(),
            "{what}: no hover look on CLEAR"
        );
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        opened.assert_tidy_in_view(&what);
        let texts = opened.texts();
        for (index, text) in texts.iter().enumerate() {
            let contrast = lowest_contrast(&opened, &picture, &texts, index);
            assert!(contrast >= 4.5, "{what}: {contrast:.2} for {text:?}");
        }
    }
}

/// While it counts, each row shows its size when known; the bar and total are of the same count as
/// the rows; an empty part shows 0 B and no CLEAR; a part holding one byte still takes 3 px.
#[test]
fn the_bar_total_and_rows_are_one_count_and_an_empty_part_has_no_clear() {
    let opened = at_storage(&with_storage(screens::storage_counting()), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        scroll_parts(&opened);
        opened.settle();
        let picture = opened.headless.picture(width, height);
        save(&picture, "storage-counting", (width, height));
        one(&opened, "4.8\u{a0}GB used");
        assert_eq!(
            drawn(&opened, "…")
                .iter()
                .filter(|text| !text.is_clipped)
                .count(),
            3,
            "{what}: the three rows not counted yet"
        );
        // Every known size and every "…" ends on the same right edge as the rows of a full count.
        let mut ends: Vec<f32> = drawn(&opened, "…")
            .into_iter()
            .map(|text| text.edges.right)
            .collect();
        for size in ["2.4\u{a0}GB", "1.8\u{a0}GB", "620\u{a0}MB"] {
            let found = drawn(&opened, size);
            assert_eq!(found.len(), 1, "{what}: no size {size:?}");
            ends.push(found[0].edges.right);
        }
        assert!(
            ends.len() == 6 && ends.iter().all(|end| (end - ends[0]).abs() < 0.01),
            "{what}: the sizes and dots end at {ends:?}"
        );
        assert!(
            !opened
                .controls()
                .iter()
                .any(|node| node.name.starts_with("Clear ")),
            "{what}: CLEAR while counting"
        );
        let row = bar_row(&picture).expect("the bar");
        // The three known parts have their runs; the three not yet counted have none.
        for colour in [PINK, PURPLE, SHADER] {
            let (first, last) = span(&picture, row, colour)
                .unwrap_or_else(|| panic!("{what}: no {colour:?} run in the bar"));
            assert!(last - first + 1 >= 3, "{what}: {colour:?} in the bar");
        }
        for colour in [WINDOWS, UPDATES, LOGS] {
            assert_eq!(
                span(&picture, row, colour),
                None,
                "{what}: a part not counted yet has a run in the bar"
            );
        }
        opened.assert_tidy_in_view(&what);
    }

    // An empty part shows 0 B and no CLEAR.
    let empty = with_storage(screens::storage_empty_part());
    opened.display(&empty);
    scroll_parts(&opened);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        scroll_parts(&opened);
        opened.settle();
        let picture = opened.headless.picture(width, height);
        save(&picture, "storage-empty", (width, height));
        one(&opened, "7.8\u{a0}GB used");
        let empty = one(&opened, "0\u{a0}B");
        let name = row_text(&opened, "Shader cache");
        assert!(
            (empty.edges.centre().1 - name.edges.centre().1).abs() < 1.0,
            "{what}: 0 B at {:?}, Shader cache at {:?}",
            empty.edges,
            name.edges
        );
        assert!(
            !opened
                .controls()
                .iter()
                .any(|node| node.name == "Clear Shader cache"),
            "{what}: CLEAR on an empty part"
        );
        assert!(opened.control("Clear Downloaded updates").enabled);
        let row = bar_row(&picture).expect("the bar");
        assert_eq!(
            span(&picture, row, SHADER),
            None,
            "{what}: an empty part has a run in the bar"
        );
        opened.assert_tidy_in_view(&what);
    }

    // One byte of many still takes at least three pixels of the bar.
    let mut tiny = screens::storage_filled();
    tiny.parts[5] = StoragePart {
        part: StorageKind::Logs,
        bytes: Some(1),
        builds: Vec::new(),
        openable: true,
    };
    tiny.total = STORAGE_TOTAL - STORAGE_BYTES[5] + 1;
    opened.display(&with_storage(tiny));
    scroll_parts(&opened);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        scroll_parts(&opened);
        opened.settle();
        let picture = opened.headless.picture(width, height);
        let row = bar_row(&picture).expect("the bar");
        let (first, last) =
            span(&picture, row, LOGS).unwrap_or_else(|| panic!("{what}: no run for one byte"));
        assert!(
            last - first + 1 >= 3,
            "{what}: one byte took {} px",
            last - first + 1
        );
    }
}

/// F1, PA6-a: the total under the rows is the sum of the sizes the rows show, not a rounding of
/// the exact bytes on its own.
#[test]
fn the_total_adds_up_the_sizes_its_rows_show() {
    let mut page = screens::storage_filled();
    let bytes = [3474_u64, 4174, 3852, 2248, 7239, 8683];
    for (part, same) in page.parts.iter_mut().zip(bytes) {
        part.bytes = Some(same);
        part.builds.clear();
    }
    page.total = bytes.iter().sum();
    let opened = at_storage(&with_storage(page.clone()), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        scroll_parts(&opened);
        opened.settle();
        one(&opened, "27\u{a0}KB used");
        for (size, count) in [
            ("3\u{a0}KB", 2),
            ("4\u{a0}KB", 1),
            ("2\u{a0}KB", 1),
            ("7\u{a0}KB", 1),
            ("8\u{a0}KB", 1),
        ] {
            assert_eq!(
                drawn(&opened, size)
                    .iter()
                    .filter(|text| !text.is_clipped)
                    .count(),
                count,
                "{what}: {size}"
            );
        }
        opened.assert_tidy_in_view(&what);
    }
    // Six small parts show 1 KB, 362 B, 195 B, 1 KB, 0 B and 1001 B, which add up to 3606 B and
    // show as 3 KB.
    let small = [1500_u64, 362, 195, 1700, 0, 1001];
    for (part, same) in page.parts.iter_mut().zip(small) {
        part.bytes = Some(same);
        part.builds.clear();
    }
    page.total = small.iter().sum();
    opened.display(&with_storage(page));
    scroll_parts(&opened);
    one(&opened, "3\u{a0}KB used");
    for (size, count) in [
        ("1\u{a0}KB", 2),
        ("362\u{a0}B", 1),
        ("195\u{a0}B", 1),
        ("0\u{a0}B", 1),
        ("1001\u{a0}B", 1),
    ] {
        assert_eq!(
            drawn(&opened, size)
                .iter()
                .filter(|text| !text.is_clipped)
                .count(),
            count,
            "small: {size}"
        );
    }
}

/// While a part clears, its row says so and CLEAR is dimmed; while a game runs or SixStar gets
/// ready, CLEAR is dimmed and one line says why.
#[test]
fn the_row_says_when_it_clears_and_clear_is_dimmed_with_its_reason() {
    let opened = at_storage(&with_storage(screens::storage_filled()), SIZES[0]);
    let mut clearing = screens::storage_filled();
    clearing.clearing = Some(StorageClear::ShaderCache);
    opened.display(&with_storage(clearing));
    scroll_parts(&opened);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        scroll_parts(&opened);
        opened.settle();
        one(&opened, "Clearing…");
        assert_eq!(
            drawn(&opened, "620\u{a0}MB").len(),
            1,
            "{what}: only the build's 620 MB is drawn while the cache clears"
        );
        for name in [
            "Clear Shader cache",
            "Clear Downloaded updates",
            "Clear Logs",
        ] {
            assert!(!opened.control(name).enabled, "{what}: {name}");
        }
        opened.assert_tidy_in_view(&what);
    }

    let mut blocked = screens::storage_filled();
    blocked.blocked = Some("CLEAR waits while the game runs.".into());
    opened.display(&with_storage(blocked));
    scroll_parts(&opened);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        scroll_parts(&opened);
        opened.settle();
        one(&opened, "CLEAR waits while the game runs.");
        for name in [
            "Clear Shader cache",
            "Clear Downloaded updates",
            "Clear Logs",
        ] {
            assert!(!opened.control(name).enabled, "{what}: {name}");
        }
        opened.assert_tidy_in_view(&what);
    }
}

/// CLEAR asks once: what goes, what stays and the space it frees; the safe answer has the focus;
/// Cancel and Escape change nothing; the risky answer asks for the clear.
#[test]
fn the_clear_question_names_what_goes_and_stays_and_safe_has_the_focus() {
    let opened = at_storage(&with_storage(screens::storage_filled()), SIZES[0]);
    let questions = [
        (
            "Clear Shader cache",
            "Clear shader cache?",
            "Frees 620\u{a0}MB.",
            "shader cache is deleted",
            "Clear shader cache",
        ),
        (
            "Clear Downloaded updates",
            "Clear downloaded updates?",
            "Frees 480\u{a0}MB.",
            "Older downloads and unfinished ones are deleted",
            "Clear downloaded updates",
        ),
        (
            "Clear Logs",
            "Clear logs?",
            "Run logs and the setup log are deleted",
            "setup log are deleted",
            "Clear logs",
        ),
    ];
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        scroll_parts(&opened);
        opened.settle();
        opened.display(&with_storage(screens::storage_filled()));
        scroll_parts(&opened);
        scroll_parts(&opened);
        for (index, (button, title, frees, goes, safe_name)) in questions.iter().enumerate() {
            let control = opened.control(button);
            opened.headless.click(control.edges.centre());
            opened.nodes();
            opened.settle();
            assert_eq!(
                opened.focused().as_deref(),
                Some("Cancel"),
                "{what}: {title} focus"
            );
            let words = opened.words();
            assert!(words.iter().any(|word| word == title), "{what}: {words:?}");
            let body = words
                .iter()
                .find(|word| word.contains(*frees))
                .unwrap_or_else(|| panic!("{what}: no {frees:?} in {words:?}"));
            assert!(
                body.contains(goes) && body.contains("stay."),
                "{what}: {body:?}"
            );
            if index == 2 {
                assert!(
                    !body.contains("Frees") && !body.contains("34"),
                    "{what}: the logs question names bytes it does not free: {body:?}"
                );
            }
            if index == 2 {
                opened.headless.point_at((1.0, 1.0));
                opened.settle();
                let picture = opened.headless.picture(width, height);
                save(&picture, "storage-question", (width, height));
                opened.assert_tidy_in_view(&format!("{what} question"));
                let texts = opened.texts();
                for (at, text) in texts.iter().enumerate() {
                    if text.is_clipped {
                        continue;
                    }
                    let contrast = lowest_contrast(&opened, &picture, &texts, at);
                    assert!(contrast >= 4.5, "{what}: {contrast:.2} for {text:?}");
                }
            }
            if *safe_name == "Clear logs" {
                // Cancel by Escape: nothing asked, the page is back.
                opened.headless.press(Key::Escape);
                opened.settle();
                assert_eq!(opened.events(), [], "{what}: Escape");
                opened.control("Clear Logs");
                // Cancel by the safe button: nothing asked either.
                opened
                    .headless
                    .click(opened.control("Clear Logs").edges.centre());
                opened.nodes();
                opened.settle();
                opened
                    .headless
                    .click(opened.control("Cancel").edges.centre());
                opened.settle();
                assert_eq!(opened.events(), [], "{what}: Cancel");
                opened.control("Clear Logs");
                // The risky answer asks for the clear.
                opened
                    .headless
                    .click(opened.control("Clear Logs").edges.centre());
                opened.nodes();
                opened.settle();
                opened
                    .headless
                    .click(opened.control("Clear logs").edges.centre());
                opened.settle();
                assert_eq!(
                    opened.events(),
                    [Event::ClearStorage(StorageClear::Logs)],
                    "{what}: confirm"
                );
                opened.display(&with_storage(screens::storage_filled()));
                scroll_parts(&opened);
                scroll_parts(&opened);
            } else {
                opened.headless.press(Key::Escape);
                opened.settle();
                assert_eq!(opened.events(), [], "{what}: Escape");
            }
        }
    }
}

/// What a clear freed and what it could not remove stand under the rows in words a person reads,
/// and the sizes are the count after the clear.
#[test]
fn after_a_clear_the_page_says_what_freed_what_stayed_and_counts_again() {
    let opened = at_storage(&with_storage(screens::storage_cleared()), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        scroll_parts(&opened);
        opened.settle();
        let picture = opened.headless.picture(width, height);
        save(&picture, "storage-cleared", (width, height));
        let freed = one(&opened, "Freed 615\u{a0}MB.");
        assert_eq!(freed.color, BODY, "{what}: the freed line");
        let stayed = one(
            &opened,
            "Couldn't remove game/cache/larp: it's a link, so SixStar didn't follow it.",
        );
        assert_eq!(stayed.color, ERROR, "{what}: the stayed line");
        assert_eq!(
            one(&opened, "4\u{a0}MB").color,
            WHITE,
            "{what}: the new size"
        );
        one(&opened, "7.8\u{a0}GB used");
        opened.assert_tidy_in_view(&what);
        let texts = opened.texts();
        for (index, text) in texts.iter().enumerate() {
            if text.is_clipped {
                continue;
            }
            let contrast = lowest_contrast(&opened, &picture, &texts, index);
            assert!(contrast >= 4.5, "{what}: {contrast:.2} for {text:?}");
        }
    }

    // No file manager answered: one sentence, in the error colour, and nothing else changed.
    let mut refused = screens::storage_filled();
    refused.lines = vec![StorageLine {
        text: "Couldn't open the folder in the file manager.".into(),
        error: true,
    }];
    opened.display(&with_storage(refused));
    scroll_parts(&opened);
    let shown = one(&opened, "Couldn't open the folder in the file manager.");
    assert_eq!(shown.color, ERROR);
    assert_eq!(
        opened
            .texts()
            .into_iter()
            .filter(|text| !text.is_clipped && text.edges.top > shown.edges.top + 1.0)
            .filter(|text| text.text.contains("Couldn't"))
            .count(),
        0
    );
    one(&opened, "8.4\u{a0}GB used");
    opened.assert_tidy_in_view("no file manager");
}

/// A click on a row opens its folder; a row whose folder is not there yet looks and acts as plain
/// text.
#[test]
fn a_row_opens_its_folder_when_the_folder_is_there() {
    let opened = at_storage(&with_storage(screens::storage_filled()), SIZES[0]);
    let names = [
        ("Open Game data (larp)", StorageKind::GameData),
        ("Open Proton", StorageKind::Proton),
        ("Open Windows folder", StorageKind::WindowsFolder),
        ("Open Shader cache", StorageKind::ShaderCache),
        ("Open Downloaded updates", StorageKind::DownloadedUpdates),
        ("Open Logs", StorageKind::Logs),
    ];
    for (name, kind) in names {
        let control = opened.control(name);
        opened.headless.click(control.edges.centre());
        assert_eq!(opened.events(), [Event::OpenStorage(kind)], "{name}");
    }

    // Hovering a row whose folder is there changes its look; one whose folder is missing does
    // nothing and has no control.
    let row_point = |opened: &Opened, name: &str| {
        let text = row_text(opened, name);
        (
            text.edges.left + 40.0,
            f32::midpoint(text.edges.top, text.edges.bottom),
        )
    };
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        scroll_parts(&opened);
        opened.display(&with_storage(screens::storage_filled()));
        scroll_parts(&opened);
        scroll_parts(&opened);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let resting = opened.headless.picture(width, height);
        let point = row_point(&opened, "Proton");
        opened.headless.point_at(point);
        opened.settle();
        let hovered = opened.headless.picture(width, height);
        let changed = hovered.difference(&resting).is_some_and(|_| {
            hovered.pixel(point.0 as usize, point.1 as usize)
                != resting.pixel(point.0 as usize, point.1 as usize)
        });
        assert!(
            changed,
            "{what}: no hover look on a row that opens its folder"
        );
    }

    let mut missing = screens::storage_filled();
    for part in &mut missing.parts {
        part.openable = false;
    }
    opened.display(&with_storage(missing));
    scroll_parts(&opened);
    for (name, _) in names {
        assert!(
            !opened.controls().iter().any(|node| node.name == name),
            "{name} stands on a row whose folder is missing"
        );
    }
    let point = row_point(&opened, "Proton");
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    let resting = opened.headless.picture(1000, 680);
    opened.headless.point_at(point);
    opened.settle();
    assert_eq!(
        opened.headless.picture(1000, 680).difference(&resting),
        None,
        "a row whose folder is missing changed under the pointer"
    );
    opened.headless.click(point);
    assert_eq!(opened.events(), []);
}

/// A long data folder path keeps one line, cut in the middle with its last part kept; a short one
/// stands whole.
#[test]
fn a_long_data_folder_is_cut_in_the_middle_and_keeps_its_last_part() {
    let opened = at_storage(&with_storage(screens::storage_filled()), SIZES[0]);
    let long = "/home/someone/a/very/long/place/for/the/data/folder/of/a/quite/long/chain/of/some/more/folders/sixstar";
    let mut screen = with_storage(screens::storage_filled());
    screen.more.folders.data_folder = Some(long.into());
    opened.display(&screen);
    scroll_parts(&opened);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        scroll_parts(&opened);
        opened.settle();
        let words = opened.words();
        assert!(
            !words
                .iter()
                .any(|word| word == &format!("Data folder: {long}")),
            "{what}: the long path stays on one line whole: {words:?}"
        );
        assert!(
            words.iter().any(|word| word == "/sixstar"),
            "{what}: the last part of the path is gone: {words:?}"
        );
        assert!(
            words
                .iter()
                .any(|word| word.starts_with("/home/someone/a/very/")),
            "{what}: the start of the path is gone: {words:?}"
        );
        assert!(
            opened
                .nodes()
                .iter()
                .any(|node| node.name == format!("Data folder: {long}")),
            "{what}: a screen reader cannot read the whole path"
        );
        opened.assert_tidy_in_view_cutting(&what, |text| {
            text.text.starts_with("/home/someone/a/very/")
        });
    }
    // At 1000x680 the sample path is short enough to stand whole.
    opened.display(&with_storage(screens::storage_filled()));
    scroll_parts(&opened);
    opened.headless.resize(1000, 680);
    opened.settle();
    assert_eq!(one(&opened, "Data folder: /mnt/games/sixstar").color, BODY);
}

/// A count that failed leaves every size unknown, never "0 B", and offers no CLEAR.
#[test]
fn a_failed_count_leaves_sizes_unknown_not_zero() {
    let opened = at_storage(&with_storage(screens::storage_filled()), SIZES[0]);
    let mut failed = screens::storage_filled();
    for part in &mut failed.parts {
        part.bytes = None;
        part.builds.clear();
    }
    failed.total = 0;
    failed.counting = false;
    failed.lines = vec![StorageLine {
        text: "Couldn't count /mnt/games/sixstar: permission denied.".into(),
        error: true,
    }];
    opened.display(&with_storage(failed));
    scroll_parts(&opened);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        scroll_parts(&opened);
        opened.settle();
        one(
            &opened,
            "Couldn't count /mnt/games/sixstar: permission denied.",
        );
        assert!(
            drawn(&opened, "0\u{a0}B").is_empty(),
            "{what}: a part that was not counted shows 0 B"
        );
        assert!(
            drawn(&opened, "0\u{a0}B used").is_empty(),
            "{what}: a total that was not counted shows 0 B used"
        );
        assert_eq!(
            drawn(&opened, "…")
                .iter()
                .filter(|text| !text.is_clipped)
                .count(),
            7,
            "{what}: six rows and the total stay unknown"
        );
        assert!(
            !opened
                .controls()
                .iter()
                .any(|node| node.name.starts_with("Clear ")),
            "{what}: CLEAR on sizes never counted"
        );
        opened.assert_tidy_in_view(&what);
    }
}
