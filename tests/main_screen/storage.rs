//! The Storage tab: the six parts, their sizes, the bar, the clear question, what a clear left,
//! and the rows that open their folder.

use std::fs;
use std::path::{Path, PathBuf};

use i_slint_core::items::AccessibleRole;
use sixstar::ui::{
    Event, Platform, Screen, Section, StorageBuild, StorageClear, StorageKind, StorageLine,
    StoragePage, StoragePart,
};
use slint::platform::Key;

use crate::common::screens::{self, SIZES, STORAGE_BYTES, STORAGE_TOTAL};
use crate::common::tree::DrawnText;
use crate::common::{Picture, Rgb};
use crate::look::lowest_contrast;
use crate::opened::Opened;

const PINK: Rgb = [0xFD, 0x8A, 0xB4];
const PURPLE: Rgb = [0x6F, 0x55, 0xC8];
const WINDOWS: Rgb = [0x8F, 0xE1, 0xE6];
const SHADER: Rgb = [0xE5, 0x9A, 0x2E];
const DOWNLOADS: Rgb = [0xF9, 0xF9, 0xF9];
const LOGS: Rgb = [0x8A, 0x80, 0x94];
const WHITE: Rgb = [0xF9, 0xF9, 0xF9];
const BODY: Rgb = [0xE1, 0xDE, 0xE0];
const ERROR: Rgb = [0xFE, 0xC4, 0xD7];

/// The parts in the order the tab lists them.
const PARTS: [&str; 6] = [
    "larp and saves",
    "Proton",
    "Windows folder",
    "Shader cache",
    "Downloads",
    "Logs",
];
/// The buttons of the parts that can be cleared.
const CLEARS: [&str; 3] = ["Clear Shader cache", "Clear Downloads", "Clear Logs"];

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

fn drawn(opened: &Opened, text: &str) -> Vec<DrawnText> {
    let mut found = opened.texts();
    found.retain(|drawn| drawn.text == text);
    found
}

/// The row's own text of this name, right of the Settings list, which names some parts too.
fn row_text(opened: &Opened, text: &str) -> DrawnText {
    let mut all = drawn(opened, text);
    all.sort_by(|one, other| one.edges.left.total_cmp(&other.edges.left));
    all.pop()
        .unwrap_or_else(|| panic!("no row text {text:?} in {:?}", opened.words()))
}

/// The buttons that clear a part.
fn clears(opened: &Opened) -> Vec<String> {
    opened
        .controls()
        .into_iter()
        .map(|node| node.name)
        .filter(|name| name.starts_with("Clear "))
        .collect()
}

/// The window at `size`, with nothing under the pointer.
fn at_rest(opened: &Opened, (width, height): (u16, u16)) -> Picture {
    opened.headless.resize(width, height);
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    opened.headless.picture(width, height)
}

/// The bar as the picture shows it: the row of pixels through its middle, from its left end to the
/// total beside it.
struct Bar<'a> {
    picture: &'a Picture,
    row: usize,
    columns: std::ops::Range<usize>,
}

impl<'a> Bar<'a> {
    /// The rows with the most pixels of Proton's purple, which no other shape paints more than a
    /// swatch of, are the bar's.
    fn of(opened: &Opened, picture: &'a Picture, total: &str) -> Self {
        let count = |y: usize| {
            (0..picture.width)
                .filter(|&x| picture.pixel(x, y) == PURPLE)
                .count()
        };
        let counts: Vec<usize> = (0..picture.height).map(count).collect();
        let most = counts.iter().copied().max().unwrap_or(0);
        assert!(most >= 20, "no bar");
        let rows: Vec<usize> = (0..picture.height).filter(|&y| counts[y] == most).collect();
        Self {
            picture,
            row: rows[rows.len() / 2],
            // The parts' colours stand left of their names, under the bar's left end.
            columns: row_text(opened, PARTS[0]).edges.left as usize - 24
                ..opened.text(total).edges.left as usize,
        }
    }

    /// The first and the last column of `colour`.
    fn span(&self, colour: Rgb) -> Option<(usize, usize)> {
        let mut columns = self
            .columns
            .clone()
            .filter(|&x| self.picture.pixel(x, self.row) == colour);
        let first = columns.next()?;
        Some((first, columns.next_back().unwrap_or(first)))
    }
}

