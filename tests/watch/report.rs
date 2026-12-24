//! The report a person copies after a game.

use std::env;
#[cfg(target_os = "linux")]
use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use sixstar::engine::state::history;
use sixstar::engine::watch::{
    About, Card, Ended, KeptLog, PcFacts, Person, RunSource, Watch, play_time, run_report,
    utc_time, without_sources,
};

use crate::larp::{exited, info, presenting};
use crate::{append, log};

fn zebra() -> Person {
    Person {
        user: "zebra".into(),
        host: "zebra-desk".into(),
        home: PathBuf::from("/home/zebra"),
    }
}

fn card() -> Card {
    Card {
        name: "AMD Radeon RX 7900 XTX".into(),
        driver: "radv".into(),
        version: "Mesa 26.1.0".into(),
    }
}

const BEST_EFFORT: &str = "SixStar's report of a game. The user name, the host name and the home \
                           folder are taken out where they were found; that is best effort, so read \
                           it before you share it.";

/// Every web address goes, and of the person's own sources the host and the repository too, in any
/// case and without their scheme; a word that only holds one of them stays.
#[test]
fn a_line_loses_its_addresses_and_the_persons_sources() {
    let sources = [
        "https://Mirror.zebra.example:8443/files/larp.zip",
        "https://forge.example/zebra/stripes",
    ];
    for (line, wanted) in [
        (
            "from https://mirror.zebra.example:8443/files/larp.zip, then \"http://other.example/x\"",
            "from <address>, then \"<address>\"",
        ),
        (
            "MIRROR.ZEBRA.EXAMPLE:8443 and mirror.zebra.example answered",
            "<address> and <address> answered",
        ),
        (
            "built from zebra/stripes on forge.example",
            "built from <address> on <address>",
        ),
        (
            "notforge.example and larp.zip stay",
            "notforge.example and larp.zip stay",
        ),
        ("", ""),
    ] {
        assert_eq!(without_sources(line, sources), wanted);
    }
    assert_eq!(without_sources("a plain line", []), "a plain line");
}

#[test]
fn the_report_holds_the_versions_the_card_the_verdict_and_the_lines_without_the_person() {
    let (_folder, log) = log();
    let watch = Watch::new(log.clone(), Instant::now());
    let lines = [
        presenting(),
        info("cache folder Z:\\home\\Zebra\\.local\\share\\sixstar\\cache"),
        info("escaped \"Z:\\\\home\\\\zebra\\\\saves\" in a string"),
        info("read /home/zebra/.config/x and /HOME/ZEBRA"),
        info("forward z:/home/zebra/a"),
        info("C:\\users\\zebra\\AppData on zebra-desk as ZEBRA"),
        info("the host ZEBRA-DESK.local answered"),
        info("left alone: /home/zebrafish/x, zebras, steamuser, /home/other"),
        exited(-2_005_270_523),
    ];
    for line in &lines {
        append(&log, &line.raw);
    }
    let ending = watch.end(Ended::ByItself { code: Some(0) });
    let about = About {
        larp: "v1.3.0",
        proton: "GE-Proton10-25",
        card: Some(&card()),
        lists: None,
    };
    let time = "2026-12-13T09:00:00.000000Z  INFO larp_gpu::host:";
    let wanted = format!(
        "{BEST_EFFORT}
launcher: sixstar {version}
larp: v1.3.0
Proton: GE-Proton10-25
card: AMD Radeon RX 7900 XTX, driver radv Mesa 26.1.0
verdict: crashed with exit code -2005270523 (0x887A0005): DXGI_ERROR_DEVICE_REMOVED (GPU hung / driver reset)
the last lines of the log:
{presenting}
{time} cache folder ~\\.local\\share\\sixstar\\cache
{time} escaped \"~\\\\saves\" in a string
{time} read ~/.config/x and ~
{time} forward ~/a
{time} C:\\users\\<user>\\AppData on <host> as <user>
{time} the host <host>.local answered
{time} left alone: /home/zebrafish/x, zebras, steamuser, /home/other
[larp exited with code -2005270523]
",
        version = env!("CARGO_PKG_VERSION"),
        presenting = lines[0].plain,
    );
    assert_eq!(ending.report(&about, &zebra(), false), wanted);
}

