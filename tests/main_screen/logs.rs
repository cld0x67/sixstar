use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use sixstar::engine::state::history;
use sixstar::ui::{
    CopiedReport, Event, Game, Group, LogLines, LogText, Logs, Report, ReportNote, ReportState,
    Screen,
};
use slint::platform::Key;

use crate::common::screens::{self, SIZES};
use crate::common::tree::{DrawnText, painted, scroll_boxes};
use crate::look::lowest_contrast;
use crate::opened::Opened;

const FAULT: &str = "Internal error. Send the report from Logs.";
const COPIED: &str = "Copied, with your user name, computer name and home folder removed where \
                      found. Check it before sharing.";

fn pictures() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    dir
}

fn save(opened: &Opened, name: &str, (width, height): (u16, u16)) {
    let picture = opened.headless.picture(width, height);
    picture.write(&pictures().join(format!("{name}-{width}x{height}.ppm")));
}

/// Every drawn text stands out from what is behind it.
fn contrast_all(opened: &Opened, (width, height): (u16, u16), what: &str) {
    let picture = opened.headless.picture(width, height);
    let texts = opened.texts();
    for (index, text) in texts.iter().enumerate() {
        let contrast = lowest_contrast(opened, &picture, &texts, index);
        assert!(contrast >= 4.5, "{what}: {contrast:.2} for {text:?}");
    }
}

/// The accessible name of a game of the sample, from its lines and figures.
fn sample_name(game: &Game, first: &str, second: &str) -> String {
    screens::row_name(game, first, second)
}

fn sample_first(index: usize) -> &'static str {
    [
        "2 minutes ago - The game crashed.",
        "3 hours ago - The game was stopped.",
        "2 days ago - The game was stopped.",
    ][index]
}

fn sample_second(index: usize) -> &'static str {
    [
        "larp v1.3.0 - High - 14 min",
        "larp v1.3.0 - Balanced - 22 min",
        "larp v1.3.0 - High - 50 min",
    ][index]
}

fn sample_row(screen: &Screen, index: usize) -> String {
    sample_name(
        &screen.logs.games[index],
        sample_first(index),
        sample_second(index),
    )
}

/// The first line of a game of the sixty-game sample, `index` steps of four hours and two minutes
/// back.
fn sixty_first(index: usize) -> String {
    let hours = index * 4 + 1;
    let when = if hours < 24 {
        if hours == 1 {
            "1 hour ago".to_owned()
        } else {
            format!("{hours} hours ago")
        }
    } else {
        let days = hours / 24;
        if days == 1 {
            "1 day ago".to_owned()
        } else {
            format!("{days} days ago")
        }
    };
    format!("{when} - The game closed normally.")
}

fn sixty_second(index: usize) -> String {
    let preset = if index.is_multiple_of(2) {
        "High"
    } else {
        "Balanced"
    };
    format!("larp v1.3.0 - {preset} - 50 min")
}

/// The accessible name of a game of the sixty-game sample.
fn sixty_row(screen: &Screen, index: usize) -> String {
    screens::row_name(
        &screen.logs.games[index],
        &sixty_first(index),
        &sixty_second(index),
    )
}

/// A line's beginning and its last 14 letters, which a line shortened in its middle keeps.
fn split_tail(line: &str) -> (String, String) {
    let end_at = line
        .char_indices()
        .rev()
        .nth(14 - 1)
        .map_or(0, |(at, _)| at);
    let (start, end) = line.split_at(end_at);
    (start.to_owned(), end.to_owned())
}

/// The box around the rows of the list, which shows only the rows in view.
fn list_box(opened: &Opened, row: &str) -> crate::common::tree::Edges {
    let edges = opened.control(row).edges;
    scroll_boxes(&opened.window)
        .into_iter()
        .find(|scroll_box| scroll_box.overlaps(edges))
        .unwrap_or_else(|| panic!("no list box around {row}"))
}

/// The drawn texts of one line of a game row: the whole line where it fits, or its beginning and
/// its end where it gives way in the middle.
fn line_texts(opened: &Opened, line: &str) -> Vec<DrawnText> {
    let whole: Vec<DrawnText> = opened
        .texts()
        .into_iter()
        .filter(|text| text.text == line)
        .collect();
    if !whole.is_empty() {
        return whole;
    }
    let (start, end) = split_tail(line);
    vec![opened.text(&start), opened.text(&end)]
}

/// The colour every drawn part of a game row's line takes.
fn line_color(opened: &Opened, line: &str) -> [u8; 3] {
    let texts = line_texts(opened, line);
    let color = texts[0].color;
    for text in &texts {
        assert_eq!(
            text.color, color,
            "{:?} and {:?} are not one colour",
            text.text, texts[0].text
        );
    }
    color
}

/// The middle-shortened pieces of these lines that a cut may leave on the page.
fn pieces_of(lines: &[&str]) -> Vec<String> {
    lines
        .iter()
        .flat_map(|line| {
            let (start, end) = split_tail(line);
            [start, end]
        })
        .collect()
}