fn save(picture: &Picture, name: &str, (width, height): (u16, u16)) {
    picture.write(&pictures().join(format!("{name}-{width}x{height}.ppm")));
}

fn assert_readable(opened: &Opened, picture: &Picture, what: &str) {
    let texts = opened.texts();
    for (index, text) in texts.iter().enumerate() {
        if text.is_clipped {
            continue;
        }
        let contrast = lowest_contrast(opened, picture, &texts, index);
        assert!(contrast >= 4.5, "{what}: {contrast:.2} for {text:?}");
    }
}

/// All six parts in their order, the total and the sizes ending on one edge, the builds under
/// larp, the bar's colours in the rows' order, and a button that clears on the three rows that can
/// be cleared.
#[test]
fn the_page_shows_the_six_parts_their_sizes_and_their_bar() {
    let opened = Opened::new(&with_storage(screens::storage_filled()), SIZES[0]);
    let sizes = [
        "2.4\u{a0}GB",
        "1.8\u{a0}GB",
        "3.1\u{a0}GB",
        "620\u{a0}MB",
        "480\u{a0}MB",
        "34\u{a0}MB",
    ];
    let colours = [PINK, PURPLE, WINDOWS, SHADER, DOWNLOADS, LOGS];
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        let picture = at_rest(&opened, (width, height));
        save(&picture, "storage-filled", (width, height));

        // The rows in their order, each with its colour, and what the part holds for whoever asks.
        let mut above = 0.0;
        for (name, colour) in PARTS.into_iter().zip(colours) {
            let shown = row_text(&opened, name);
            assert!(
                shown.edges.top > above,
                "{what}: {name} above the row before it"
            );
            above = shown.edges.top;
            assert_eq!(
                picture.pixel(
                    (shown.edges.left - 16.0) as usize,
                    shown.edges.centre().1 as usize
                ),
                colour,
                "{what}: the colour of {name}"
            );
            assert!(
                !opened
                    .control(&format!("Open {name}"))
                    .description
                    .is_empty(),
                "{what}: nothing says what {name} holds"
            );
        }

        // Every size ends on one edge, the builds' and the total among them.
        let mut ends: Vec<f32> = Vec::new();
        for size in sizes.iter().chain(&["1.4\u{a0}GB", "8.4\u{a0}GB"]) {
            let found = drawn(&opened, size);
            assert!(!found.is_empty(), "{what}: no size {size:?}");
            ends.extend(found.into_iter().map(|drawn| drawn.edges.right));
        }
        assert!(
            ends.iter().all(|end| (end - ends[0]).abs() < 0.01),
            "{what}: the sizes end at {ends:?}"
        );
        // The builds stand under larp and above Proton.
        let larp = row_text(&opened, PARTS[0]).edges;
        let proton = row_text(&opened, "Proton").edges;
        for build in ["Alpine v5", "Fast v1.2"] {
            let shown = opened.text(build).edges;
            assert!(
                shown.top >= larp.top && shown.bottom <= proton.top,
                "{what}: {build} at {shown:?} between {larp:?} and {proton:?}"
            );
        }

        // The bar: one run of each part's colour, in the rows' order.
        let bar = Bar::of(&opened, &picture, "8.4\u{a0}GB");
        let mut previous_end = 0;
        for (name, colour) in PARTS.iter().zip(colours) {
            let (first, last) = bar
                .span(colour)
                .unwrap_or_else(|| panic!("{what}: no run for {name} in the bar"));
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

        assert_eq!(clears(&opened), CLEARS, "{what}");
        // The button changes under the pointer, beside the tip that says what comes back.
        opened
            .headless
            .point_at(opened.control(CLEARS[0]).edges.centre());
        opened.settle();
        let hovered = opened.headless.picture(width, height);
        assert!(
            hovered.difference_beside(&picture, opened.tip()).is_some(),
            "{what}: no hover look on the button that clears"
        );
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        opened.assert_tidy_in_view(&what);
        assert_readable(&opened, &picture, &what);
    }
}

