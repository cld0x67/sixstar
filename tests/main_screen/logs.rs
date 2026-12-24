use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sixstar::engine::watch::{play_time, utc_time};
use sixstar::ui::{
    CopiedReport, Event, Group, LogLines, LogText, Logs, Page, Report, ReportNote, ReportState,
    Screen, Session,
};
use slint::platform::Key;

use crate::common::screens::{self, SIZES};
use crate::common::tree::{painted, scroll_boxes};
use crate::look::lowest_contrast;
use crate::opened::Opened;

const RUNS: [&str; 6] = [
    "2 minutes ago",
    "The game crashed.",
    "3 hours ago",
    "The game was stopped.",
    "2 days ago",
    "The game closed normally.",
];
const FAULT: &str = "Internal error. Send the report from Logs.";

#[test]
fn logs_list_the_newest_first_with_time_and_ending_beside_the_chosen_text() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("more-settings");
    fs::create_dir_all(&dir).expect("create the picture directory");
    let opened = Opened::new(&screens::logs(SystemTime::now()), SIZES[0]);
    for (width, height) in SIZES {
        let picture = opened.headless.picture(width, height);
        picture.write(&dir.join(format!("Logs-{width}x{height}.ppm")));
        // After the rail and the list of Settings, whose last group is named LOGS too: the
        // part's own heading, the starts, the chosen one's log, then SESSIONS with none yet.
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
        let sessions = words
            .iter()
            .rposition(|word| word == "SESSIONS")
            .unwrap_or_else(|| panic!("{width}x{height}: no SESSIONS heading in {words:?}"));
        let before = words[sessions - 1].as_str();
        assert!(
            before.starts_with("00:14:") && before.contains(" game   line "),
            "{width}x{height}: {before} before SESSIONS"
        );
        assert_eq!(
            words[sessions + 1],
            "A session shows here after you play a game.",
            "{width}x{height}"
        );
        let last = words.last().expect("a last word");
        assert_eq!(
            last, "A session shows here after you play a game.",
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
    // A point inside the log's box, which stands under the starts.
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

/// A session row's title and the name a screen reader calls it, as the window words them.
fn row_title(session: &Session) -> String {
    match &session.preset {
        Some(preset) => format!("{} {} · {preset}", session.build, session.version),
        None => format!("{} {}", session.build, session.version),
    }
}

fn row_name(session: &Session) -> String {
    let seconds = session
        .started
        .duration_since(UNIX_EPOCH)
        .expect("a time after 1970")
        .as_secs();
    let memory = session.video_memory.as_deref().unwrap_or("—");
    format!(
        "{}, {} · {}, {}, {}, {memory}",
        row_title(session),
        utc_time(seconds),
        play_time(session.length),
        session.average,
        session.lowest,
    )
}

fn pictures() -> std::path::PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    dir
}

/// PB4-b: the sessions stand under the logs newest first, each its build with version and preset
/// on the first line and the date, time and length on the second, with average, lowest and video
/// memory in three columns that line up over all rows under their names.
#[test]
fn sessions_list_rows_stand_in_three_aligned_columns() {
    let now = SystemTime::now();
    let mut screen = screens::logs(now);
    screen.logs.sessions = vec![
        screens::session(
            now,
            1,
            "larp",
            "v1.3.0",
            Some("High"),
            50 * 60,
            61,
            43,
            Some("9.4\u{a0}GB"),
        ),
        screens::session(
            now,
            5,
            "larp",
            "v1.3.0",
            Some("Balanced"),
            42 * 60,
            55,
            31,
            Some("4.2\u{a0}GB"),
        ),
        screens::session(
            now,
            9,
            "maker",
            "v2.0",
            Some("High"),
            14 * 60,
            48,
            27,
            Some("2.1\u{a0}GB"),
        ),
    ];
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        let what = format!("{width}x{height}");
        opened.text("SESSIONS");
        opened.text("AVERAGE");
        opened.text("LOWEST");
        opened.text("VIDEO MEMORY");
        // The three rows, newest first.
        let mut above = 0.0;
        for session in &screen.logs.sessions {
            let title = opened.text(&row_title(session));
            assert!(!title.is_cut, "{what}: {title:?}");
            assert!(title.edges.top > above, "{what}: {title:?}");
            above = title.edges.top;
            opened.text(&format!(
                "{} · {}",
                utc_time(
                    session
                        .started
                        .duration_since(UNIX_EPOCH)
                        .expect("after 1970")
                        .as_secs()
                ),
                play_time(session.length)
            ));
        }
        // The three columns line up at their right edges over all rows, under their names.
        let columns = [
            (
                ["61 FPS", "55 FPS", "48 FPS"],
                opened.text("AVERAGE").edges.right,
            ),
            (
                ["43 FPS", "31 FPS", "27 FPS"],
                opened.text("LOWEST").edges.right,
            ),
            (
                ["9.4\u{a0}GB", "4.2\u{a0}GB", "2.1\u{a0}GB"],
                opened.text("VIDEO MEMORY").edges.right,
            ),
        ];
        for (values, header) in columns {
            for value in values {
                let drawn = opened.text(value);
                assert!(
                    (drawn.edges.right - header).abs() < 0.5,
                    "{what}: {value} ends at {} against the header's {header}",
                    drawn.edges.right
                );
            }
        }
        let header = opened.text("AVERAGE").edges;
        let first = opened.text("larp v1.3.0 · High").edges;
        assert!(header.bottom <= first.top, "{what}: {header:?} {first:?}");
        opened.assert_tidy_in_view(&format!("sessions {what}"));
    }
    // The row answers a click and Enter with its index.
    let name = row_name(&screen.logs.sessions[0]);
    opened.headless.click(opened.control(&name).edges.centre());
    assert_eq!(opened.events(), [Event::PickSession(0)]);
    opened.invoke(&name);
    assert_eq!(opened.events(), [Event::PickSession(0)]);
}

