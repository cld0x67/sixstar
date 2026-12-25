//! Run history in the window: Play's play-time strip, the Logs page's sessions and comparison,
//! and a session's report viewed, copied and saved.

#![cfg(target_os = "linux")]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use sixstar::engine::hardware::Maker;
use sixstar::engine::state::{ExtraFolder, Profile, Settings};
use sixstar::ui::{
    CopiedReport, Event, LogText, Page, Phase, PlayTime, Portal, ReportState, Stage,
};

use crate::chooser::{Answer, Bus, portal};
use crate::harness::FakeCheck;
use crate::play::{keep, parts, picked, ready, running, say};
use crate::{Home, Run, Setup};

/// larp's lines of a game in its world: 61, 60 and 40 frames a second, and 9626 MB used.
const IN_THE_WORLD: &str = "cat <<'LINE'
2026-12-14T21:00:00.000000Z  INFO larp_gpu::host: 61.0 fps, 16.4 ms/frame (1.0 ms), 520 draws/frame; dropped per frame: 0
2026-12-14T21:00:05.000000Z  INFO larp_gpu::host: 60.0 fps, 16.7 ms/frame (1.0 ms), 610 draws/frame; dropped per frame: 0
2026-12-14T21:00:05.000000Z  INFO larp_gpu::host: card memory, the system's count: the card's own in use 9626 MB of a budget of 20000 MB, 1
2026-12-14T21:00:10.000000Z  INFO larp_gpu::host: 40.0 fps, 25.0 ms/frame (1.0 ms), 610 draws/frame; dropped per frame: 0
[larp exited with code 0]
LINE";

fn epoch(seconds: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)
}

#[expect(
    clippy::too_many_arguments,
    reason = "one recorded run names each field the record keeps"
)]
fn run_json(
    started: u64,
    length: u64,
    build: &str,
    version: &str,
    preset: &str,
    average: f64,
    lowest: f64,
    log: &str,
) -> Value {
    json!({
        "started": started,
        "length": length,
        "ending": "by_itself",
        "build": {"name": build, "version": version},
        "preset": {"id": preset.to_lowercase(), "name": preset},
        "log": log,
        "average": average,
        "lowest": lowest,
        "video_memory": 9626,
    })
}

fn record(total: u64, runs: &[Value]) -> String {
    json!({"version": 1, "total": total, "runs": runs}).to_string()
}

fn put_record(data: &Path, text: &str) {
    let logs = data.join("logs");
    fs::create_dir_all(&logs).expect("make the logs folder");
    fs::write(logs.join("sixstar-history.json"), text).expect("write the record");
}

/// The files of a ZIP, by their names inside it, read as text.
fn zip_files(bytes: &[u8]) -> BTreeMap<String, String> {
    use std::io::Read;

    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("a ZIP");
    let mut files = BTreeMap::new();
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).expect("an entry");
        let mut text = String::new();
        file.read_to_string(&mut text).expect("text");
        files.insert(file.name().expect("an entry's name").into_owned(), text);
    }
    files
}