/// While it counts, each row shows its size when known; the bar and total are of the same count as
/// the rows; an empty part shows 0 B and has nothing to clear; a part holding one byte still takes
/// 3 px.
#[test]
fn the_bar_total_and_rows_are_one_count_and_an_empty_part_has_no_clear() {
    let opened = Opened::new(&with_storage(screens::storage_counting()), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        let picture = at_rest(&opened, (width, height));
        save(&picture, "storage-counting", (width, height));
        assert!(
            opened.has_glyph("Counting"),
            "{what}: nothing says it counts"
        );
        // Every known size and every "…" ends on the same right edge as the rows of a full count.
        let mut ends: Vec<f32> = drawn(&opened, "…")
            .into_iter()
            .map(|text| text.edges.right)
            .collect();
        assert_eq!(ends.len(), 3, "{what}: the three rows not counted yet");
        for size in ["2.4\u{a0}GB", "1.8\u{a0}GB", "620\u{a0}MB"] {
            ends.push(opened.text(size).edges.right);
        }
        assert!(
            ends.iter().all(|end| (end - ends[0]).abs() < 0.01),
            "{what}: the sizes and dots end at {ends:?}"
        );
        assert_eq!(clears(&opened), Vec::<String>::new(), "{what}");
        // The three known parts have their runs; the three not yet counted have none.
        let bar = Bar::of(&opened, &picture, "4.8\u{a0}GB");
        for colour in [PINK, PURPLE, SHADER] {
            let (first, last) = bar
                .span(colour)
                .unwrap_or_else(|| panic!("{what}: no {colour:?} run in the bar"));
            assert!(last - first + 1 >= 3, "{what}: {colour:?} in the bar");
        }
        for colour in [WINDOWS, DOWNLOADS, LOGS] {
            assert_eq!(
                bar.span(colour),
                None,
                "{what}: a part not counted yet has a run in the bar"
            );
        }
        opened.assert_tidy_in_view(&what);
    }

    // An empty part shows 0 B and has nothing to clear.
    opened.display(&with_storage(screens::storage_empty_part()));
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        let picture = at_rest(&opened, (width, height));
        save(&picture, "storage-empty", (width, height));
        let empty = opened.text("0\u{a0}B");
        let name = row_text(&opened, "Shader cache");
        assert!(
            (empty.edges.centre().1 - name.edges.centre().1).abs() < 1.0,
            "{what}: 0 B at {:?}, Shader cache at {:?}",
            empty.edges,
            name.edges
        );
        assert_eq!(clears(&opened), CLEARS[1..], "{what}");
        assert_eq!(
            Bar::of(&opened, &picture, "7.8\u{a0}GB").span(SHADER),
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
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        let picture = at_rest(&opened, (width, height));
        let (first, last) = Bar::of(&opened, &picture, "8.3\u{a0}GB")
            .span(LOGS)
            .unwrap_or_else(|| panic!("{what}: no run for one byte"));
        assert!(
            last - first + 1 >= 3,
            "{what}: one byte took {} px",
            last - first + 1
        );
    }
}

/// F1, PA6-a: the total is the sum of the sizes the rows show, not a rounding of the exact bytes on
/// its own.
#[test]
fn the_total_adds_up_the_sizes_its_rows_show() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    // The second six show 1 KB, 362 B, 195 B, 1 KB, 0 B and 1001 B, which add up to 3606 B and
    // show as 3 KB.
    for (bytes, total, sizes) in [
        (
            [3474_u64, 4174, 3852, 2248, 7239, 8683],
            "27\u{a0}KB",
            [
                ("3\u{a0}KB", 2),
                ("4\u{a0}KB", 1),
                ("2\u{a0}KB", 1),
                ("7\u{a0}KB", 1),
                ("8\u{a0}KB", 1),
            ],
        ),
        (
            [1500, 362, 195, 1700, 0, 1001],
            "3\u{a0}KB",
            [
                ("1\u{a0}KB", 2),
                ("362\u{a0}B", 1),
                ("195\u{a0}B", 1),
                ("0\u{a0}B", 1),
                ("1001\u{a0}B", 1),
            ],
        ),
    ] {
        let mut page = screens::storage_filled();
        for (part, bytes) in page.parts.iter_mut().zip(bytes) {
            part.bytes = Some(bytes);
            part.builds.clear();
        }
        page.total = bytes.iter().sum();
        opened.display(&with_storage(page));
        opened.text(total);
        for (size, count) in sizes {
            assert_eq!(drawn(&opened, size).len(), count, "{total}: {size}");
        }
    }
}