/// PB4-b and PA1-g: pictures of the Logs page with none, one and sixty sessions; the empty line
/// says a session shows there after a game; sixty rows scroll by the wheel and by Tab without
/// making every row at once.
#[test]
fn logs_page_pictures_none_one_and_sixty_sessions() {
    let now = SystemTime::now();
    let opened = Opened::new(&screens::logs(now), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        let what = format!("{width}x{height}");

        // None yet.
        opened.display(&screens::logs(now));
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures().join(format!("logs-sessions-none-{what}.ppm")));
        opened.text("SESSIONS");
        opened.text("A session shows here after you play a game.");
        opened.assert_tidy_in_view(&format!("none {what}"));

        // One session.
        let one = screens::logs_one(now);
        opened.display(&one);
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures().join(format!("logs-sessions-one-{what}.ppm")));
        let session = &one.logs.sessions[0];
        opened.text("larp v1.3.0 · High");
        opened.text(&format!(
            "{} · {}",
            utc_time(
                session
                    .started
                    .duration_since(UNIX_EPOCH)
                    .expect("after 1970")
                    .as_secs()
            ),
            play_time(session.length)
        ));
        opened.text("60 FPS");
        opened.text("52 FPS");
        opened.text("9.4\u{a0}GB");
        assert!(
            !opened
                .words()
                .contains(&"A session shows here after you play a game.".to_owned()),
            "{what}: the empty line stays"
        );
        opened.assert_tidy_in_view(&format!("one {what}"));
    }

    // Sixty sessions: pictures, and only the rows in view are made.
    let sixty = screens::logs_sixty(now);
    opened.display(&sixty);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        let what = format!("{width}x{height}");
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures().join(format!("logs-sessions-sixty-{what}.ppm")));
        let made = opened
            .controls()
            .iter()
            .filter(|node| node.name.starts_with("larp v1.3.0 · "))
            .count();
        assert!(
            (2..40).contains(&made),
            "{what}: {made} of the sixty rows were made"
        );
    }
    // At 1000x680, Tab walks the rows and brings the last one into view.
    opened.headless.resize(1000, 680);
    opened.settle();
    let first = row_name(&sixty.logs.sessions[0]);
    let last = row_name(&sixty.logs.sessions[59]);
    opened.clear_focus();
    opened.tab_to(&first);
    for _ in 1..60 {
        opened.headless.press(Key::Tab);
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
        .filter(|node| node.name.starts_with("larp v1.3.0 · "))
        .count();
    assert!(made < 40, "{made} rows were made");

    // The wheel scrolls them too and still makes only the rows in view: back to the top and down
    // to the end.
    let point = opened
        .control(&row_name(&sixty.logs.sessions[59]))
        .edges
        .centre();
    for _ in 0..200 {
        opened.headless.scroll(point, 1000.0);
        if opened
            .controls()
            .iter()
            .any(|node| node.name == row_name(&sixty.logs.sessions[0]))
        {
            break;
        }
    }
    assert!(
        opened
            .controls()
            .iter()
            .any(|node| node.name == row_name(&sixty.logs.sessions[0])),
        "the wheel never reached the first session"
    );
    let point = opened
        .control(&row_name(&sixty.logs.sessions[0]))
        .edges
        .centre();
    for _ in 0..200 {
        opened.headless.scroll(point, -1000.0);
        if opened
            .controls()
            .iter()
            .any(|node| node.name == row_name(&sixty.logs.sessions[59]))
        {
            break;
        }
    }
    assert!(
        opened
            .controls()
            .iter()
            .any(|node| node.name == row_name(&sixty.logs.sessions[59])),
        "the wheel never reached the last session"
    );
    let made = opened
        .controls()
        .iter()
        .filter(|node| node.name.starts_with("larp v1.3.0 · "))
        .count();
    assert!(made < 40, "after scrolling {made} rows were made");
}