/// PA1-a: no run recorded shows no play-time line; two games, one ended by itself and one ended
/// with Stop, show the two runs' lengths added and the later run's start; the line stands as it
/// was while the second game runs.
#[test]
fn the_strip_shows_the_two_runs_added_and_the_later_start() {
    let home = Home::new("history-play-time");
    keep(&home, &picked(&home));
    say(&home, "stand-in.sh", "echo '[larp exited with code 0]'");
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    let before = ready(&mut run);
    assert_eq!(before.play_time, None, "before any run is recorded");

    run.handle(Event::Play);
    let closed = run.until("closed normally", |screen| screen.stage == Stage::Closed);
    let record_path = home.folders().data.join("logs/sixstar-history.json");
    let first: Value =
        serde_json::from_slice(&fs::read(&record_path).expect("the record")).expect("JSON");
    let first_runs = first["runs"].as_array().expect("runs");
    assert_eq!(first_runs.len(), 1);
    let (first_started, first_ended, first_length) = (
        first_runs[0]["started"].as_u64().expect("start"),
        first_runs[0]["ended"].as_u64().expect("end"),
        first_runs[0]["length"].as_u64().expect("length"),
    );
    assert!(
        first_ended >= first_started + first_length,
        "{first_runs:?}"
    );
    assert_eq!(
        closed.play_time,
        Some(PlayTime {
            total: first_length,
            last: epoch(first_ended),
        })
    );

    say(&home, "stand-in.sh", "exec sleep 600");
    run.saves_read();
    run.handle(Event::Play);
    let playing = running(&mut run, Phase::Starting);
    assert_eq!(playing.play_time, closed.play_time, "while the game runs");
    run.handle(Event::Stop);
    let stopped = run.until("stopped", |screen| screen.stage == Stage::Stopped);
    let second: Value =
        serde_json::from_slice(&fs::read(&record_path).expect("the record")).expect("JSON");
    let runs = second["runs"].as_array().expect("runs");
    assert_eq!(runs.len(), 2);
    let (second_started, second_ended, second_length) = (
        runs[1]["started"].as_u64().expect("start"),
        runs[1]["ended"].as_u64().expect("end"),
        runs[1]["length"].as_u64().expect("length"),
    );
    assert!(second_ended >= second_started + second_length, "{runs:?}");
    assert_eq!(
        stopped.play_time,
        Some(PlayTime {
            total: first_length + second_length,
            last: epoch(second_ended),
        }),
        "the two runs added, and the later run's end as the last played"
    );

    // The Logs rows count from the games' ends too.
    run.handle(Event::OpenLogs);
    let logs = run.until("the two games", |screen| {
        screen.page == Page::Logs && screen.logs.games.len() == 2
    });
    assert_eq!(logs.logs.games[0].started, epoch(second_ended));
    assert_eq!(logs.logs.games[1].started, epoch(first_ended));
}

/// PA1-e: switching to another data folder shows that folder's own record, in Play's strip and
/// in the Logs page's sessions.
#[test]
fn another_data_folder_shows_its_own_record() {
    let home = Home::new("history-folders");
    keep(&home, &picked(&home));
    let first_data = home.folders().data;
    put_record(
        &first_data,
        &record(
            3600,
            &[run_json(
                1_704_067_200,
                3600,
                "larp",
                "v1.3.0",
                "High",
                60.0,
                40.0,
                "sixstar-run-000001.log",
            )],
        ),
    );
    let other = home.root.join("other-data");
    put_record(
        &other,
        &record(
            7200,
            &[run_json(
                1_704_100_000,
                7200,
                "larp",
                "v1.3.0",
                "Balanced",
                48.0,
                30.0,
                "sixstar-run-000001.log",
            )],
        ),
    );
    let bus = Bus::start(&home.root);
    let asked = portal(&bus, Answer::Chosen(format!("file://{}", other.display())));
    let mut run = Run::start_with(
        &home,
        &FakeCheck::default(),
        Setup {
            portal: Portal::at(bus.address.clone()),
            ..parts()
        },
    );
    let shown = ready(&mut run);
    assert_eq!(
        shown.play_time,
        Some(PlayTime {
            total: 3600,
            last: epoch(1_704_067_200),
        })
    );
    run.handle(Event::ChooseDataFolder);
    let told = asked
        .recv_timeout(Duration::from_secs(20))
        .expect("the portal was asked");
    assert_eq!(told.method, "OpenFile");
    let chosen = run.until("the other folder's record", |screen| {
        screen.more.folders.data_folder.as_deref() == Some(other.as_path())
            && screen
                .play_time
                .as_ref()
                .is_some_and(|play| play.total == 7200)
    });
    assert_eq!(
        chosen.play_time,
        Some(PlayTime {
            total: 7200,
            last: epoch(1_704_100_000),
        })
    );
    run.handle(Event::OpenLogs);
    let logs = run.until("its games", |screen| {
        screen.page == Page::Logs && screen.logs.games.len() == 1
    });
    assert_eq!(logs.logs.games[0].average.as_deref(), Some("48"));
    assert_eq!(logs.logs.games[0].preset.as_deref(), Some("Balanced"));
    assert!(logs.logs.games[0].recorded && !logs.logs.games[0].has_log);
}