/// PB4-b and the brief: pictures with none, one and sixty games, with the column names once above
/// the list, five whole rows at 1000x680 and three at 760x560, and the chosen row's figures on its
/// white bar as dark as its other text.
#[test]
fn logs_page_pictures_none_one_and_sixty_games() {
    let now = SystemTime::now();
    let opened = Opened::new(&screens::logs(now), SIZES[0]);
    let sixty = screens::logs_sixty(now);
    let mut pieces = Vec::new();
    for index in 0..60 {
        for line in [sixty_first(index), sixty_second(index)] {
            let (start, end) = split_tail(&line);
            pieces.extend([start, end]);
        }
    }
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let what = format!("{width}x{height}");

        // Nothing played yet: one plain line in the list's place, no box, no COMPARE.
        opened.display(&screens::logs_none());
        save(&opened, "logs-none", (width, height));
        opened.text("No game was started yet.");
        for absent in [
            "Compare games",
            "Show the log",
            "Show the report",
            "Copy report",
            "Save report",
        ] {
            assert!(
                !opened.controls().iter().any(|node| node.name == absent),
                "{what}: {absent} stands before any game"
            );
        }
        assert!(
            !opened.words().iter().any(|word| word == "AVERAGE FPS"),
            "{what}: column names before any game"
        );
        opened.assert_tidy_in_view(&format!("none {what}"));
        contrast_all(&opened, (width, height), &format!("none {what}"));

        // One game: its two lines, its figures without their unit, and the names once above.
        let one = screens::logs_one(now);
        opened.display(&one);
        save(&opened, "logs-one", (width, height));
        let first = line_texts(&opened, "3 hours ago - The game crashed.");
        opened.text("larp v1.3.0 - High - 14 min");
        opened.text("AVERAGE FPS");
        opened.text("LOWEST FPS");
        opened.text("VIDEO MEMORY");
        opened.text("60");
        opened.text("52");
        opened.text("9.4\u{a0}GB");
        assert!(
            !opened
                .words()
                .iter()
                .any(|word| word.contains("FPS") && word != "AVERAGE FPS" && word != "LOWEST FPS"),
            "{what}: the unit in a cell"
        );
        let rows = opened.starts();
        assert_eq!(rows.len(), 1, "{what}: one row");
        assert_eq!(rows[0].checked, Some(true), "{what}: the newest is chosen");
        assert!(rows[0].enabled, "{what}");
        let header = opened.text("AVERAGE FPS");
        assert!(
            header.edges.bottom <= first[0].edges.top,
            "{what}: the header {header:?} over the row {first:?}"
        );
        let one_pieces = pieces_of(&["3 hours ago - The game crashed."]);
        opened.assert_tidy_in_view_cutting(&format!("one {what}"), |text| {
            one_pieces.contains(&text.text)
        });
        contrast_all(&opened, (width, height), &format!("one {what}"));

        // Sixty games: the newest chosen, only the rows in view made, whole rows at the list's
        // end.
        opened.display(&sixty);
        save(&opened, "logs-sixty", (width, height));
        let made = opened.starts();
        let visible = width == 1000;
        let want = if visible { 5 } else { 3 };
        assert_eq!(made.len(), want, "{what}: rows in view");
        assert_eq!(made[0].checked, Some(true), "{what}: the newest is chosen");
        assert!(
            made.iter().skip(1).all(|row| row.checked == Some(false)),
            "{what}"
        );
        let frame = list_box(&opened, &sixty_row(&sixty, 0));
        let whole = made
            .iter()
            .filter(|row| {
                row.edges.top >= frame.top - 0.5 && row.edges.bottom <= frame.bottom + 0.5
            })
            .count();
        assert_eq!(
            whole, want,
            "{what}: whole rows between {frame:?} and {made:?}"
        );
        let total = opened
            .controls()
            .iter()
            .filter(|node| node.name.contains("larp v1.3.0 -"))
            .count();
        assert!(total < 40, "{what}: {total} of sixty rows were made");
        opened.assert_tidy_in_view_cutting(&format!("sixty {what}"), |text| {
            pieces.contains(&text.text)
        });
        contrast_all(&opened, (width, height), &format!("sixty {what}"));
    }

    // Tab walks the sixty rows and brings the last one into view; the wheel reaches both ends.
    opened.headless.resize(1000, 680);
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    drop(opened.headless.picture(1000, 680));
    let sixty = screens::logs_sixty(now);
    let first = sixty_row(&sixty, 0);
    let last = sixty_row(&sixty, 59);
    opened.clear_focus();
    opened.tab_to(&first);
    opened.settle();
    for _ in 1..60 {
        opened.headless.press(Key::Tab);
        opened.settle();
    }
    assert_eq!(opened.focused().as_deref(), Some(last.as_str()));
    let edges = opened.focused_node().expect("the focused row").edges;
    assert!(
        edges.top >= 0.0 && edges.bottom <= 680.0,
        "the last row came into view at {edges:?}"
    );
    let made = opened
        .controls()
        .iter()
        .filter(|node| node.name.contains("larp v1.3.0 -"))
        .count();
    assert!(made < 40, "{made} rows were made while walking them");

    let box_edges = list_box(&opened, &last);
    let point = (box_edges.centre().0, box_edges.centre().1);
    for _ in 0..200 {
        opened.headless.scroll(point, 1000.0);
        opened.settle();
        if opened.starts().iter().any(|node| node.name == first) {
            break;
        }
    }
    assert!(
        opened.starts().iter().any(|node| node.name == first),
        "the wheel never reached the first row"
    );
    for _ in 0..200 {
        opened.headless.scroll(point, -1000.0);
        opened.settle();
        if opened.starts().iter().any(|node| node.name == last) {
            break;
        }
    }
    assert!(
        opened.starts().iter().any(|node| node.name == last),
        "the wheel never reached the last row"
    );
}