/// PB4-b: COMPARE turns the list into its groups by build, version and preset, each with its count
/// and its lowest and highest average, and the difference or why there is none; below two groups
/// the button is dimmed.
#[test]
fn compare_groups_show_differences_spread_and_too_few_with_pictures() {
    let now = SystemTime::now();
    let opened = Opened::new(&screens::logs(now), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        let what = format!("{width}x{height}");

        // A difference between two groups whose ranges do not overlap.
        let difference = screens::compare_screen(now, 4, 4, false);
        opened.display(&difference);
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures().join(format!("logs-compare-difference-{what}.ppm")));
        opened.text("larp v1.3.0 · High");
        opened.text("larp v1.3.0 · Balanced");
        opened.text("4 sessions · 55 to 68 FPS average");
        opened.text("4 sessions · 40 to 50 FPS average");
        opened.text(
            "larp v1.3.0 · High is 12 FPS faster than larp v1.3.0 · Balanced (60 against 48 FPS \
             average).",
        );
        assert!(opened.control("Back to sessions").enabled);
        opened.assert_tidy_in_view(&format!("compare difference {what}"));

        // Two groups whose runs spread too much to tell.
        let spread = screens::compare_screen(now, 4, 4, true);
        opened.display(&spread);
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures().join(format!("logs-compare-spread-{what}.ppm")));
        opened.text("4 sessions · 53 to 68 FPS average");
        opened.text("4 sessions · 45 to 54 FPS average");
        opened.text(
            "The runs spread too much to tell between larp v1.3.0 · High and larp v1.3.0 · \
             Balanced.",
        );
        opened.assert_tidy_in_view(&format!("compare spread {what}"));

        // A group with too few runs.
        let few = screens::compare_screen(now, 2, 4, false);
        opened.display(&few);
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures().join(format!("logs-compare-too-few-{what}.ppm")));
        opened.text("2 sessions · 55 to 68 FPS average");
        opened.text("Too few runs to tell between larp v1.3.0 · High and larp v1.3.0 · Balanced.");
        opened.assert_tidy_in_view(&format!("compare too few {what}"));
    }

    // COMPARE is dimmed below two groups, and enabled with two; the same button goes back.
    let one = screens::logs_one(now);
    opened.display(&one);
    assert!(!opened.control("Compare sessions").enabled);
    let mut ready = screens::compare_screen(now, 4, 4, false);
    ready.logs.comparing = false;
    opened.display(&ready);
    assert!(opened.control("Compare sessions").enabled);
    opened
        .headless
        .click(opened.control("Compare sessions").edges.centre());
    assert_eq!(opened.events(), [Event::ToggleCompare]);
    opened.display(&screens::compare_screen(now, 4, 4, false));
    opened
        .headless
        .click(opened.control("Back to sessions").edges.centre());
    assert_eq!(opened.events(), [Event::ToggleCompare]);
    opened.invoke("Back to sessions");
    assert_eq!(opened.events(), [Event::ToggleCompare]);
    // The same button by the keyboard: Tab reaches it and Enter presses it.
    opened.clear_focus();
    opened.tab_to("Back to sessions");
    opened.headless.press(Key::Return);
    assert_eq!(opened.events(), [Event::ToggleCompare]);

    // The comparison scrolls by the keyboard from the button: arrows and Page Down.
    let mut many = screens::logs_sessions(now, 4);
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
    opened.clear_focus();
    opened.tab_to("Back to sessions");
    for _ in 0..12 {
        opened.headless.press(Key::PageDown);
        opened.settle();
        if opened
            .words()
            .iter()
            .any(|word| word == "build11 v1.0 · High")
        {
            break;
        }
    }
    opened.text("build11 v1.0 · High");
    opened.headless.press(Key::Home);
    opened.settle();
    opened.text("build0 v1.0 · High");
}