/// PA1-f: a damaged, newer or unreadable play-time record shows no line and never holds up
/// Play; the next run's end is recorded where the record lets it be.
#[test]
fn a_damaged_newer_or_unreadable_record_shows_nothing_and_play_works() {
    // Damaged: moved aside, and the new run shows after it ends.
    let home = Home::new("history-damaged");
    keep(&home, &picked(&home));
    put_record(&home.folders().data, "not a record {");
    say(&home, "stand-in.sh", "echo '[larp exited with code 0]'");
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    let shown = ready(&mut run);
    assert_eq!(shown.play_time, None);
    run.handle(Event::Play);
    let closed = run.until("closed", |screen| screen.stage == Stage::Closed);
    assert!(closed.play_time.is_some(), "the new run shows");
    assert!(
        home.folders()
            .data
            .join("logs/sixstar-history.damaged.json")
            .exists()
    );
    drop(run);

    // A newer format: left byte for byte, nothing shown, the game still plays.
    let home = Home::new("history-newer");
    keep(&home, &picked(&home));
    let newer = br#"{"version":2,"total":99,"runs":[]}"#.to_vec();
    put_record(
        &home.folders().data,
        std::str::from_utf8(&newer).expect("text"),
    );
    say(&home, "stand-in.sh", "echo '[larp exited with code 0]'");
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    let shown = ready(&mut run);
    assert_eq!(shown.play_time, None);
    run.handle(Event::Play);
    let closed = run.until("closed", |screen| screen.stage == Stage::Closed);
    assert_eq!(closed.play_time, None, "a newer record shows nothing");
    assert_eq!(
        fs::read(home.folders().data.join("logs/sixstar-history.json")).expect("the record"),
        newer
    );
    drop(run);

    // Unreadable: no line and no error in the window; the game still plays.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let home = Home::new("history-unreadable");
        keep(&home, &picked(&home));
        put_record(
            &home.folders().data,
            &record(
                3600,
                &[run_json(
                    1_704_067_200,
                    3600,
                    "larp",
                    "v1.3.0",
                    "High",
                    60.0,
                    40.0,
                    "sixstar-run-000001.log",
                )],
            ),
        );
        let path = home.folders().data.join("logs/sixstar-history.json");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).expect("no read");
        say(&home, "stand-in.sh", "echo '[larp exited with code 0]'");
        let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
        let shown = ready(&mut run);
        assert_eq!(shown.play_time, None);
        run.handle(Event::Play);
        let closed = run.until("closed", |screen| screen.stage == Stage::Closed);
        assert_eq!(closed.play_time, None);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("readable again");
    }
}