/// PB4-b: every game stands as a row with when and how it ended, its build, version, preset and
/// length, and its three figures in columns that line up over all rows; a cell is never cut and an
/// absent figure leaves its cell empty.
#[test]
fn game_rows_show_three_aligned_columns_without_cut_cells() {
    let now = SystemTime::now();
    let mut screen = screens::logs(now);
    screen.logs.games = vec![
        screens::game(
            now,
            0,
            "larp",
            "v1.3.0",
            Some("High"),
            Some(14 * 60),
            Some(998),
            Some(997),
            Some("24.0\u{a0}GB"),
            Some(history::Ending::Crashed),
            true,
        ),
        screens::game(
            now,
            3,
            "larp",
            "v1.3.0",
            Some("Balanced"),
            Some(60),
            None,
            None,
            None,
            Some(history::Ending::Crashed),
            true,
        ),
        screens::game(now, 50, "", "", None, None, None, None, None, None, true),
    ];
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let what = format!("{width}x{height}");
        opened.text("AVERAGE FPS");
        opened.text("LOWEST FPS");
        opened.text("VIDEO MEMORY");
        let average = opened.text("998");
        let lowest = opened.text("997");
        let memory = opened.text("24.0\u{a0}GB");
        assert!(!average.is_cut, "{what}: {average:?}");
        assert!(!lowest.is_cut, "{what}: {lowest:?}");
        assert!(!memory.is_cut, "{what}: {memory:?}");
        let headers = [
            ("AVERAGE FPS", average.edges.right, "998"),
            ("LOWEST FPS", lowest.edges.right, "997"),
            ("VIDEO MEMORY", memory.edges.right, "24.0 GB"),
        ];
        for (header, cell_right, value) in headers {
            let drawn = opened.text(header);
            assert!(
                (drawn.edges.right - cell_right).abs() < 0.5,
                "{what}: {value} ends at {cell_right} against {}'s {:?}",
                header,
                drawn.edges
            );
        }
        // The chosen row's words and figures are as dark as the rest of its text.
        assert_eq!(average.color, [0x24, 0x24, 0x30], "{what}: the chosen cell");
        assert_eq!(
            opened.text("larp v1.3.0 - High - 14 min").color,
            [0x24, 0x24, 0x30],
            "{what}: the chosen second line"
        );
        assert_eq!(
            line_color(&opened, "2 minutes ago - The game crashed."),
            [0x24, 0x24, 0x30],
            "{what}: the chosen first line"
        );
        // An unchosen row's text is white and quiet body; a game that never reached its world
        // has no figures.
        assert_eq!(
            line_color(&opened, "3 hours ago - The game crashed."),
            [0xF9; 3],
            "{what}"
        );
        assert_eq!(
            opened.text("larp v1.3.0 - Balanced - 1 min").color,
            [0xE1, 0xDE, 0xE0],
            "{what}"
        );
        assert!(
            !opened.words().iter().any(|word| word == "0" || word == "—"),
            "{what}: an empty figure shows something"
        );
        // The last row, known only by its log, has no second line.
        opened.text("2 days ago");
        assert_eq!(
            opened
                .control(&screens::row_name(&screen.logs.games[2], "2 days ago", ""))
                .checked,
            Some(false),
            "{what}: a log-only row names no build"
        );
        let pieces = pieces_of(&[
            "2 minutes ago - The game crashed.",
            "3 hours ago - The game crashed.",
        ]);
        opened.assert_tidy_in_view_cutting(&format!("columns {what}"), |text| {
            pieces.contains(&text.text)
        });
    }

    // The row answers a click and the keyboard with its index, and a screen reader hears its
    // whole row.
    let name = screens::row_name(
        &screen.logs.games[1],
        "3 hours ago - The game crashed.",
        "larp v1.3.0 - Balanced - 1 min",
    );
    opened.headless.click(opened.control(&name).edges.centre());
    assert_eq!(opened.events(), [Event::PickGame(1)]);
    opened.invoke(&name);
    assert_eq!(opened.events(), [Event::PickGame(1)]);
}

/// Rule 4: the words at the left give way first, in their middle, and the whole lines show while
/// the pointer or the keyboard is on the row.
#[test]
fn a_long_line_shortens_in_its_middle_and_shows_whole_on_hover_and_focus() {
    let now = SystemTime::now();
    let long_first = "A Very Long Build Name";
    let long_version = "v1.2.345";
    let long_preset = "Another Very Long Preset Name";
    let second = format!("{long_first} {long_version} - {long_preset} - 14 min");
    let first = "20000 days ago - The game closed normally.";
    let mut screen = screens::logs(now);
    screen.logs.games = vec![screens::game(
        now,
        0,
        long_first,
        long_version,
        Some(long_preset),
        Some(14 * 60),
        Some(60),
        Some(52),
        Some("9.4\u{a0}GB"),
        Some(history::Ending::ByItself),
        true,
    )];
    screen.logs.games[0].started = now
        .checked_sub(Duration::from_hours(480_000))
        .expect("a time after 1970");
    let name = screens::row_name(&screen.logs.games[0], first, &second);
    let opened = Opened::new(&screen, (760, 560));
    let (first_start, first_end) = split_tail(first);
    let (second_start, second_end) = split_tail(&second);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let what = format!("{width}x{height}");
        assert!(
            !opened.words().iter().any(|word| word == &second),
            "{what}: the whole second line before anyone asks"
        );
        // The second line is shortened in its middle: its end whole, its beginning cut.
        let end = opened.text(&second_end);
        assert!(!end.is_cut, "{what}: {end:?}");
        let start = opened.text(&second_start);
        assert!(start.is_cut, "{what}: the beginning is cut: {start:?}");
        assert!(
            start.edges.right <= end.edges.left + 0.5,
            "{what}: {:?} before {:?}",
            start.edges,
            end.edges
        );
        assert!(
            end.edges.right <= opened.text("AVERAGE FPS").edges.left + 0.5,
            "{what}: the end stays clear of the columns"
        );
        let mut cut = vec![second_start.as_str(), second_end.as_str()];
        if width == 760 {
            // The first line is too long here too, and keeps its own middle cut.
            let end = opened.text(&first_end);
            assert!(!end.is_cut, "{what}: {end:?}");
            let start = opened.text(&first_start);
            assert!(start.is_cut, "{what}: {start:?}");
            cut.extend([first_start.as_str(), first_end.as_str()]);
        }
        opened.assert_tidy_in_view_cutting(&format!("long line {what}"), |text| {
            cut.contains(&text.text.as_str())
        });

        // Under the pointer the whole lines show, inside the window.
        let row = opened.control(&name).edges;
        opened.headless.point_at(row.centre());
        opened.settle();
        let whole = opened.text(&second);
        assert!(
            !whole.is_cut && !whole.is_clipped,
            "{what}: hover: {whole:?}"
        );
        assert!(
            whole.edges.left >= 0.0
                && whole.edges.right <= f32::from(width)
                && whole.edges.bottom <= f32::from(height),
            "{what}: hover leaves the window: {whole:?}"
        );
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        assert!(
            !opened.words().iter().any(|word| word == &second),
            "{what}: the whole line stayed after the pointer left"
        );

        // Under the keyboard the whole lines show too, with the row's ring; leaving hides them.
        opened.clear_focus();
        opened.tab_to(&name);
        opened.settle();
        let whole = opened.text(&second);
        assert!(
            !whole.is_cut && !whole.is_clipped,
            "{what}: focus: {whole:?}"
        );
        opened.clear_focus();
        opened.settle();
        assert!(
            !opened.words().iter().any(|word| word == &second),
            "{what}: the whole line stays: {:?}",
            opened.words()
        );
    }
}