/// PB4-b: a row opens in place on its report with COPY and SAVE, and everything is reached and
/// pressed by the keyboard.
#[test]
fn a_row_opens_in_place_on_its_report_with_copy_and_save() {
    const COPIED: &str = "Copied, with your user name, computer name and home folder removed where \
                          found. Check it before sharing.";
    let now = SystemTime::now();
    let screen = screens::logs_report(now);
    let session = &screen.logs.sessions[0];
    let name = row_name(session);
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        let what = format!("{width}x{height}");
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures().join(format!("logs-report-open-{what}.ppm")));
        opened.text("SixStar's report of a run.");
        opened.text("Read it before you share it.");
        opened.text("run: 2026-12-24 14:22 UTC, 14 min, ended by itself");
        opened.text("the log of this run (sixstar-run-000001.log):");
        opened.text("the game started");
        let copy = opened.control("Copy report");
        let save = opened.control("Save report");
        assert!(copy.enabled && save.enabled, "{what}");
        assert!(
            copy.edges.left < save.edges.left,
            "{what}: {copy:?} {save:?}"
        );
    }
    opened.headless.resize(1000, 680);
    opened.display(&screen);

    // A click on the row opens it, and clicking it again closes it.
    opened.headless.click(opened.control(&name).edges.centre());
    assert_eq!(opened.events(), [Event::PickSession(0)]);
    let closed = Screen {
        logs: Logs {
            opened: None,
            ..screen.logs.clone()
        },
        ..screen.clone()
    };
    opened.display(&closed);
    assert!(
        !opened
            .controls()
            .iter()
            .any(|node| node.name == "Copy report")
    );
    opened.invoke(&name);
    assert_eq!(opened.events(), [Event::PickSession(0)]);
    opened.clear_focus();
    opened.tab_to(&name);
    opened.headless.press(Key::Return);
    assert_eq!(opened.events(), [Event::PickSession(0)]);

    // Tab goes from the row to COPY and SAVE, and back; each reports its event.
    opened.display(&screen);
    opened.headless.point_at((1.0, 1.0));
    opened.clear_focus();
    opened.tab_to(&name);
    opened.headless.press(Key::Tab);
    assert_eq!(opened.focused().as_deref(), Some("Copy report"));
    opened.headless.press(Key::Tab);
    assert_eq!(opened.focused().as_deref(), Some("Save report"));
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
    opened.display(&with_copy(
        1,
        "the report's text",
        Some("Report saved to ~/report.zip."),
    ));
    assert_eq!(
        opened.headless.copied().as_deref(),
        Some("the report's text")
    );
    opened.text(COPIED);
    opened.text("Report saved to ~/report.zip.");
    opened.display(&with_copy(1, "the report's text", None));
    assert_eq!(opened.headless.copied(), None, "copied again by itself");
    opened.display(&with_copy(2, "the report's text", None));
    assert_eq!(
        opened.headless.copied().as_deref(),
        Some("the report's text")
    );
    opened.display(&screen);
    assert!(!opened.words().iter().any(|word| word == COPIED));
}