/// PB4-b: the sessions come newest first from the record with their stored build, preset and
/// figures; the comparison groups them by build, version and preset with the difference where
/// the ranges do not overlap and each group has three sessions, a spread too wide to tell, or too
/// few runs.
#[test]
fn sessions_and_the_comparison_come_from_the_record() {
    let home = Home::new("history-sessions");
    keep(&home, &picked(&home));
    let runs = [
        run_json(
            1_704_000_000,
            600,
            "larp",
            "v1.2.0",
            "High",
            30.0,
            20.0,
            "sixstar-run-000001.log",
        ),
        run_json(
            1_704_000_100,
            600,
            "larp",
            "v1.2.0",
            "High",
            35.0,
            22.0,
            "sixstar-run-000002.log",
        ),
        run_json(
            1_704_000_200,
            600,
            "larp",
            "v1.3.0",
            "Balanced",
            40.0,
            30.0,
            "sixstar-run-000003.log",
        ),
        run_json(
            1_704_000_300,
            600,
            "larp",
            "v1.3.0",
            "Balanced",
            45.0,
            32.0,
            "sixstar-run-000004.log",
        ),
        run_json(
            1_704_000_400,
            600,
            "larp",
            "v1.3.0",
            "Balanced",
            42.0,
            31.0,
            "sixstar-run-000005.log",
        ),
        run_json(
            1_704_000_500,
            600,
            "larp",
            "v1.3.0",
            "High",
            60.0,
            50.0,
            "sixstar-run-000006.log",
        ),
        run_json(
            1_704_000_600,
            600,
            "larp",
            "v1.3.0",
            "High",
            55.0,
            45.0,
            "sixstar-run-000007.log",
        ),
        run_json(
            1_704_000_700,
            600,
            "larp",
            "v1.3.0",
            "High",
            58.0,
            47.0,
            "sixstar-run-000008.log",
        ),
        run_json(
            1_704_000_800,
            600,
            "larp",
            "v1.3.0",
            "High",
            62.0,
            51.0,
            "sixstar-run-000009.log",
        ),
        run_json(
            1_704_000_900,
            600,
            "maker",
            "v2.0",
            "High",
            58.0,
            40.0,
            "sixstar-run-000010.log",
        ),
        run_json(
            1_704_001_000,
            600,
            "maker",
            "v2.0",
            "High",
            59.0,
            41.0,
            "sixstar-run-000011.log",
        ),
        run_json(
            1_704_001_100,
            600,
            "maker",
            "v2.0",
            "High",
            60.0,
            42.0,
            "sixstar-run-000012.log",
        ),
        run_json(
            1_704_001_200,
            600,
            "maker",
            "v2.0",
            "High",
            61.0,
            43.0,
            "sixstar-run-000013.log",
        ),
    ];
    put_record(&home.folders().data, &record(13 * 600, &runs));
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::OpenLogs);
    let shown = run.until("logs with games", |screen| {
        screen.page == Page::Logs && screen.logs.games.len() == 13
    });
    let games = &shown.logs.games;
    // Newest first, with the build, version and preset stored, not today's list.
    assert_eq!(games[0].build, "maker");
    assert_eq!(games[0].version, "v2.0");
    assert_eq!(games[0].preset.as_deref(), Some("High"));
    assert_eq!(games[0].average.as_deref(), Some("61"));
    assert_eq!(games[0].lowest.as_deref(), Some("43"));
    assert_eq!(games[0].video_memory.as_deref(), Some("9.4\u{a0}GB"));
    assert_eq!(games[0].started, epoch(1_704_001_200));
    assert_eq!(games[0].length, Some(600));
    assert!(games[0].recorded && !games[0].has_log);
    assert_eq!(games[12].average.as_deref(), Some("30"));

    let groups = &shown.logs.groups;
    assert_eq!(groups.len(), 4);
    assert_eq!(
        (
            groups[0].build.as_str(),
            groups[0].version.as_str(),
            groups[0].preset.as_deref(),
            groups[0].count,
            groups[0].lowest.as_str(),
            groups[0].highest.as_str(),
        ),
        ("larp", "v1.2.0", Some("High"), 2, "30", "35")
    );
    assert_eq!(
        (
            groups[1].build.as_str(),
            groups[1].version.as_str(),
            groups[1].preset.as_deref(),
            groups[1].count,
            groups[1].lowest.as_str(),
            groups[1].highest.as_str(),
        ),
        ("larp", "v1.3.0", Some("Balanced"), 3, "40", "45")
    );
    assert_eq!(
        (
            groups[2].build.as_str(),
            groups[2].version.as_str(),
            groups[2].preset.as_deref(),
            groups[2].count,
            groups[2].lowest.as_str(),
            groups[2].highest.as_str(),
        ),
        ("larp", "v1.3.0", Some("High"), 4, "55", "62")
    );
    assert_eq!(
        (
            groups[3].build.as_str(),
            groups[3].version.as_str(),
            groups[3].preset.as_deref(),
            groups[3].count,
            groups[3].lowest.as_str(),
            groups[3].highest.as_str(),
        ),
        ("maker", "v2.0", Some("High"), 4, "58", "61")
    );
    assert_eq!(
        groups[0].lines,
        [
            "Too few sessions to compare with larp v1.3.0 - High",
            "Too few sessions to compare with maker v2.0 - High",
        ]
    );
    assert_eq!(
        groups[1].lines,
        ["17 FPS slower than larp v1.3.0 - High (42 against 59)"]
    );
    assert_eq!(
        groups[2].lines,
        ["No clear difference from maker v2.0 - High"]
    );
    assert_eq!(groups[3].lines, Vec::<String>::new());

    // COMPARE turns the list into its groups, and the same button goes back.
    assert!(!shown.logs.comparing);
    run.handle(Event::ToggleCompare);
    let comparing = run.until("comparing", |screen| screen.logs.comparing);
    assert_eq!(comparing.logs.groups, shown.logs.groups);
    run.handle(Event::ToggleCompare);
    let back = run.until("games again", |screen| !screen.logs.comparing);
    assert_eq!(back.logs.games.len(), 13);

    // Below two groups COMPARE stays off.
    let single = Home::new("history-one-group");
    keep(&single, &picked(&single));
    put_record(
        &single.folders().data,
        &record(
            600,
            &[run_json(
                1_704_000_500,
                600,
                "larp",
                "v1.3.0",
                "High",
                60.0,
                50.0,
                "sixstar-run-000001.log",
            )],
        ),
    );
    let mut run = Run::start_with(&single, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::OpenLogs);
    let one = run.until("one group", |screen| {
        screen.page == Page::Logs && screen.logs.games.len() == 1
    });
    assert_eq!(one.logs.groups.len(), 1);
    run.handle(Event::ToggleCompare);
    let after = run.until("still sessions", |screen| screen.page == Page::Logs);
    assert!(!after.logs.comparing, "below two groups COMPARE stays off");
}