/// The box's bar: LOG and REPORT as two small choices, COPY and SAVE at the right. A row without
/// a log opens on REPORT and says in the log's place that its log is no longer kept; a game known
/// only by its log has no report.
#[test]
fn a_row_without_a_log_opens_on_report_and_log_says_it_is_gone() {
    let now = SystemTime::now();
    let screen = screens::logs_no_log(now);
    let opened = Opened::new(&screen, SIZES[0]);
    let pieces = pieces_of(&["3 hours ago - The game crashed."]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let what = format!("{width}x{height}");
        save(&opened, "logs-no-log", (width, height));
        opened.text("SixStar's report of a run.");
        opened.text("the log of this run is no longer kept.");
        let log = opened.control("Show the log");
        let report = opened.control("Show the report");
        let copy = opened.control("Copy report");
        let save_button = opened.control("Save report");
        assert_eq!(log.checked, Some(false), "{what}");
        assert_eq!(report.checked, Some(true), "{what}: opens on REPORT");
        assert!(log.enabled && report.enabled, "{what}");
        assert!(copy.enabled && save_button.enabled, "{what}");
        assert!(
            log.edges.right <= report.edges.left
                && copy.edges.left < save_button.edges.left
                && report.edges.right < copy.edges.left,
            "{what}: the bar's controls overlap: {log:?} {report:?} {copy:?} {save_button:?}"
        );
        assert!(
            log.edges.top >= opened.text("AVERAGE FPS").edges.bottom,
            "{what}: the bar stands under the list"
        );
        opened.assert_tidy_in_view_cutting(&format!("no log {what}"), |text| {
            pieces.contains(&text.text)
        });
        contrast_all(&opened, (width, height), &format!("no log {what}"));
    }

    // The choices report their events, by click and as a screen reader presses them.
    opened
        .headless
        .click(opened.control("Show the log").edges.centre());
    assert_eq!(opened.events(), [Event::ShowLog]);
    opened.invoke("Show the report");
    assert_eq!(opened.events(), [Event::ShowReport]);

    // LOG says the log is no longer kept, and COPY and SAVE wait for the report.
    let mut gone = screen;
    gone.logs.showing_report = false;
    gone.logs.text = LogText::Gone;
    opened.display(&gone);
    opened.text("The log of this run is no longer kept.");
    assert_eq!(opened.control("Show the log").checked, Some(true));
    assert!(!opened.control("Copy report").enabled);
    assert!(!opened.control("Save report").enabled);
    opened.assert_tidy_in_view_cutting("log gone", |text| pieces.contains(&text.text));

    // A game known only by its log has no report: REPORT, COPY and SAVE stay dimmed.
    let mut log_only = screens::logs_one(now);
    log_only.logs.games[0] =
        screens::game(now, 3, "", "", None, None, None, None, None, None, true);
    opened.display(&log_only);
    assert_eq!(opened.control("Show the log").checked, Some(true));
    assert!(opened.control("Show the log").enabled);
    assert!(!opened.control("Show the report").enabled);
    assert!(!opened.control("Copy report").enabled);
    assert!(!opened.control("Save report").enabled);
    opened.assert_tidy_in_view("log only");
}

/// One game in the middle chosen, its report in the box.
#[test]
fn one_in_the_middle_chosen_with_report_picture() {
    let now = SystemTime::now();
    let mut screen = screens::logs(now);
    screen.logs.chosen = 1;
    screen.logs.showing_report = true;
    screen.logs.report = screens::logs_report(now).logs.report;
    let opened = Opened::new(&screen, SIZES[0]);
    let chosen = sample_row(&screen, 1);
    let above = sample_row(&screen, 0);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let what = format!("{width}x{height}");
        save(&opened, "logs-middle-report", (width, height));
        assert_eq!(opened.control(&above).checked, Some(false), "{what}");
        assert_eq!(opened.control(&chosen).checked, Some(true), "{what}");
        opened.text("SixStar's report of a run.");
        opened.text("the game started");
        assert_eq!(
            line_color(&opened, sample_first(1)),
            [0x24, 0x24, 0x30],
            "{what}: the chosen row's first line"
        );
        assert_eq!(
            line_color(&opened, sample_first(0)),
            [0xF9; 3],
            "{what}: an unchosen row's first line"
        );
        assert_eq!(opened.control("Show the report").checked, Some(true));
        let pieces = pieces_of(&[sample_first(0), sample_first(1)]);
        opened.assert_tidy_in_view_cutting(&format!("middle report {what}"), |text| {
            pieces.contains(&text.text)
        });
        contrast_all(&opened, (width, height), &format!("middle report {what}"));
    }
}