#[test]
fn the_report_names_each_verdict_and_a_missing_card() {
    let about = About {
        larp: "v1.3.0",
        proton: "GE-Proton10-25",
        card: None,
        lists: None,
    };
    let cases = [
        (
            Ended::Stopped,
            Vec::new(),
            "verdict: stopped by the person\nthe last lines of the log:\n",
        ),
        (
            Ended::ByItself { code: Some(0) },
            vec![exited(0)],
            "verdict: ended by itself without an error\nthe last lines of the log:\n\
             [larp exited with code 0]\n",
        ),
        (
            Ended::ByItself { code: None },
            vec![info(
                "host device: no D3D12 device; command lists will not run",
            )],
            "verdict: crashed without an exit code: host-device initialization failure\n\
             the line: 2026-12-13T09:00:00.000000Z  INFO larp_gpu::host: host device: no D3D12 \
             device; command lists will not run\nthe last lines of the log:\n\
             2026-12-13T09:00:00.000000Z  INFO larp_gpu::host: host device: no D3D12 device; \
             command lists will not run\n",
        ),
        (
            Ended::ByItself { code: Some(5) },
            Vec::new(),
            "verdict: crashed with exit code 5 (0x00000005)\nthe last lines of the log:\n",
        ),
    ];
    for (ended, lines, tail) in cases {
        let (_folder, log) = log();
        let watch = Watch::new(log.clone(), Instant::now());
        for line in &lines {
            append(&log, &line.raw);
        }
        let wanted = format!(
            "{BEST_EFFORT}\nlauncher: sixstar {}\nlarp: v1.3.0\nProton: GE-Proton10-25\ncard: \
             unknown\n{tail}",
            env!("CARGO_PKG_VERSION")
        );
        assert_eq!(watch.end(ended).report(&about, &zebra(), false), wanted);
    }
}

#[test]
fn a_stop_by_the_controller_watch_is_not_the_persons() {
    let (_folder, log) = log();
    let watch = Watch::new(log, Instant::now());
    let about = About {
        larp: "v1.3.0",
        proton: "GE-Proton10-25",
        card: None,
        lists: None,
    };
    let wanted = format!(
        "{BEST_EFFORT}\nlauncher: sixstar {}\nlarp: v1.3.0\nProton: GE-Proton10-25\ncard: \
         unknown\nverdict: stopped by SixStar's controller watch\nthe last lines of the log:\n",
        env!("CARGO_PKG_VERSION")
    );
    assert_eq!(
        watch.end(Ended::Stopped).report(&about, &zebra(), true),
        wanted
    );
}

#[test]
fn names_the_system_does_not_give_take_nothing_out() {
    let (_folder, log) = log();
    let watch = Watch::new(log.clone(), Instant::now());
    let line = info("/home/zebra and / and zebra-desk");
    append(&log, &line.raw);
    let nobody = Person {
        user: String::new(),
        host: String::new(),
        home: PathBuf::from("/"),
    };
    let about = About {
        larp: "v1.3.0",
        proton: "GE-Proton10-25",
        card: None,
        lists: None,
    };
    let wanted = format!(
        "{BEST_EFFORT}\nlauncher: sixstar {}\nlarp: v1.3.0\nProton: GE-Proton10-25\ncard: \
         unknown\nverdict: crashed without an exit code\nthe last lines of the log:\n{}\n",
        env!("CARGO_PKG_VERSION"),
        line.plain
    );
    let report = watch
        .end(Ended::ByItself { code: None })
        .report(&about, &nobody, false);
    assert_eq!(report, wanted);
}

/// The report holds the lists switch and what its start let through, apart from the log's last
/// lines, with the person's home folder hidden there too.
#[test]
fn the_report_names_the_lists_switch_and_what_it_let_through() {
    let (_folder, log) = log();
    let watch = Watch::new(log, Instant::now());
    let about = About {
        larp: "v1.3.0",
        proton: "GE-Proton10-25",
        card: None,
        lists: Some("off, let through: variables MANGOHUD; older Proton /home/zebra/GE-Proton9-27"),
    };
    let report = watch.end(Ended::Stopped).report(&about, &zebra(), false);
    assert!(
        report.contains(
            "lists: off, let through: variables MANGOHUD; older Proton ~/GE-Proton9-27\nverdict: \
             stopped by the person\n"
        ),
        "{report:?}"
    );
    assert!(!report.contains("/home/zebra"), "{report:?}");
}