/// PB4-c: a session's report opens in place, copies its redacted text, saves its ZIP where the
/// portal's dialog says, and a failed or cancelled save leaves nothing behind; clearing the logs
/// keeps the session and its report says the log is no longer kept.
#[test]
fn a_session_report_opens_copies_and_saves_through_the_portal() {
    let home = Home::new("history-report");
    let mut settings: Settings = picked(&home);
    settings.profile = Profile::named("high".to_owned());
    settings.extra_variables.insert(
        "PROTON_LOG".to_owned(),
        "supersecret123abcdefghijklmnop".to_owned(),
    );
    keep(&home, &settings);
    let build_settings = home.folders().data.join("game/data/00000000/settings.ini");
    fs::create_dir_all(build_settings.parent().expect("its folder")).expect("make the folder");
    fs::write(&build_settings, "gamma = 20\npassword = larp-secret\n")
        .expect("write larp's settings");
    say(&home, "stand-in.sh", IN_THE_WORLD);
    let bus = Bus::start(&home.root);
    let target = home.root.join("report.zip");
    let directory = home.root.join("a-folder");
    fs::create_dir_all(&directory).expect("a folder");
    let asked = portal(
        &bus,
        Answer::InTurn(vec![
            format!("file://{}", target.display()),
            format!("file://{}", directory.display()),
        ]),
    );
    let check = FakeCheck::four_k(Maker::Amd, 24 << 10);
    let mut run = Run::start_with(
        &home,
        &check,
        Setup {
            portal: Portal::at(bus.address.clone()),
            ..parts()
        },
    );
    ready(&mut run);
    // larp's settings hold gamma = 20, so the changed-in-game question stands over Play: close it
    // with Escape before Play, as a person would, and keep the file for the report.
    run.until("the changed settings", |screen| {
        screen.changes.showing
            && screen
                .changes
                .rows
                .iter()
                .any(|row| row.label == "Gamma" && row.game == "20")
    });
    run.handle(Event::DismissChanges);
    run.until("the changed settings closed", |screen| {
        !screen.changes.showing
    });
    run.handle(Event::Play);
    run.until("closed", |screen| screen.stage == Stage::Closed);

    run.handle(Event::OpenLogs);
    let shown = run.until("its game", |screen| {
        screen.page == Page::Logs && screen.logs.games.len() == 1
    });
    assert_eq!(shown.logs.games[0].average.as_deref(), Some("50"));
    assert_eq!(shown.logs.games[0].lowest.as_deref(), Some("40"));
    assert_eq!(
        shown.logs.games[0].video_memory.as_deref(),
        Some("9.4\u{a0}GB")
    );
    assert!(shown.logs.games[0].has_log && shown.logs.games[0].recorded);

    run.handle(Event::ShowReport);
    let opened = run.until("the report", |screen| {
        screen.page == Page::Logs
            && screen.logs.chosen == 0
            && screen.logs.showing_report
            && matches!(screen.logs.report.state, ReportState::Ready(_))
    });
    let ReportState::Ready(view) = &opened.logs.report.state else {
        unreachable!("the report is ready");
    };
    assert!(view.log_kept);
    let text = view.text.to_string();
    for wanted in [
        "build: larp",
        "preset: High",
        "average: 50 FPS",
        "lowest: 40 FPS",
        "video memory: 9.4\u{a0}GB",
        "the log of this run (sixstar-run-000001.log):",
        "61.0 fps",
        "the last three runs' logs that are still kept:",
        "sixstar-run-000001.log (this run, above)",
        "SixStar's settings now:",
        "\"profile\": \"high\"",
        "larp's settings now (settings.ini):",
        "gamma = 20",
        "card: A graphics card, driver a driver 1",
        "threads: 24",
        "display: 3840x2160",
        "processor:",
        "OS:",
    ] {
        assert!(text.contains(wanted), "missing {wanted:?} in:\n{text}");
    }
    for secret in [
        "supersecret123",
        "larp-secret",
        "zebra",
        "stripes",
        "/home/",
    ] {
        assert!(!text.contains(secret), "{secret:?} stays in:\n{text}");
    }

    // COPY hands the whole text to the clipboard once.
    run.handle(Event::CopyReport);
    let copied = run.until("copied", |screen| {
        matches!(&screen.logs.report.state, ReportState::Ready(view) if view.copied.is_some())
    });
    let ReportState::Ready(view) = &copied.logs.report.state else {
        unreachable!("the report is ready");
    };
    assert_eq!(
        view.copied,
        Some(CopiedReport {
            number: 1,
            text: text.clone().into(),
        })
    );

    // SAVE asks the portal's save dialog with the report's ZIP name and writes it there.
    let record_path = home.folders().data.join("logs/sixstar-history.json");
    let before = fs::read(&record_path).expect("the record");
    run.handle(Event::SaveReport);
    let told = asked
        .recv_timeout(Duration::from_secs(20))
        .expect("the portal was asked");
    assert_eq!(told.method, "SaveFile");
    assert_eq!(told.title, "Save report");
    assert_eq!(told.current_name.as_deref(), Some("sixstar-report.zip"));
    let saved = run.until("the saved report", |screen| {
        matches!(
            &screen.logs.report.state,
            ReportState::Ready(view)
                if !view.saving && view.note.as_ref().is_some_and(|note| !note.failed)
        )
    });
    let ReportState::Ready(view) = &saved.logs.report.state else {
        unreachable!("the report is ready");
    };
    assert_eq!(
        view.note.as_ref().map(|note| note.text.as_str()),
        Some("Report saved to ~/report.zip.")
    );
    let bytes = fs::read(&target).expect("the saved ZIP");
    let files = zip_files(&bytes);
    let names: Vec<&str> = files.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "build-settings/menu_style.ini",
            "build-settings/settings.ini",
            "launcher-settings.json",
            "logs/sixstar-run-000001.log",
            "report.txt",
        ]
    );
    assert_eq!(files["report.txt"], text);
    assert!(!files["build-settings/settings.ini"].contains("larp-secret"));
    assert!(!files["launcher-settings.json"].contains("supersecret123"));
    assert!(!files["logs/sixstar-run-000001.log"].contains("zebra"));
    assert_eq!(fs::read(&record_path).expect("the record"), before);

    // A save that fails says so and leaves no partial file and the runs untouched.
    run.handle(Event::SaveReport);
    let told = asked
        .recv_timeout(Duration::from_secs(20))
        .expect("the portal was asked");
    assert_eq!(told.current_name.as_deref(), Some("sixstar-report.zip"));
    let failed = run.until("the failed save", |screen| {
        matches!(
            &screen.logs.report.state,
            ReportState::Ready(view)
                if !view.saving && view.note.as_ref().is_some_and(|note| note.failed)
        )
    });
    let ReportState::Ready(view) = &failed.logs.report.state else {
        unreachable!("the report is ready");
    };
    assert_eq!(
        view.note.as_ref().map(|note| note.text.as_str()),
        Some("That place isn't a file. Choose another one.")
    );
    assert_eq!(fs::read(&record_path).expect("the record"), before);
    let leftovers: Vec<String> = fs::read_dir(&home.root)
        .expect("the home")
        .filter_map(|entry| Some(entry.ok()?.file_name().to_string_lossy().into_owned()))
        .filter(|name| name.starts_with(".sixstar-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");

    // A cancelled save writes nothing and says nothing.
    run.handle(Event::SaveReport);
    let told = asked
        .recv_timeout(Duration::from_secs(20))
        .expect("the portal was asked");
    assert_eq!(told.method, "SaveFile");
    let cancelled = run.until("the cancelled save", |screen| {
        matches!(
            &screen.logs.report.state,
            ReportState::Ready(view) if !view.saving && view.note.is_none()
        )
    });
    assert!(matches!(cancelled.logs.report.state, ReportState::Ready(_)));

    // Clearing the logs keeps the session; its report says its log is no longer kept.
    drop(run);
    let log_path = home.folders().data.join("logs/sixstar-run-000001.log");
    assert!(log_path.exists());
    fs::remove_file(&log_path).expect("clear the run log");
    let mut run = Run::start_with(&home, &check, parts());
    ready(&mut run);
    run.handle(Event::OpenLogs);
    let stays = run.until("the game stays", |screen| {
        screen.page == Page::Logs && screen.logs.games.len() == 1
    });
    assert!(stays.logs.games[0].recorded && !stays.logs.games[0].has_log);
    assert!(stays.logs.showing_report);
    run.handle(Event::ShowReport);
    let opened = run.until("its report", |screen| {
        matches!(screen.logs.report.state, ReportState::Ready(_))
    });
    let ReportState::Ready(view) = &opened.logs.report.state else {
        unreachable!("the report is ready");
    };
    assert!(!view.log_kept);
    let text = view.text.to_string();
    assert!(
        text.contains("the log of this run is no longer kept."),
        "{text}"
    );
    assert!(text.contains("average: 50 FPS"), "{text}");
}