/// PB4-b: COMPARE puts the groups in the place of the list and the box: each group's build,
/// version and preset, its count under it, its lowest and highest average in the columns that
/// line up, and one sentence for each pair set against each other.
#[test]
fn compare_groups_show_differences_spread_and_too_few_with_pictures() {
    let now = SystemTime::now();
    let opened = Opened::new(&screens::logs(now), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let what = format!("{width}x{height}");

        // A difference between two groups whose ranges do not overlap.
        let difference = screens::compare_screen(now, 4, 4, false);
        opened.display(&difference);
        save(&opened, "logs-compare-difference", (width, height));
        opened.text("larp v1.3.0 - High");
        opened.text("larp v1.3.0 - Balanced");
        assert_eq!(
            opened
                .words()
                .iter()
                .filter(|word| *word == "4 sessions")
                .count(),
            2,
            "{what}: each group's count"
        );
        opened.text(
            "larp v1.3.0 - High is 12 FPS faster than larp v1.3.0 - Balanced (60 against 48 \
             FPS average).",
        );
        // The highest and lowest averages stand in the comparison's own two columns, that line up
        // above them, and no empty video-memory column stands beside them.
        let highest = opened.text("HIGHEST AVERAGE FPS").edges.right;
        let lowest = opened.text("LOWEST AVERAGE FPS").edges.right;
        for (value, header_right) in [
            ("68", highest),
            ("50", highest),
            ("55", lowest),
            ("40", lowest),
        ] {
            let drawn = opened.text(value);
            assert!(
                (drawn.edges.right - header_right).abs() < 0.5,
                "{what}: {value} ends at {} against {header_right}",
                drawn.edges.right
            );
        }
        for absent in ["AVERAGE FPS", "LOWEST FPS", "VIDEO MEMORY"] {
            assert!(
                !opened.words().iter().any(|word| word == absent),
                "{what}: {absent} above the comparison"
            );
        }
        // The list and the box are gone: only the heading's BACK stands on the page.
        assert!(opened.starts().is_empty(), "{what}: game rows in compare");
        for absent in [
            "Show the log",
            "Show the report",
            "Copy report",
            "Save report",
        ] {
            assert!(
                !opened.controls().iter().any(|node| node.name == absent),
                "{what}: {absent} in compare"
            );
        }
        assert!(opened.control("Back to games").enabled, "{what}");
        opened.assert_tidy_in_view(&format!("compare difference {what}"));
        contrast_all(
            &opened,
            (width, height),
            &format!("compare difference {what}"),
        );

        // Two groups whose runs spread too much to tell.
        let spread = screens::compare_screen(now, 4, 4, true);
        opened.display(&spread);
        save(&opened, "logs-compare-spread", (width, height));
        opened.text(
            "The runs spread too much to tell between larp v1.3.0 - High and larp v1.3.0 - \
             Balanced.",
        );
        assert_eq!(
            opened
                .words()
                .iter()
                .filter(|word| *word == "4 sessions")
                .count(),
            2,
            "{what}"
        );
        opened.assert_tidy_in_view(&format!("compare spread {what}"));

        // A group with too few runs.
        let few = screens::compare_screen(now, 2, 4, false);
        opened.display(&few);
        save(&opened, "logs-compare-too-few", (width, height));
        opened.text("2 sessions");
        opened.text("4 sessions");
        opened.text("Too few runs to tell between larp v1.3.0 - High and larp v1.3.0 - Balanced.");
        opened.assert_tidy_in_view(&format!("compare too few {what}"));
    }

    // COMPARE is dimmed below two groups and enabled with two; BACK goes back and reports it.
    let mut one = screens::logs_one(now);
    one.logs.groups = vec![Group {
        build: "larp".into(),
        version: "v1.3.0".into(),
        preset: Some("High".into()),
        count: 1,
        lowest: "60".into(),
        highest: "60".into(),
        lines: Vec::new(),
    }];
    opened.display(&one);
    assert!(!opened.control("Compare games").enabled);
    let ready = screens::compare_screen(now, 4, 4, false);
    let mut listed = ready.clone();
    listed.logs.comparing = false;
    opened.display(&listed);
    let compare = opened.control("Compare games");
    assert!(compare.enabled);
    opened.headless.click(compare.edges.centre());
    assert_eq!(opened.events(), [Event::ToggleCompare]);
    opened.display(&ready);
    let back = opened.control("Back to games");
    opened.headless.click(back.edges.centre());
    assert_eq!(opened.events(), [Event::ToggleCompare]);
    opened.invoke("Back to games");
    assert_eq!(opened.events(), [Event::ToggleCompare]);

    // The keyboard reaches BACK with its ring and Enter presses it; Page Down scrolls the groups
    // and Home returns to the first.
    opened.headless.resize(1000, 680);
    opened.display(&ready);
    opened.clear_focus();
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    let without = opened.headless.picture(1000, 680);
    opened.tab_to("Back to games");
    opened.settle();
    let with = opened.headless.picture(1000, 680);
    assert!(with.difference(&without).is_some(), "no ring on BACK");
    opened.headless.press(Key::Return);
    assert_eq!(opened.events(), [Event::ToggleCompare]);

    let mut many = screens::logs_games(now, 4);
    many.logs.groups = (0..12)
        .map(|index| Group {
            build: format!("build{index}"),
            version: "v1.0".into(),
            preset: Some("High".into()),
            count: 3,
            lowest: "40".into(),
            highest: "50".into(),
            lines: Vec::new(),
        })
        .collect();
    many.logs.comparing = true;
    opened.headless.resize(760, 560);
    opened.display(&many);
    drop(opened.headless.picture(760, 560));
    opened.clear_focus();
    opened.headless.point_at((1.0, 1.0));
    opened.tab_to("Back to games");
    opened.settle();
    for _ in 0..12 {
        opened.headless.press(Key::PageDown);
        opened.settle();
        if opened
            .words()
            .iter()
            .any(|word| word == "build11 v1.0 - High")
        {
            break;
        }
    }
    opened.text("build11 v1.0 - High");
    opened.headless.press(Key::Home);
    opened.settle();
    opened.text("build0 v1.0 - High");
}

