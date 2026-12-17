use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use sixstar::ui::{Event, LogLines, LogText, Logs, Page, Screen};
use slint::platform::Key;

use crate::common::screens::{self, SIZES};
use crate::common::tree::{painted, scroll_boxes};
use crate::look::lowest_contrast;
use crate::opened::Opened;

const RUNS: [&str; 6] = [
    "2 minutes ago",
    "The game stopped by itself.",
    "3 hours ago",
    "The game was stopped.",
    "2 days ago",
    "The game closed normally.",
];
const FAULT: &str = "Sixstar ran into a fault of its own, so the game wasn't started. Open Logs, \
                     and send the report from there.";

#[test]
fn logs_list_the_newest_first_with_time_and_ending_beside_the_chosen_text() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("more-settings");
    fs::create_dir_all(&dir).expect("create the picture directory");
    let opened = Opened::new(&screens::logs(SystemTime::now()), SIZES[0]);
    for (width, height) in SIZES {
        let picture = opened.headless.picture(width, height);
        picture.write(&dir.join(format!("Logs-{width}x{height}.ppm")));
        // After the rail and the list of Settings, whose last group is named LOGS too: the
        // part's own heading, the starts, then the chosen one's log to the page's end.
        let words = opened.words();
        let heading = words
            .iter()
            .rposition(|word| word == "LOGS")
            .unwrap_or_else(|| panic!("{width}x{height}: no heading in {words:?}"));
        assert_eq!(words[heading - 1], "Logs", "{width}x{height}");
        assert_eq!(words[heading + 1..heading + 7], RUNS, "{width}x{height}");
        assert_eq!(
            words[heading + 7],
            "00:14:01 game   line 1",
            "{width}x{height}"
        );
        let last = words.last().expect("a last word");
        assert!(
            last.starts_with("00:14:") && last.contains(" game   line "),
            "{width}x{height}: {last} after the log"
        );
        let texts = opened.texts();
        for (index, text) in texts.iter().enumerate() {
            let contrast = lowest_contrast(&opened, &picture, &texts, index);
            assert!(
                contrast >= 4.5,
                "{width}x{height}: {contrast:.2} for {text:?}"
            );
        }
        opened.assert_tidy_in_view(&format!("{width}x{height}"));
    }
    let runs: Vec<(String, Option<bool>)> = opened
        .starts()
        .into_iter()
        .map(|node| (node.name, node.checked))
        .collect();
    assert_eq!(
        runs,
        [
            ("2 minutes ago".to_owned(), Some(true)),
            ("3 hours ago".to_owned(), Some(false)),
            ("2 days ago".to_owned(), Some(false)),
        ]
    );
}

#[test]
fn each_control_reports_its_event() {
    let opened = Opened::new(&screens::logs(SystemTime::now()), SIZES[0]);
    // The ways to the other places stand in the rail and in the list of Settings.
    let controls = [
        ("2 minutes ago", Event::PickLog(0)),
        ("3 hours ago", Event::PickLog(1)),
        ("2 days ago", Event::PickLog(2)),
    ];
    for (name, event) in &controls {
        opened.headless.click(opened.control(name).edges.centre());
        assert_eq!(opened.events(), std::slice::from_ref(event), "click {name}");
    }
    opened.clear_focus();
    // The starts follow the list of Settings, one Tab after the other.
    opened.tab_to("Logs");
    assert_eq!(opened.events(), []);
    for (name, event) in &controls {
        opened.headless.press(Key::Tab);
        assert_eq!(opened.focused().as_deref(), Some(*name));
        opened.headless.press(Key::Space);
        opened.headless.press(Key::Return);
        assert_eq!(
            opened.events(),
            [event.clone(), event.clone()],
            "Space and Enter on {name}"
        );
    }
}

#[test]
fn chosen_text_scrolls() {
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
    opened.assert_tidy_in_view("scrolled");
}

#[test]
fn log_of_50_megabytes_opens_within_a_second() {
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
    // What the window takes for a short log, to measure the long one by.
    let timed = |show: &dyn Fn()| {
        let started = Instant::now();
        show();
        opened.headless.picture(width, height);
        started.elapsed()
    };
    // A point inside the log's box, which stands under the starts.
    let short = timed(&|| {
        opened.headless.scroll((800.0, 400.0), -100.0);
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
        // Shown anew, the log starts at its top.
        opened.display(&screens::logs(SystemTime::now()));
        opened.display(&screen);
        let first = opened.text("000001 game").edges;
        let log = scroll_boxes(&opened.window)
            .into_iter()
            .find(|scroll_box| scroll_box.contains(first))
            .unwrap_or_else(|| panic!("{what}: no box around the log"));
        // The one painted shape right of the log's lines, inside the box: the skyline's
        // antennae stand past the box's bottom.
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

    // No game was started yet.
    opened.display(&Screen {
        page: Page::Logs,
        logs: Logs::default(),
        ..screens::found()
    });
    opened.text("No game was started yet.");
    opened.assert_tidy("no logs");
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