/// While a part clears, its row says so and nothing else can be cleared; while a game runs or
/// SixStar gets ready, nothing can and one line says why.
#[test]
fn the_row_says_when_it_clears_and_clear_is_dimmed_with_its_reason() {
    const WHY: &str = "Clearing waits until the game ends.";

    let opened = Opened::new(&screens::found(), SIZES[0]);
    let mut clearing = screens::storage_filled();
    clearing.clearing = Some(StorageClear::ShaderCache);
    let mut blocked = screens::storage_filled();
    blocked.blocked = Some(WHY.into());
    for (name, page) in [("clearing", clearing), ("blocked", blocked)] {
        opened.display(&with_storage(page));
        for (width, height) in SIZES {
            let what = format!("{name} at {width}x{height}");
            at_rest(&opened, (width, height));
            if name == "clearing" {
                opened.text("Clearing…");
                assert!(opened.has_glyph("Clearing Shader cache"), "{what}");
                assert_eq!(
                    drawn(&opened, "620\u{a0}MB").len(),
                    1,
                    "{what}: only the build's 620 MB is drawn while the cache clears"
                );
            } else {
                opened.text(WHY);
            }
            for button in CLEARS {
                assert!(!opened.control(button).enabled, "{what}: {button}");
            }
            opened.assert_tidy_in_view(&what);
        }
    }
}

/// A clear asks once: what goes, what stays and the space it frees; the safe answer has the focus;
/// Cancel and Escape change nothing; the risky answer asks for the clear.
#[test]
fn the_clear_question_names_what_goes_and_stays_and_safe_has_the_focus() {
    let opened = Opened::new(&with_storage(screens::storage_filled()), SIZES[0]);
    // The button, what its question says, the answer that clears, and what that reports.
    let questions = [
        (
            CLEARS[0],
            &["Frees 620\u{a0}MB.", "saves stay"][..],
            "Clear shader cache",
            StorageClear::ShaderCache,
        ),
        (
            CLEARS[1],
            &["Frees 480\u{a0}MB.", "stays"],
            "Clear downloads",
            StorageClear::DownloadedUpdates,
        ),
        // The logs' size is not what a clear frees: the running one stays.
        (
            CLEARS[2],
            &["for good", "saves stay"],
            "Clear logs",
            StorageClear::Logs,
        ),
    ];
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        for (button, says, risky, clear) in questions {
            let what = format!("{button} at {width}x{height}");
            let ask = || {
                opened.headless.click(opened.control(button).edges.centre());
                opened.nodes();
                opened.settle();
                assert_eq!(opened.focused().as_deref(), Some("Cancel"), "{what}");
            };
            ask();
            for part in says {
                opened.saying(part);
            }
            if clear == StorageClear::Logs {
                assert!(
                    !opened.words().iter().any(|word| word.contains("Frees")),
                    "{what}: names bytes it does not free"
                );
            }
            let picture = at_rest(&opened, (width, height));
            save(&picture, "storage-question", (width, height));
            opened.assert_tidy_in_view(&what);
            assert_readable(&opened, &picture, &what);

            opened.headless.press(Key::Escape);
            opened.settle();
            assert_eq!(opened.events(), [], "{what}: Escape");
            ask();
            opened
                .headless
                .click(opened.control("Cancel").edges.centre());
            opened.settle();
            assert_eq!(opened.events(), [], "{what}: Cancel");
            ask();
            opened.headless.click(opened.control(risky).edges.centre());
            opened.settle();
            assert_eq!(opened.events(), [Event::ClearStorage(clear)], "{what}");
        }
    }
}

/// What a clear freed and what it could not remove stand under the rows in words a person reads,
/// and the sizes are the count after the clear.
#[test]
fn after_a_clear_the_page_says_what_freed_what_stayed_and_counts_again() {
    let opened = Opened::new(&with_storage(screens::storage_cleared()), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        let picture = at_rest(&opened, (width, height));
        save(&picture, "storage-cleared", (width, height));
        assert_eq!(
            opened.text("Freed 615\u{a0}MB.").color,
            BODY,
            "{what}: the freed line"
        );
        assert_eq!(
            opened.saying("Couldn't remove game/cache/larp").color,
            ERROR,
            "{what}: the stayed line"
        );
        assert_eq!(
            opened.text("4\u{a0}MB").color,
            WHITE,
            "{what}: the new size"
        );
        opened.text("7.8\u{a0}GB");
        opened.assert_tidy_in_view(&what);
        assert_readable(&opened, &picture, &what);
    }
}