/// Rule 7: nothing on the page moves when a game is chosen, a report is being made or COMPARE
/// goes back; the list comes back as it was left.
#[test]
fn nothing_moves_when_a_game_is_chosen_a_report_is_made_or_compare_goes_back() {
    let now = SystemTime::now();
    let base = screens::logs(now);
    let opened = Opened::new(&base, (1000, 680));
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    let geometry = |opened: &Opened| -> Vec<(String, crate::common::tree::Edges)> {
        let mut items: Vec<(String, crate::common::tree::Edges)> =
            ["AVERAGE FPS", "LOWEST FPS", "VIDEO MEMORY"]
                .into_iter()
                .map(|name| (name.to_owned(), opened.text(name).edges))
                .collect();
        for name in [
            "Show the log",
            "Show the report",
            "Copy report",
            "Save report",
        ] {
            items.push((name.to_owned(), opened.control(name).edges));
        }
        for row in opened.starts() {
            items.push((row.name, row.edges));
        }
        items
    };
    let before = geometry(&opened);

    // Choosing a row in the middle: the same columns, box controls and row edges.
    let mut middle = base.clone();
    middle.logs.chosen = 1;
    opened.display(&middle);
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    assert_eq!(geometry(&opened), before, "choosing a row moved the page");
    assert_eq!(opened.control(&sample_row(&base, 1)).checked, Some(true));

    // A report being made, then ready: the controls keep their place.
    let mut reading = middle;
    reading.logs.showing_report = true;
    reading.logs.report = Report {
        state: ReportState::Reading,
    };
    opened.display(&reading);
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    opened.text("Making the report…");
    assert_eq!(
        geometry(&opened),
        before,
        "a report being made moved the page"
    );
    let mut ready = reading;
    ready.logs.report = screens::logs_report(now).logs.report;
    opened.display(&ready);
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    let first_line = opened.text("SixStar's report of a run.").edges;
    assert_eq!(geometry(&opened), before, "a ready report moved the page");

    // The note under the report takes its own strip and moves nothing.
    let mut noted = ready;
    if let ReportState::Ready(view) = &mut noted.logs.report.state {
        view.note = Some(ReportNote {
            text: "Report saved to ~/report.zip.".to_owned(),
            failed: false,
        });
    }
    opened.display(&noted);
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    opened.text("Report saved to ~/report.zip.");
    assert_eq!(geometry(&opened), before, "a note moved the page");
    assert_eq!(
        opened.text("SixStar's report of a run.").edges,
        first_line,
        "a note moved the report's lines"
    );

    // COMPARE and BACK keep the heading's button in its place.
    let mut listed = screens::compare_screen(now, 4, 4, false);
    listed.logs.comparing = false;
    opened.display(&listed);
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    let compare = opened.control("Compare games").edges;
    let mut comparing = listed;
    comparing.logs.comparing = true;
    opened.display(&comparing);
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    assert_eq!(
        (
            opened.control("Back to games").edges.right,
            opened.control("Back to games").edges.top,
            opened.control("Back to games").edges.bottom,
        ),
        (compare.right, compare.top, compare.bottom),
        "COMPARE moved when it read BACK"
    );

    // The list comes back as it was left: the same rows in view after COMPARE.
    let sixty = screens::logs_sixty(now);
    opened.display(&sixty);
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    drop(opened.headless.picture(1000, 680));
    let box_edges = list_box(&opened, &sixty_row(&sixty, 0));
    let point = box_edges.centre();
    for _ in 0..10 {
        opened.headless.scroll(point, -300.0);
        opened.settle();
        if !opened
            .starts()
            .iter()
            .any(|row| row.name == sixty_row(&sixty, 0))
        {
            break;
        }
    }
    let left: Vec<String> = opened.starts().into_iter().map(|row| row.name).collect();
    assert!(!left.is_empty(), "the list scrolled out of view");
    assert!(
        !left.contains(&sixty_row(&sixty, 0)),
        "the first row stayed in view"
    );
    let mut sixty_compare = comparing;
    sixty_compare.logs.games = sixty.logs.games.clone();
    sixty_compare.logs.chosen = sixty.logs.chosen;
    opened.display(&sixty_compare);
    opened.settle();
    opened.display(&sixty);
    opened.settle();
    let back: Vec<String> = opened.starts().into_iter().map(|row| row.name).collect();
    assert_eq!(back, left, "the list did not come back as it was left");
}