/// At 760x560 the three columns stay and a long first line is shortened in its middle, its end
/// whole; the whole line shows on focus and on hover, as elsewhere in the app.
#[test]
fn a_long_first_line_shortens_in_its_middle_and_shows_whole_on_focus_and_hover() {
    let now = SystemTime::now();
    let long_build = "A Very Long Build Name";
    let long_version = "v1.2.345";
    let long_preset = "Another Very Long Preset Name";
    let title = format!("{long_build} {long_version} · {long_preset}");
    let mut screen = screens::logs(now);
    screen.logs.sessions = vec![
        screens::session(
            now,
            1,
            long_build,
            long_version,
            Some(long_preset),
            14 * 60,
            60,
            52,
            Some("9.4\u{a0}GB"),
        ),
        screens::session(
            now,
            3,
            "larp",
            "v1.3.0",
            Some("High"),
            50 * 60,
            61,
            43,
            Some("9.4\u{a0}GB"),
        ),
    ];
    let opened = Opened::new(&screen, (760, 560));
    let picture = opened.headless.picture(760, 560);
    picture.write(&pictures().join("logs-long-title-760x560.ppm"));
    // The three columns stay, with their names above the first row.
    opened.text("AVERAGE");
    opened.text("LOWEST");
    opened.text("VIDEO MEMORY");
    opened.text("60 FPS");
    opened.text("52 FPS");
    // The title is shortened in its middle: its end stays whole, its beginning is cut.
    let end_at = title
        .char_indices()
        .rev()
        .nth(14 - 1)
        .map_or(0, |(at, _)| at);
    let (start, end) = title.split_at(end_at);
    let drawn_end = opened.text(end);
    assert!(!drawn_end.is_cut, "{drawn_end:?}");
    let drawn_start = opened.text(start);
    assert!(drawn_start.is_cut, "the beginning is cut: {drawn_start:?}");
    assert!(
        drawn_start.edges.right <= drawn_end.edges.left + 0.5,
        "{:?} before {:?}",
        drawn_start.edges,
        drawn_end.edges
    );
    assert!(
        drawn_end.edges.right <= opened.text("AVERAGE").edges.left + 0.5,
        "the end stays clear of the columns"
    );
    opened.assert_tidy_in_view_cutting("long title", |text| text.text == start || text.text == end);

    // Under the pointer the whole line shows.
    let row = opened.control(&row_name(&screen.logs.sessions[0])).edges;
    opened.headless.point_at(row.centre());
    opened.settle();
    let whole = opened.text(&title);
    assert!(!whole.is_cut && !whole.is_clipped, "hover: {whole:?}");
    assert!(
        whole.edges.left >= 0.0 && whole.edges.right <= 760.0 && whole.edges.bottom <= 560.0,
        "hover leaves the window: {whole:?}"
    );
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    assert!(
        !opened.words().iter().any(|word| word == &title),
        "the whole line stayed after the pointer left"
    );

    // Under the keyboard the whole line shows too, with the row's ring; leaving hides it.
    opened.clear_focus();
    opened.tab_to(&row_name(&screen.logs.sessions[0]));
    opened.settle();
    let whole = opened.text(&title);
    assert!(!whole.is_cut && !whole.is_clipped, "focus: {whole:?}");
    opened.clear_focus();
    opened.settle();
    assert!(
        !opened.words().iter().any(|word| word == &title),
        "the whole line stays: {:?}",
        opened.words()
    );
}

/// PB4-b: a full history of five hundred sessions opens without freezing the window, a click is
/// answered within 100 ms, and only the rows in view are made.
#[test]
fn five_hundred_sessions_open_quickly() {
    let now = SystemTime::now();
    let screen = screens::logs_sessions(now, 500);
    let opened = Opened::new(&screens::found(), SIZES[0]);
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
        .filter(|node| node.name.starts_with("larp v1.3.0 · "))
        .count();
    assert!(
        (2..40).contains(&made),
        "{made} of the five hundred rows were made"
    );
    let first = row_name(&screen.logs.sessions[0]);
    let started = Instant::now();
    opened.headless.click(opened.control(&first).edges.centre());
    let click = started.elapsed();
    assert!(
        click < Duration::from_millis(100),
        "the click took {click:?}"
    );
    assert_eq!(opened.events(), [Event::PickSession(0)]);
}