/// A click on a row opens its folder; a row whose folder is not there yet looks and acts as plain
/// text, but for the tip that says what the part holds.
#[test]
fn a_row_opens_its_folder_when_the_folder_is_there() {
    let opened = Opened::new(&with_storage(screens::storage_filled()), SIZES[0]);
    let kinds = [
        StorageKind::GameData,
        StorageKind::Proton,
        StorageKind::WindowsFolder,
        StorageKind::ShaderCache,
        StorageKind::DownloadedUpdates,
        StorageKind::Logs,
    ];
    let opener = |name: &str| format!("Open {name}");
    for (name, kind) in PARTS.into_iter().zip(kinds) {
        opened
            .headless
            .click(opened.control(&opener(name)).edges.centre());
        assert_eq!(opened.events(), [Event::OpenStorage(kind)], "{name}");
    }

    // What the pointer changes on Proton's row, beside the tip.
    let point = || row_text(&opened, "Proton").edges.centre();
    let changed = |(width, height): (u16, u16)| {
        let resting = at_rest(&opened, (width, height));
        opened.headless.point_at(point());
        opened.settle();
        let hovered = opened.headless.picture(width, height);
        hovered.difference_beside(&resting, opened.tip())
    };
    for size in SIZES {
        assert!(
            changed(size).is_some(),
            "{size:?}: no hover look on a row that opens its folder"
        );
    }

    let mut missing = screens::storage_filled();
    for part in &mut missing.parts {
        part.openable = false;
    }
    opened.display(&with_storage(missing));
    for name in PARTS {
        assert!(
            opened
                .controls()
                .iter()
                .all(|node| node.name != opener(name)),
            "{name} can be opened with its folder missing"
        );
    }
    assert_eq!(
        changed(SIZES[0]),
        None,
        "a row whose folder is missing changed under the pointer"
    );
    opened.headless.click(point());
    assert_eq!(opened.events(), []);
}

/// A long data folder stands whole in its field, on as many lines as it takes, breaks after its
/// slashes, and a screen reader says all of it.
#[test]
fn a_long_data_folder_stands_whole_in_its_field() {
    let long = "/home/someone/a/very/long/place/for/the/data/folder/of/a/quite/long/chain/of/some/more/folders/sixstar";
    let mut screen = with_storage(screens::storage_filled());
    screen.more.folders.data_folder = Some(long.into());
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.settle();
        let field = opened.control("Change data folder");
        assert_eq!(
            field.description, "Builds, saves and caches go here.",
            "{what}: the field's tip is its description"
        );
        assert!(
            opened
                .nodes()
                .iter()
                .any(|node| node.role == AccessibleRole::Text && node.name == long),
            "{what}: a screen reader cannot read the whole path"
        );
        let path = opened
            .texts()
            .into_iter()
            .find(|drawn| plain(&drawn.text) == long)
            .unwrap_or_else(|| panic!("{what}: no path in {:?}", opened.words()));
        assert!(
            field.edges.contains(path.edges),
            "{what}: {path:?} in {field:?}"
        );
        assert!(
            path.text.contains("/\u{200b}"),
            "{what}: no break after the path's slashes: {:?}",
            path.text
        );
        opened.assert_tidy_in_view(&what);
    }
}

/// A tip's words as a person reads them: the marks that give a path its line breaks take no room.
fn plain(text: &str) -> String {
    text.replace(['\u{200b}', '\u{2060}'], "")
        .replace('\u{a0}', " ")
}

/// The data folder's tip stands right of its label, above the field, clear of the bar.
#[test]
fn the_data_folders_tip_stands_right_of_its_label_above_the_field() {
    let opened = Opened::new(&with_storage(screens::storage_filled()), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let field = opened.control("Change data folder").edges;
        let label = opened.text("Data folder");
        opened.headless.point_at(field.centre());
        opened.settle();
        let tip = opened.tip().expect("the data folder's tip");
        assert!(
            tip.left >= label.ink.right,
            "{what}: {tip:?} over the label {:?}",
            label.ink
        );
        assert!(
            tip.bottom <= field.top + 0.5,
            "{what}: {tip:?} over the field {field:?}"
        );
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
    }
}