/// The report's COPY and SAVE: the clipboard takes the text once, the note takes its own strip,
/// and the keyboard reaches the bar's controls in reading order.
#[test]
fn a_report_copies_once_saves_and_the_keyboard_walks_the_bar() {
    let now = SystemTime::now();
    let screen = screens::logs_report(now);
    let opened = Opened::new(&screen, SIZES[0]);
    let row = screens::row_name(
        &screen.logs.games[0],
        "3 hours ago - The game crashed.",
        "larp v1.3.0 - High - 14 min",
    );
    let pieces = pieces_of(&["3 hours ago - The game crashed."]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let what = format!("{width}x{height}");
        opened.text("SixStar's report of a run.");
        opened.text("Read it before you share it.");
        opened.text("run: 2026-12-24 14:22 UTC, 14 min, ended by itself");
        opened.text("the log of this run (sixstar-run-000001.log):");
        opened.text("the game started");
        let copy = opened.control("Copy report");
        let save = opened.control("Save report");
        assert!(copy.enabled && save.enabled, "{what}");
        assert!(copy.edges.left < save.edges.left, "{what}");
        opened.assert_tidy_in_view_cutting(&format!("report {what}"), |text| {
            pieces.contains(&text.text)
        });
    }
    opened.headless.resize(1000, 680);
    opened.display(&screen);

    // The list row answers a click; the choices and the two buttons report their events.
    opened.headless.click(opened.control(&row).edges.centre());
    assert_eq!(opened.events(), [Event::PickGame(0)]);
    opened
        .headless
        .click(opened.control("Show the log").edges.centre());
    assert_eq!(opened.events(), [Event::ShowLog]);
    opened
        .headless
        .click(opened.control("Show the report").edges.centre());
    assert_eq!(opened.events(), [Event::ShowReport]);
    opened
        .headless
        .click(opened.control("Copy report").edges.centre());
    assert_eq!(opened.events(), [Event::CopyReport]);
    opened
        .headless
        .click(opened.control("Save report").edges.centre());
    assert_eq!(opened.events(), [Event::SaveReport]);
    opened.invoke("Save report");
    assert_eq!(opened.events(), [Event::SaveReport]);

    // Tab walks the row, the two choices, COPY and SAVE, and back; each is pressed by key.
    opened.clear_focus();
    opened.headless.point_at((1.0, 1.0));
    opened.tab_to(&row);
    opened.settle();
    for want in [
        "Show the log",
        "Show the report",
        "Copy report",
        "Save report",
    ] {
        opened.headless.press(Key::Tab);
        assert_eq!(opened.focused().as_deref(), Some(want));
    }
    opened.headless.press(Key::Backtab);
    assert_eq!(opened.focused().as_deref(), Some("Copy report"));
    opened.headless.press(Key::Return);
    assert_eq!(opened.events(), [Event::CopyReport]);
    opened.headless.press(Key::Tab);
    opened.headless.press(Key::Space);
    assert_eq!(opened.events(), [Event::SaveReport]);

    // The copied confirmation shows once, and the clipboard receives the text once.
    let with_copy = |number, text: &str, note: Option<&str>| {
        let mut view = match &screen.logs.report.state {
            ReportState::Ready(view) => (**view).clone(),
            _ => unreachable!("the sample report is ready"),
        };
        view.copied = Some(CopiedReport {
            number,
            text: Arc::from(text),
        });
        view.note = note.map(|note| ReportNote {
            text: note.to_owned(),
            failed: false,
        });
        Screen {
            logs: Logs {
                report: Report {
                    state: ReportState::Ready(Box::new(view)),
                },
                ..screen.logs.clone()
            },
            ..screen.clone()
        }
    };
    opened.display(&with_copy(1, "the report's text", None));
    assert_eq!(
        opened.headless.copied().as_deref(),
        Some("the report's text")
    );
    opened.text(COPIED);
    opened.assert_tidy_in_view("copied");
    opened.display(&with_copy(
        1,
        "the report's text",
        Some("Report saved to ~/report.zip."),
    ));
    assert_eq!(opened.headless.copied(), None, "copied again by itself");
    opened.text("Report saved to ~/report.zip.");
    opened.assert_tidy_in_view("saved");
    opened.display(&with_copy(2, "the report's text", None));
    assert_eq!(
        opened.headless.copied().as_deref(),
        Some("the report's text")
    );
    opened.display(&screen);
    assert!(!opened.words().iter().any(|word| word == COPIED));
}

/// PB4-b and the brief: a full history of five hundred games opens without freezing the window, a
/// click is answered within 100 ms, and only the rows in view are made.
#[test]
fn five_hundred_games_open_quickly() {
    let now = SystemTime::now();
    let screen = screens::logs_games(now, 500);
    let opened = Opened::new(&screens::logs(now), SIZES[0]);
    let started = Instant::now();
    opened.window.display(&screen);
    drop(opened.controls());
    let opening = started.elapsed();
    assert!(
        opening < Duration::from_millis(100),
        "opening took {opening:?}"
    );
    let made = opened
        .controls()
        .iter()
        .filter(|node| node.name.contains("larp v1.3.0 -"))
        .count();
    assert!(
        (3..40).contains(&made),
        "{made} of the five hundred rows were made"
    );
    let first = sixty_row(&screen, 0);
    let started = Instant::now();
    opened.headless.click(opened.control(&first).edges.centre());
    let click = started.elapsed();
    assert!(
        click < Duration::from_millis(100),
        "the click took {click:?}"
    );
    assert_eq!(opened.events(), [Event::PickGame(0)]);
}