#[test]
fn this_person_is_read_from_the_system() {
    let person = Person::this();
    #[cfg(windows)]
    let expected = Person {
        user: env::var("USERNAME").unwrap_or_default(),
        host: env::var("COMPUTERNAME").unwrap_or_default(),
        home: env::var_os("USERPROFILE").map_or_default(PathBuf::from),
    };
    #[cfg(target_os = "linux")]
    let expected = Person {
        user: env::var("USER")
            .or_else(|_| env::var("LOGNAME"))
            .unwrap_or_default(),
        host: fs::read_to_string("/proc/sys/kernel/hostname")
            .unwrap()
            .trim_end()
            .to_owned(),
        home: env::var_os("HOME").map_or_default(PathBuf::from),
    };
    // macOS has no `/proc`; the `hostname` program is an independent witness of the host name.
    #[cfg(target_os = "macos")]
    let expected = Person {
        user: env::var("USER")
            .or_else(|_| env::var("LOGNAME"))
            .unwrap_or_default(),
        host: String::from_utf8(
            std::process::Command::new("hostname")
                .output()
                .expect("run hostname")
                .stdout,
        )
        .expect("hostname is text")
        .trim_end()
        .to_owned(),
        home: env::var_os("HOME").map_or_default(PathBuf::from),
    };
    assert_eq!(person, expected);
}

/// A run of the record, with its own log named.
fn recorded(started: u64, length: u64, log: Option<&str>) -> history::Run {
    history::Run {
        started,
        length,
        ending: history::Ending::ByItself,
        build: history::BuildInfo {
            id: None,
            name: "larp".into(),
            version: "v1.3.1".into(),
        },
        preset: Some(history::PresetInfo {
            id: Some("high".into()),
            name: "High".into(),
        }),
        log: log.map(str::to_owned),
        average: Some(60.0),
        lowest: Some(40.0),
        video_memory: Some(9626),
    }
}

fn facts() -> PcFacts {
    PcFacts {
        card: Some(card()),
        memory: Some(64 << 30),
        threads: Some(24),
        display: Some((2560, 1440)),
        processor: "A processor of eight cores".into(),
        system: "A system (Linux 6.11 x86_64)".into(),
    }
}

/// The archive's files, by their names inside it, read as text.
fn zip_files(zip: &[u8]) -> std::collections::BTreeMap<String, String> {
    use std::io::Read;

    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip)).expect("a ZIP");
    let mut files = std::collections::BTreeMap::new();
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).expect("an entry");
        let mut text = String::new();
        file.read_to_string(&mut text).expect("text");
        files.insert(file.name().expect("an entry's name").into_owned(), text);
    }
    files
}

#[test]
fn play_time_and_utc_time_are_read_as_the_window_shows_them() {
    for (seconds, wanted) in [
        (0, "less than a minute"),
        (59, "less than a minute"),
        (60, "1 min"),
        (42 * 60, "42 min"),
        (59 * 60 + 59, "59 min"),
        (60 * 60, "1 h 0 min"),
        (14 * 3600 + 22 * 60, "14 h 22 min"),
    ] {
        assert_eq!(play_time(seconds), wanted, "{seconds} s");
    }
    assert_eq!(utc_time(0), "1970-01-01 00:00 UTC");
    assert_eq!(utc_time(951_827_696), "2000-02-29 12:34 UTC");
    assert_eq!(utc_time(1_704_067_200), "2024-01-01 00:00 UTC");
}