/// A row's tip stands beside its name, between the name and the size, inside the row.
#[test]
fn a_storage_rows_tip_stands_between_its_name_and_size() {
    let opened = Opened::new(&with_storage(screens::storage_filled()), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let name = row_text(&opened, "Proton");
        let size = opened.text("1.8\u{a0}GB");
        let row = opened.control("Open Proton").edges;
        opened.headless.point_at(name.edges.centre());
        opened.settle();
        let tip = opened.tip().expect("the row's tip");
        assert!(
            tip.left >= name.ink.right && tip.right <= size.edges.left,
            "{what}: {tip:?} between {:?} and {:?}",
            name.ink,
            size.edges
        );
        assert!(row.contains(tip), "{what}: {tip:?} leaves its row {row:?}");
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
    }
}

/// A clear button's tip stands left of the size, inside its row, clear of the section below.
#[test]
fn a_clear_tip_stays_inside_its_row_and_clear_of_the_section_below() {
    let opened = Opened::new(&with_storage(screens::storage_filled()), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let clear = opened.control(CLEARS[2]).edges;
        let plus = opened.control("Add folder").edges;
        let heading = opened.text("EXTRA FOLDERS").edges;
        let size = opened.text("34\u{a0}MB").edges;
        opened.headless.point_at(clear.centre());
        opened.settle();
        let tip = opened.tip().expect("the clear tip");
        assert!(
            tip.right <= clear.left && tip.right <= size.left,
            "{what}: {tip:?} left of {clear:?} and {size:?}"
        );
        assert!(
            !tip.overlaps(plus) && !tip.overlaps(heading),
            "{what}: {tip:?} over the section below {plus:?} {heading:?}"
        );
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
    }
}

/// A long build name under a part is cut in its row and stands whole in a tip.
#[test]
fn a_long_build_name_in_storage_stands_whole_in_a_tip() {
    let long = "A Very Long Build Name From Somewhere That Does Not Fit In Its Row At All Here";
    let mut page = screens::storage_filled();
    page.parts[0].builds[0].name = long.into();
    let opened = Opened::new(&with_storage(page), SIZES[1]);
    let drawn = opened.text(long);
    assert!(drawn.is_cut, "{:?} stands whole: {drawn:?}", SIZES[1]);
    opened.headless.point_at(drawn.edges.centre());
    opened.settle();
    assert!(
        opened.words().iter().any(|word| word == long),
        "the whole build name is not in the tip: {:?}",
        opened.words()
    );
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
}

/// A count that failed leaves every size unknown, never "0 B", and offers nothing to clear.
#[test]
fn a_failed_count_leaves_sizes_unknown_not_zero() {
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
    let opened = Opened::new(&with_storage(failed), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.settle();
        opened.text("Couldn't count /mnt/games/sixstar: permission denied.");
        assert!(
            drawn(&opened, "0\u{a0}B").is_empty(),
            "{what}: a part that was not counted shows 0 B"
        );
        assert_eq!(
            drawn(&opened, "…").len(),
            PARTS.len() + 1,
            "{what}: six rows and the total stay unknown"
        );
        assert_eq!(clears(&opened), Vec::<String>::new(), "{what}");
        opened.assert_tidy_in_view(&what);
    }
}