/// Opens Logs on the record and logs in `home` and gives, for each game from the newest on, its
/// start and its report.
fn reports(home: &Home) -> Vec<(SystemTime, String)> {
    let mut run = Run::start_with(home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::OpenLogs);
    let listed = run.until("the games", |screen| {
        screen.page == Page::Logs && !screen.logs.games.is_empty()
    });
    let mut reports = Vec::new();
    for (index, game) in listed.logs.games.iter().enumerate() {
        if !game.recorded {
            continue;
        }
        run.handle(Event::PickGame(index));
        run.handle(Event::ShowReport);
        let opened = run.until("its report", |screen| {
            screen.logs.chosen == index && matches!(screen.logs.report.state, ReportState::Ready(_))
        });
        let ReportState::Ready(view) = &opened.logs.report.state else {
            unreachable!("the report is ready");
        };
        assert_eq!(view.log_kept, game.has_log, "the list and the report");
        reports.push((game.started, view.text.to_string()));
    }
    reports
}

/// A report holds the log of its own game and no other's: once the logs were cleared a later game's
/// log has the name of an earlier one's, and a run recorded before logs were named has its own. The
/// person's extra folders are not in it.
#[test]
fn a_report_holds_the_log_of_its_own_game_only() {
    const GONE: &str = "the log of this run is no longer kept.";
    let run_of =
        |started: u64, log: &str| run_json(started, 600, "larp", "v1.3.0", "High", 60.0, 40.0, log);
    let home = Home::new("history-own-log");
    let mut settings = picked(&home);
    settings.extra_folders = vec![ExtraFolder::new("/mnt/savanna/extras".into(), false)];
    keep(&home, &settings);
    let logs = home.folders().data.join("logs");
    fs::create_dir_all(&logs).expect("make the logs folder");
    fs::write(
        logs.join("sixstar-run-000001.log"),
        "the later game's line on /mnt/savanna/extras/x\n",
    )
    .expect("write a log");
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .expect("after 1970")
        .as_secs();
    let (first, second) = (now - 10_000, now);
    let mut unnamed = run_of(second, "");
    drop(unnamed.as_object_mut().expect("a run").remove("log"));
    for later in [run_of(second, "sixstar-run-000001.log"), unnamed] {
        put_record(
            &home.folders().data,
            &record(1200, &[run_of(first, "sixstar-run-000001.log"), later]),
        );
        let [(newer, its_own), (older, others)] = &reports(&home)[..] else {
            panic!("two games");
        };
        assert_eq!((*newer, *older), (epoch(second), epoch(first)));
        assert_eq!(
            its_own
                .matches("the later game's line on <folder>/x")
                .count(),
            1
        );
        assert!(!its_own.contains(GONE));
        let (own, recent) = others
            .split_once("the last three runs' logs")
            .expect("the recent logs");
        assert!(own.contains(GONE) && !own.contains("the later game's line"));
        assert_eq!(recent.matches("the later game's line").count(), 1);
    }

    // The later start could not be recorded: its log still belongs to no other, however short the
    // first game was and however soon the start followed its end.
    let alone = |length: u64, started: u64, log: Option<&str>| {
        let mut one = run_of(started, log.unwrap_or_default());
        let fields = one.as_object_mut().expect("a run");
        fields.insert("length".to_owned(), length.into());
        if log.is_none() {
            fields.remove("log");
        }
        put_record(&home.folders().data, &record(length, &[one]));
        let [(_, report)] = &reports(&home)[..] else {
            panic!("one recorded game");
        };
        report.clone()
    };
    for length in [30, 90, 3600] {
        for log in [Some("sixstar-run-000001.log"), None] {
            let report = alone(length, now - length - 5, log);
            assert!(
                report.contains(GONE) && !report.contains("the later game's line"),
                "{length} s, {log:?}: {report}"
            );
        }
    }
    // A game that ended at once keeps its own.
    let report = alone(0, now, Some("sixstar-run-000001.log"));
    assert!(!report.contains(GONE) && report.contains("the later game's line"));
}