/// PB4-c: a run's report holds its numbers, its own log while kept, the last three runs' logs
/// still kept, SixStar's settings, larp's settings and the computer's facts, and its ZIP holds
/// the same files; the person's names, web addresses and secrets are taken out of it all.
#[test]
fn a_run_report_holds_its_numbers_and_files_without_names_or_secrets() {
    let run = recorded(1_704_067_200, 14 * 60, Some("sixstar-run-000003.log"));
    let own = KeptLog {
        name: "sixstar-run-000003.log".into(),
        text: "2026-12-24T14:22:00.000000Z  INFO larp_gpu::host: 60.0 fps, 16.7 ms/frame\n\
               login password=hunter2 from someone@example.org as zebra on zebra-desk\n\
               token: abcdef1234567890abcdef1234567890abcdef12\n\
               Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.payload\n\
               hook https://hooks.example/services/T0/B0/XXXX and sk-live-1234567890abcdef\n\
               Account ID: 123456789\n\
               saved in /home/zebra/saves/slot1.sav\n\
               source https://forge.example/zebra/stripes\n"
            .into(),
    };
    let other = KeptLog {
        name: "sixstar-run-000004.log".into(),
        text: "the game's own line 4\n".into(),
    };
    let build = vec![(
        "settings.ini".to_owned(),
        "gamma = 20\npassword = in-larp-file\n".to_owned(),
    )];
    let launcher = serde_json::json!({
        "game_folder": "/home/zebra/games/my game",
        "token": "launcher-token-0123456789",
        "sources": ["https://mirror.example/list/"],
    })
    .to_string();
    let sources = vec!["https://forge.example/zebra/stripes".to_owned()];
    let source = RunSource {
        run: &run,
        log: Some(&own),
        recent: std::slice::from_ref(&other),
        launcher_settings: &launcher,
        build_settings: &build,
        pc: &facts(),
    };
    let report = run_report(&source, &zebra(), &sources);
    let text = &report.text;
    for wanted in [
        "run: 2024-01-01 00:00 UTC, 14 min, ended by itself",
        "build: larp v1.3.1",
        "preset: High",
        "average: 60 FPS",
        "lowest: 40 FPS",
        "video memory: 9.4\u{a0}GB",
        "the log of this run (sixstar-run-000003.log):",
        "the last three runs' logs that are still kept:",
        "== sixstar-run-000004.log ==",
        "the game's own line 4",
        "SixStar's settings:",
        "larp's settings (settings.ini):",
        "gamma = 20",
        "card: AMD Radeon RX 7900 XTX, driver radv Mesa 26.1.0",
        "RAM: 64 GB",
        "threads: 24",
        "display: 2560x1440",
        "processor: A processor of eight cores",
        "OS: A system (Linux 6.11 x86_64)",
        "2026-12-24T14:22:00.000000Z  INFO larp_gpu::host: 60.0 fps, 16.7 ms/frame",
        "saved in ~/saves/slot1.sav",
        "<email>",
        "password=<secret>",
        "<address>",
    ] {
        assert!(text.contains(wanted), "missing {wanted:?} in:\n{text}");
    }
    for secret in [
        "zebra",
        "zebra-desk",
        "hunter2",
        "someone@example.org",
        "abcdef1234567890abcdef1234567890abcdef12",
        "eyJhbGciOiJIUzI1NiJ9",
        "hooks.example",
        "sk-live",
        "123456789",
        "in-larp-file",
        "launcher-token-0123456789",
        "forge.example",
        "mirror.example",
        "/home/",
    ] {
        assert!(!text.contains(secret), "{secret:?} stays in:\n{text}");
    }

    // The ZIP holds the report, the logs, SixStar's settings and larp's settings, redacted too.
    let files = zip_files(&report.zip().expect("the ZIP"));
    let names: Vec<&str> = files.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "build-settings/settings.ini",
            "launcher-settings.json",
            "logs/sixstar-run-000003.log",
            "logs/sixstar-run-000004.log",
            "report.txt",
        ]
    );
    assert_eq!(files["report.txt"], *text);
    assert!(!files["launcher-settings.json"].contains("/home/zebra"));
    assert!(!files["launcher-settings.json"].contains("launcher-token"));
    assert!(!files["build-settings/settings.ini"].contains("in-larp-file"));
    assert!(!files["logs/sixstar-run-000003.log"].contains("hunter2"));
    assert!(!files["logs/sixstar-run-000003.log"].contains("someone@example.org"));
    assert!(files["logs/sixstar-run-000004.log"].contains("the game's own line 4"));
}