/// W3-g: the chosen log scrolls; a log of 50 MB opens within a second and keeps the window
/// responsive; a long log shows a bar long enough to take and drags to its end.
#[test]
fn chosen_text_scrolls_and_a_log_of_50_megabytes_opens_within_a_second() {
    let opened = Opened::new(&screens::logs(SystemTime::now()), SIZES[1]);
    let first = opened.text("00:14:01 game   line 1").edges;
    assert!(
        !opened
            .words()
            .iter()
            .any(|text| text == "00:14:00 game   line 60"),
        "the whole log fits: nothing to scroll"
    );
    opened.headless.scroll(first.centre(), -3000.0);
    assert!(
        opened
            .words()
            .iter()
            .any(|text| text == "00:14:00 game   line 60"),
        "{:?}",
        opened.words()
    );
    opened.assert_tidy_in_view_cutting("scrolled", |text| screens::logs_middle_cut(&text.text));

    let mut text = String::with_capacity(50 << 20);
    let mut line = 0_u32;
    while text.len() < 50 << 20 {
        line += 1;
        writeln!(
            text,
            "{line:08} game   some words the game wrote down while it ran"
        )
        .expect("a string takes every text");
    }
    let (width, height) = SIZES[0];
    let small = screens::logs(SystemTime::now());
    let opened = Opened::new(&small, SIZES[0]);
    // A point inside the log's box, which stands under the list.
    let point = opened.text("00:14:01 game   line 1").edges.centre();
    // What the window takes for a short log, to measure the long one by.
    let timed = |show: &dyn Fn()| {
        let started = Instant::now();
        show();
        opened.headless.picture(width, height);
        started.elapsed()
    };
    let short = timed(&|| {
        opened.headless.scroll(point, -100.0);
        opened.window.display(&small);
    });

    let started = Instant::now();
    let lines = LogLines::new(text);
    let mut screen = screens::logs(SystemTime::now());
    screen.logs.text = LogText::Read(lines.clone());
    opened.window.display(&screen);
    opened.headless.picture(width, height);
    let opening = started.elapsed();
    assert!(opening < Duration::from_secs(1), "{opening:?}");
    let first = opened.text("00000001 game   some words the game wrote down while it ran");

    // Scrolling to its end and showing it again take the window no longer than the short log.
    let long = timed(&|| {
        opened
            .headless
            .scroll(first.edges.centre(), -f32::from(u16::MAX) * 4096.0);
        opened.window.display(&screen);
    });
    let last = format!(
        "{:08} game   some words the game wrote down while it ran",
        lines.len()
    );
    opened.text(&last);
    assert!(
        long < short * 2 + Duration::from_millis(50),
        "{long:?} against {short:?}"
    );
}

#[test]
fn long_log_shows_a_bar_to_drag_to_its_end() {
    let text: String = (1..=100_000)
        .map(|line| format!("{line:06} game\n"))
        .collect();
    let mut screen = screens::logs(SystemTime::now());
    screen.logs.text = LogText::Read(LogLines::new(text));
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.settle();
        // Shown anew, the log starts at its top.
        opened.display(&screens::logs(SystemTime::now()));
        opened.display(&screen);
        let first = opened.text("000001 game").edges;
        let log = scroll_boxes(&opened.window)
            .into_iter()
            .find(|scroll_box| scroll_box.contains(first))
            .unwrap_or_else(|| panic!("{what}: no box around the log"));
        // The one painted shape right of the log's lines, inside the box.
        let bar = || {
            painted(&opened.window)
                .into_iter()
                .find(|shape| {
                    shape.left >= log.right
                        && shape.left < log.right + 16.0
                        && shape.right - shape.left <= 6.0
                        && shape.top >= log.top
                        && shape.bottom <= log.bottom
                })
                .unwrap_or_else(|| panic!("{what}: no bar"))
        };
        // Long enough to see and to take, however long the log.
        let at = bar();
        assert!(at.bottom - at.top >= 20.0, "{what}: {at:?}");
        // Dragged as far as it goes, it ends at the box's bottom with the last line in view.
        let (x, y) = at.centre();
        opened
            .headless
            .drag((x, y), (x, y + log.bottom - at.bottom));
        opened.text("100000 game");
        let end = bar();
        assert!(
            (end.bottom - log.bottom).abs() < 0.5,
            "{what}: {end:?} in {log:?}"
        );
    }
}

#[test]
fn log_that_cannot_be_read_or_is_missing_says_so() {
    let opened = Opened::new(&screens::logs(SystemTime::now()), SIZES[0]);
    let mut screen = screens::logs(SystemTime::now());
    screen.logs.text = LogText::Unreadable;
    opened.display(&screen);
    opened.text(FAULT);
    opened.assert_tidy_in_view("unreadable");

    // No game was played yet.
    opened.display(&screens::logs_none());
    opened.text("No game was started yet.");
    opened.assert_tidy_in_view("no games");
}

#[test]
fn lines_split_at_their_ends() {
    let lines = LogLines::new("one\ntwo\r\n\nlast".to_owned());
    assert_eq!(lines.len(), 4);
    assert_eq!(
        (0..5).map(|index| lines.line(index)).collect::<Vec<_>>(),
        [Some("one"), Some("two\r"), Some(""), Some("last"), None]
    );
    assert_eq!(LogLines::new("ended\n".to_owned()).len(), 1);
    assert!(LogLines::new(String::new()).is_empty());
}

/// A run the record still marks as running, and one the launcher stopped writing, each say how
/// they ended in their first line.
#[test]
fn a_running_or_cut_off_run_says_how_it_ended() {
    let now = SystemTime::now();
    let mut screen = screens::logs(now);
    screen.logs.games = vec![
        screens::game(
            now,
            0,
            "larp",
            "v1.3.0",
            Some("High"),
            Some(0),
            None,
            None,
            None,
            Some(history::Ending::Running),
            true,
        ),
        screens::game(
            now,
            3,
            "larp",
            "v1.3.0",
            Some("High"),
            Some(5 * 60),
            None,
            None,
            None,
            Some(history::Ending::CutOff),
            true,
        ),
    ];
    let opened = Opened::new(&screen, SIZES[0]);
    opened.text("2 minutes ago - The game is running.");
    opened.text("3 hours ago - The game was cut off.");
    opened.assert_tidy_in_view("running and cut off");
}