/// The Storage tab lists only the parts the system has: Windows drops Proton and Windows folder,
/// and its bar and sum cover the four rows that stand; macOS has no part row, bar or sum, only the
/// data folder.
#[test]
fn the_storage_rows_are_the_parts_the_system_has() {
    assert_eq!(
        StorageKind::for_platform(Platform::Linux),
        [
            StorageKind::GameData,
            StorageKind::Proton,
            StorageKind::WindowsFolder,
            StorageKind::ShaderCache,
            StorageKind::DownloadedUpdates,
            StorageKind::Logs,
        ]
    );
    assert_eq!(
        StorageKind::for_platform(Platform::Windows),
        [
            StorageKind::GameData,
            StorageKind::ShaderCache,
            StorageKind::DownloadedUpdates,
            StorageKind::Logs,
        ]
    );
    assert_eq!(StorageKind::for_platform(Platform::MacOs), []);

    let mut windows = with_storage(screens::storage_filled());
    windows.platform = Platform::Windows;
    let opened = Opened::new(&windows, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("Windows at {width}x{height}");
        let picture = at_rest(&opened, (width, height));
        let words = opened.words();
        for name in ["larp and saves", "Shader cache", "Downloads", "Logs"] {
            row_text(&opened, name);
        }
        for name in ["Proton", "Windows folder"] {
            assert!(
                !words.iter().any(|word| word == name),
                "{what}: a {name} row: {words:?}"
            );
        }
        let count = |colour: Rgb| {
            (0..picture.height)
                .map(|y| {
                    (0..picture.width)
                        .filter(|&x| picture.pixel(x, y) == colour)
                        .count()
                })
                .sum::<usize>()
        };
        for colour in [PURPLE, WINDOWS] {
            assert_eq!(count(colour), 0, "{what}: a part the system has not");
        }
        for colour in [PINK, SHADER] {
            assert!(
                count(colour) > 20,
                "{what}: no part of the bar in {colour:?}?"
            );
        }
        // The sum of the four shown sizes: 2.4 GB + 620 MB + 480 MB + 34 MB.
        assert!(
            drawn(&opened, "8.4\u{a0}GB").is_empty(),
            "{what}: the sum still counts the hidden rows"
        );
        assert!(
            words.iter().any(|word| word == "3.5\u{a0}GB"),
            "{what}: the sum does not cover the rows: {words:?}"
        );
        opened.assert_tidy_in_view(&what);
    }

    let mut macos = with_storage(screens::storage_filled());
    macos.platform = Platform::MacOs;
    opened.display(&macos);
    for (width, height) in SIZES {
        let what = format!("macOS at {width}x{height}");
        let picture = at_rest(&opened, (width, height));
        let words = opened.words();
        for name in [
            "larp and saves",
            "Proton",
            "Windows folder",
            "Shader cache",
            "Downloads",
        ] {
            assert!(
                !words.iter().any(|word| word == name),
                "{what}: a {name} row: {words:?}"
            );
        }
        for size in [
            "2.4\u{a0}GB",
            "1.8\u{a0}GB",
            "3.1\u{a0}GB",
            "620\u{a0}MB",
            "480\u{a0}MB",
            "34\u{a0}MB",
            "8.4\u{a0}GB",
        ] {
            assert!(
                drawn(&opened, size).is_empty(),
                "{what}: a size {size:?} on macOS"
            );
        }
        let count = |colour: Rgb| {
            (0..picture.height)
                .map(|y| {
                    (0..picture.width)
                        .filter(|&x| picture.pixel(x, y) == colour)
                        .count()
                })
                .sum::<usize>()
        };
        for colour in [PURPLE, WINDOWS] {
            assert_eq!(count(colour), 0, "{what}: a part on macOS");
        }
        opened.assert_tidy_in_view(&what);
    }
}

/// W3: a Storage row names an own build once, with a space before its owner, and a row cut at
/// its end shows the whole text in its tip.
#[test]
fn an_own_build_row_in_storage_shows_its_name_once_and_the_whole_line_in_its_tip() {
    let owner = "an-owner-name-that-is-far-too-long-for-its-row-at-either-size-of-window-now";
    let good = "larp-rtx (github.com/cixxwastaken) v0.5.2";
    let long = format!("larp-rtx (github.com/{owner}) v0.5.2");
    let mut page = screens::storage_filled();
    page.parts[0].builds = vec![
        StorageBuild {
            name: good.into(),
            bytes: 27 << 20,
        },
        StorageBuild {
            name: long.clone(),
            bytes: 10 << 20,
        },
    ];
    let opened = Opened::new(&with_storage(page), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        opened.text(good);
        let cut = opened
            .texts()
            .into_iter()
            .find(|text| text.text == long && text.is_cut)
            .unwrap_or_else(|| panic!("{what}: the long row is not cut: {:?}", opened.words()));
        assert!(
            cut.text.contains("larp-rtx (github.com/"),
            "{what}: the space before the owner is gone: {:?}",
            cut.text
        );
        assert!(
            !opened
                .texts()
                .iter()
                .any(|text| text.text == long && !text.is_cut),
            "{what}: the whole long row stands outside a tip: {:?}",
            opened.words()
        );
        opened.headless.point_at(cut.edges.centre());
        opened.settle();
        assert!(
            opened
                .texts()
                .iter()
                .any(|text| text.text == long && !text.is_cut),
            "{what}: the cut row's tip lacks the whole line: {:?}",
            opened.words()
        );
    }
}