/// PB4-c: a run whose log is no longer kept still has its own numbers and says so; the ZIP holds
/// what remains of the last three runs' logs among those still kept.
#[test]
fn a_run_whose_log_is_gone_says_so_and_the_zip_holds_what_remains() {
    let run = recorded(1_704_067_200, 90, Some("sixstar-run-000001.log"));
    let launcher = "{}".to_owned();
    let build: Vec<(String, String)> = Vec::new();
    let kept = KeptLog {
        name: "sixstar-run-000020.log".into(),
        text: "still kept\n".into(),
    };
    let sources: Vec<String> = Vec::new();
    let gone = RunSource {
        run: &run,
        log: None,
        recent: &[],
        launcher_settings: &launcher,
        build_settings: &build,
        pc: &facts(),
    };
    let report = run_report(&gone, &zebra(), &sources);
    assert!(
        report
            .text
            .contains("the log of this run is no longer kept.")
    );
    assert!(
        report
            .text
            .contains("none of the last three runs' logs are kept.")
    );
    for wanted in [
        "average: 60 FPS",
        "lowest: 40 FPS",
        "video memory: 9.4\u{a0}GB",
    ] {
        assert!(report.text.contains(wanted), "{wanted}");
    }
    let files = zip_files(&report.zip().expect("the ZIP"));
    assert!(
        files.keys().all(|name| !name.starts_with("logs/")),
        "{:?}",
        files.keys().collect::<Vec<_>>()
    );
    assert!(files.contains_key("report.txt"));

    // With one of the last three runs' logs still kept, the ZIP holds that one and says nothing
    // about a log of its own.
    let partial = RunSource {
        run: &run,
        log: None,
        recent: std::slice::from_ref(&kept),
        launcher_settings: &launcher,
        build_settings: &build,
        pc: &facts(),
    };
    let report = run_report(&partial, &zebra(), &sources);
    assert!(
        report
            .text
            .contains("the log of this run is no longer kept.")
    );
    assert!(report.text.contains("== sixstar-run-000020.log =="));
    assert!(report.text.contains("still kept"));
    let files = zip_files(&report.zip().expect("the ZIP"));
    assert_eq!(files["logs/sixstar-run-000020.log"], "still kept\n");
    assert!(files.contains_key("report.txt"));
}

/// The secrets a report hides, and the plain lines it leaves alone.
#[test]
fn secrets_are_hidden_and_ordinary_lines_stay() {
    let cases = [
        (
            "carrier=42 timeout=9.5",
            "carrier=42 timeout=9.5",
            Vec::<&str>::new(),
        ),
        (
            "password: \"p@ss word\"",
            "password: \"<secret>",
            vec!["p@ss", "word\""],
        ),
        (
            "password = in-larp-file",
            "password = <secret>",
            vec!["in-larp-file"],
        ),
        (
            "{\"a\":\"1\",\"token\":\"tok-123456789\"}",
            "{\"a\":\"1\",\"token\":\"<secret>\"}",
            vec!["tok-123456789"],
        ),
        (
            "set-cookie: sessionid=abc; path=/",
            "set-cookie: <secret>; path=/",
            vec!["sessionid=abc"],
        ),
        (
            "mail ours@example.org or <someone@example.org>, not larp@v1",
            "mail <email> or <<email>>, not larp@v1",
            vec!["ours@example.org", "someone@example.org"],
        ),
        (
            "key ghp_0123456789abcdef0123456789abcdef0123 here",
            "key <secret> here",
            vec!["ghp_0123456789"],
        ),
        (
            "plain https://example.org/a?b=c stays an address marker",
            "plain <address> stays an address marker",
            vec!["example.org/a"],
        ),
        ("x-api-key: k-123", "x-api-key: <secret>", vec!["k-123"]),
        (
            "the account id: 987654321 changed",
            "the account id: <secret> changed",
            vec!["987654321"],
        ),
        ("login: secret-pass", "login: <secret>", vec!["secret-pass"]),
        (
            "the password is hunter2",
            "the password is <secret>",
            vec!["hunter2"],
        ),
        (
            "plain line 2026-12-13T09:00:00.000000Z  INFO larp_gpu::host: 60.0 fps, 610 draws/frame",
            "plain line 2026-12-13T09:00:00.000000Z  INFO larp_gpu::host: 60.0 fps, 610 draws/frame",
            Vec::new(),
        ),
    ];
    for (line, wanted, secrets) in cases {
        let run = recorded(0, 60, Some("sixstar-run-000001.log"));
        let kept = KeptLog {
            name: "sixstar-run-000001.log".into(),
            text: format!("{line}\n"),
        };
        let source = RunSource {
            run: &run,
            log: Some(&kept),
            recent: &[],
            launcher_settings: "",
            build_settings: &[],
            pc: &facts(),
        };
        let text = run_report(&source, &zebra(), &[]).text;
        assert!(
            text.contains(wanted),
            "{wanted:?} missing for {line:?} in:\n{text}"
        );
        for secret in secrets {
            assert!(
                !text.contains(secret),
                "{secret:?} stays for {line:?} in:\n{text}"
            );
        }
    }
}