/// Both halves joined: a record run and its log stand once, a log whose record names it by file
/// stands once, an old record's run without a log name joins the nearest log by its start, and an
/// old log with no record stands once.
#[test]
fn a_game_stands_once_when_its_log_and_record_join() {
    let home = Home::new("history-join");
    keep(&home, &picked(&home));
    let logs = home.folders().data.join("logs");
    fs::create_dir_all(&logs).expect("make the logs folder");
    let created = |path: &Path| {
        let meta = fs::metadata(path).expect("a log's metadata");
        meta.created()
            .or_else(|_| meta.modified())
            .expect("a log's time")
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("after 1970")
            .as_secs()
    };
    // A log with no record, from before this version.
    fs::write(
        logs.join("sixstar-run-000004.log"),
        "a log with no record\n",
    )
    .expect("write an old log");
    std::thread::sleep(Duration::from_millis(1100));
    // A recorded run whose log carries its name.
    fs::write(logs.join("sixstar-run-000001.log"), "joined log line\n").expect("write a log");
    std::thread::sleep(Duration::from_millis(1100));
    // An old record's run, which names no log: joined to the nearest log by its start.
    let unnamed_log = logs.join("sixstar-run-000003.log");
    fs::write(&unnamed_log, "the old record's log line\n").expect("write a log");
    let old_started = created(&unnamed_log);
    let mut unnamed = run_json(
        old_started,
        600,
        "larp",
        "v1.3.0",
        "High",
        50.0,
        40.0,
        "sixstar-run-000003.log",
    );
    drop(unnamed.as_object_mut().expect("a run object").remove("log"));
    let runs = [
        run_json(
            old_started + 1000,
            300,
            "larp",
            "v1.3.0",
            "High",
            61.0,
            43.0,
            "sixstar-run-000001.log",
        ),
        unnamed,
        run_json(
            old_started + 2000,
            900,
            "maker",
            "v2.0",
            "Balanced",
            55.0,
            31.0,
            "sixstar-run-000005.log",
        ),
    ];
    put_record(&home.folders().data, &record(1800, &runs));
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::OpenLogs);
    let shown = run.until("the joined list", |screen| {
        screen.page == Page::Logs && screen.logs.games.len() == 4
    });
    let games = &shown.logs.games;
    // Newest first: the run whose log is gone, the named run, the old record's run, the old log.
    assert_eq!(games[0].started, epoch(old_started + 2000));
    assert!(games[0].recorded && !games[0].has_log);
    assert_eq!(games[1].started, epoch(old_started + 1000));
    assert!(games[1].recorded && games[1].has_log);
    assert_eq!(games[1].average.as_deref(), Some("61"));
    assert_eq!(games[2].started, epoch(old_started));
    assert!(games[2].recorded && games[2].has_log);
    assert_eq!(games[2].average.as_deref(), Some("50"));
    assert!(!games[3].recorded && games[3].has_log);
    assert_eq!(games[3].ending, None);
    assert_eq!(games[3].build, "");
    assert_eq!(games[3].length, None);

    // The named log and the old record's log both open on the right text.
    run.handle(Event::PickGame(1));
    let picked = run.until("the joined log", |screen| {
        screen.logs.chosen == 1 && matches!(screen.logs.text, LogText::Read(_))
    });
    let LogText::Read(lines) = &picked.logs.text else {
        unreachable!("read")
    };
    assert_eq!(lines.line(0), Some("joined log line"));
    run.handle(Event::PickGame(2));
    let picked = run.until("the old record's log", |screen| {
        screen.logs.chosen == 2 && matches!(screen.logs.text, LogText::Read(_))
    });
    let LogText::Read(lines) = &picked.logs.text else {
        unreachable!("read")
    };
    assert_eq!(lines.line(0), Some("the old record's log line"));

    // A row without a log opens on its report, and LOG says its log is gone.
    run.handle(Event::PickGame(0));
    let gone = run.until("the report without a log", |screen| {
        screen.logs.chosen == 0
            && screen.logs.showing_report
            && matches!(screen.logs.report.state, ReportState::Ready(_))
    });
    assert!(!gone.logs.games[0].has_log);
    run.handle(Event::ShowLog);
    let gone_log = run.until("the log gone", |screen| {
        screen.logs.chosen == 0 && !screen.logs.showing_report
    });
    assert_eq!(gone_log.logs.text, LogText::Gone);
}
