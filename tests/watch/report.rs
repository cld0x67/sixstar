//! The report a person copies after a game.

use std::env;
#[cfg(target_os = "linux")]
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use sixstar::engine::state::{ExtraFolder, OwnPreset, Profile, Proton, Settings, history};
use sixstar::engine::watch::{
    About, Card, Ended, KeptLog, PcFacts, Person, RunReport, RunSource, Watch, play_time,
    run_report, utc_time, without_sources,
};

use crate::larp::{exited, info, presenting};
use crate::{append, log};

fn zebra() -> Person {
    Person {
        user: "zebra".into(),
        host: "zebra-desk".into(),
        home: PathBuf::from("/home/zebra"),
        folders: Vec::new(),
    }
}

fn card() -> Card {
    Card {
        name: "AMD Radeon RX 7900 XTX".into(),
        driver: "radv".into(),
        version: "Mesa 26.1.0".into(),
    }
}

const HEAD: &str = "SixStar's report of a game.\n\
                    Logs can still name you. Check and clean them before sharing.";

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
        "{HEAD}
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
            "{HEAD}\nlauncher: sixstar {}\nlarp: v1.3.0\nProton: GE-Proton10-25\ncard: \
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
        "{HEAD}\nlauncher: sixstar {}\nlarp: v1.3.0\nProton: GE-Proton10-25\ncard: \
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
        folders: vec![PathBuf::from("/")],
    };
    let about = About {
        larp: "v1.3.0",
        proton: "GE-Proton10-25",
        card: None,
        lists: None,
    };
    let wanted = format!(
        "{HEAD}\nlauncher: sixstar {}\nlarp: v1.3.0\nProton: GE-Proton10-25\ncard: \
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
        folders: Vec::new(),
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
        folders: Vec::new(),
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
        folders: Vec::new(),
    };
    assert_eq!(person, expected);
}

/// A run of the record, with its own log named.
fn recorded(started: u64, length: u64, log: Option<&str>) -> history::Run {
    history::Run {
        started,
        ended: None,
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
    let settings = Settings::default();
    let sources = vec!["https://forge.example/zebra/stripes".to_owned()];
    let source = RunSource {
        run: &run,
        log: Some(&own),
        recent: std::slice::from_ref(&other),
        settings: &settings,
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
        "SixStar's settings now:",
        "larp's settings now (settings.ini):",
        "gamma = 20\n(1 other line left out)",
        "PC now:",
        "card: AMD Radeon RX 7900 XTX, driver radv Mesa 26.1.0",
        "RAM: 64 GB",
        "threads: 24",
        "display: 2560x1440",
        "processor: A processor of eight cores",
        "OS: A system (Linux 6.11 x86_64)",
        "2026-12-24T14:22:00.000000Z  INFO larp_gpu::host: 60.0 fps, 16.7 ms/frame",
        "[5 lines left out: they may hold a password, a key or a name]\n\
         saved in ~/saves/slot1.sav\nsource <address>\n",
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
        "forge.example",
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
    let settings = Settings::default();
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
        settings: &settings,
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
        settings: &settings,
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

/// The report of a run with `log` as its own, made by `person` with `settings`.
fn report_with(log: &str, person: &Person, settings: &Settings) -> RunReport {
    let kept = KeptLog {
        name: "sixstar-run-000001.log".into(),
        text: log.to_owned(),
    };
    let source = RunSource {
        run: &recorded(0, 60, Some("sixstar-run-000001.log")),
        log: Some(&kept),
        recent: &[],
        settings,
        build_settings: &[],
        pc: &facts(),
    };
    run_report(&source, person, &[])
}

/// What becomes of `log` in a run's report, and in the last lines of a crash's.
fn shared(log: &str, person: &Person) -> [String; 2] {
    let run = report_with(log, person, &Settings::default());
    let (_, own) = run.files.into_iter().next().expect("the run's log");
    let (_folder, path) = crate::log();
    append(&path, log);
    let ending = Watch::new(path, Instant::now()).end(Ended::ByItself { code: Some(0) });
    let about = About {
        larp: "v1.3.0",
        proton: "GE-Proton10-25",
        card: None,
        lists: None,
    };
    let crash = ending.report(&about, person, false);
    let (_, last_lines) = crash
        .split_once("the last lines of the log:\n")
        .expect("the last lines");
    [own, last_lines.to_owned()]
}

const LEFT_OUT: &str = "[1 line left out: it may hold a password, a key or a name]\n";

/// A line that looks like it carries a password, a token, a key or an account leaves both reports
/// whole, in each way programs write one, and so do the lines its value goes on in.
#[test]
fn a_line_that_may_carry_a_secret_leaves_the_report_whole() {
    for line in [
        // Its key as a word, a pair, a setting, JSON, in capitals and in the middle of a name.
        "the password is hunter2",
        "password: \"p@ss word\"",
        "auth_token = abc123",
        "client_secret = x",
        "LARP_TOKEN=abc123",
        "my_webhook = abc",
        "x-api-key: k-123",
        "{\"accessToken\": \"shorttoken\"}",
        "{\"privateKey\": \"abc123\"}",
        "{\"tokens\": [\"abc123\", \"def456\"]}",
        "csrftoken=def456789",
        "Proxy-Authorization: Basic dXNlcjpwYXNz",
        "Cookie: session=abc123; other=def456789",
        // A key that has a harmless meaning too, with a value.
        "session = abc123",
        "pass = x",
        "db_pass: k3y",
        "login: hunter2",
        "account_id = 123456789",
        "the account id 987654321 changed",
        "menu_key = ab12cd34",
        "key=hunter2abc",
        "{\"key\": \"hunter2abc\"}",
        "pin: 4711",
        "otp = 123456",
        "psk=stripes",
        // A token alone.
        "key ghp_0123456789abcdef0123456789abcdef0123 here",
        "eyJhbGciOiJIUzI1NiJ9.payload.x1",
        "sent 5f0c1a9e7b3d4c2f8a6e0d1b",
        "id 123e4567-e89b-12d3-a456-426614174000",
        "code AB12C-DE34F-GH56I-JK78L",
        "player 76561198000000001 joined",
        // Escaped, and with a colour in the middle of the key.
        "{\\\"p\\u0061ssword\\\":\\\"hunter2\\\"}",
        "pass\u{1b}[2mword=hunter2",
    ] {
        for shared in shared(line, &zebra()) {
            assert_eq!(shared, LEFT_OUT, "{line:?}");
        }
    }
    for (log, lines) in [
        ("password:\nhunter2\nplain\n", 2),
        ("\"tokens\": [\n  \"abc\",\n  \"def\"\n],\nplain\n", 4),
        ("secret = \"one\ntwo\"\nplain\n", 2),
        (
            "-----BEGIN PRIVATE KEY-----\nMIIB\nabcd\n-----END PRIVATE KEY-----\nplain\n",
            4,
        ),
    ] {
        let wanted =
            format!("[{lines} lines left out: they may hold a password, a key or a name]\nplain\n");
        for shared in shared(log, &zebra()) {
            assert_eq!(shared, wanted, "{log:?}");
        }
    }
    // A key that holds the person's own name.
    let steam = Person {
        user: "steam".into(),
        ..zebra()
    };
    for shared in shared("steam_id=12345678", &steam) {
        assert_eq!(shared, LEFT_OUT);
    }
}

/// Lines that only look a little like a secret stay: the log is what a report is for.
#[test]
fn ordinary_lines_stay_in_the_report() {
    let log = "2026-12-13T09:00:00.000000Z  INFO larp_gpu::host: 60.0 fps, 610 draws/frame\n\
               carrier=42 timeout=9.5\n\
               INFO larp_hle::session: session watch (L3 + R3)\n\
               shadow pass: 1024 px, first pass: done\n\
               pipeline key: 12, menu_key = F10\n\
               larp: unhandled exception at larp-image-b99f876b74d4a77f.dll+0x2219650\n\
               rsp 0x00007ffd1234abcd rip 0x0000000140012345\n\
               /usr/lib/x86_64-linux-gnu/libvulkan.so.1 and LARP_DSTORAGE_STAGING_MB=512\n\
               texture_distance_medium_mat=3 graphics_quality_preset=2\n\
               account: none\n\
               pipeline cache key: 12, mapping: 4096, spin: 64\n\
               0024:err:module:import_dll Library rpcrt4.dll (which is needed by L\"C:\\\\x.dll\") not found\n\
               0114:fixme:kernelbase:AppPolicyGetProcessTerminationMethod FFFFFFFA, 0021FE74\n\
               0024:trace:loaddll:build_module Loaded L\"C:\\\\windows\\\\system32\\\\winmm.dll\" at 7B600000: builtin\n\
               0024:Call ntdll.NtClose@4(00000040) ret=7b62 foo::bar@baz larp:core@v1.3.0\n\
               wineserver: using server-side synchronization at 12:34:56:78\n\
               INFO: Running 'GE-Proton11-17-x86_64' using runtime 'steamrt4'\n\
               ProtonFixes[114] INFO: Running protonfixes on \"GE-Proton11-17\", build at 2026-12-06 07:55:59+00:00.\n\
               card 0000:03:00.0 vendor 0x1002, sum de:ad:be:ef:00:11:22:33\n";
    for shared in shared(log, &zebra()) {
        assert_eq!(shared, log);
    }
}

/// The person's folders outside their home go as the home does, behind each letter a drive of
/// Wine's can have and in each way to begin at the system's root; another folder stays.
#[test]
fn the_folders_a_person_chose_never_show() {
    let mut settings = Settings::default();
    settings.game_folder = Some("/run/media/Stripes Disk/title".into());
    settings.game_exe = Some("/mnt/herd/play/title.exe".into());
    settings.extra_folders = vec![ExtraFolder::new("/mnt/savanna/extras".into(), true)];
    settings.proton = Proton::installed("/mnt/savanna/tools/GE-Proton9-27".into());
    let person = Person {
        home: PathBuf::from("/mnt/archive/people/zebra"),
        ..zebra()
    }
    .with_folders_of(&settings, Some(Path::new("/mnt/Herd Disk/sixstar")));

    let home = r"W:\archive\people\zebra\x.ini";
    let title = r"W:\Stripes Disk\title\x.ini";
    for (path, stand_in) in [(home, "~"), (title, "<folder>")] {
        for (log, wanted) in [
            (path.to_owned(), r"\x.ini"),
            (path.replace('\\', "/"), "/x.ini"),
            (path.replace('\\', r"\\"), r"\\x.ini"),
            (path.replace('\\', r"\\\\"), r"\\\\x.ini"),
            (path.replace('\\', r"\/"), r"\/x.ini"),
            (wide(path), r"\x.ini"),
        ] {
            for shared in shared(&log, &person) {
                assert_eq!(shared, format!("{stand_in}{wanted}\n"), "{log:?}");
            }
        }
    }
    for (line, wanted) in [
        (r"\\?\unix\mnt\archive\people\zebra\x", r"~\x"),
        (r"\\.\unix\mnt\savanna\extras\x", r"<folder>\x"),
        (r"\\\\?\\unix\\mnt\\savanna\\extras\\x", r"<folder>\\x"),
        (
            "/proc/self/root/mnt/archive/people/zebra/x",
            "/proc/self/root~/x",
        ),
        ("/run/host/mnt/savanna/extras/x", "/run/host<folder>/x"),
        (
            "logs in /mnt/Herd Disk/sixstar/logs",
            "logs in <folder>/logs",
        ),
        (r"Z:\mnt\herd\play\title.exe", r"<folder>\title.exe"),
        (
            "older Proton /mnt/savanna/tools/GE-Proton9-27",
            "older Proton <folder>/GE-Proton9-27",
        ),
        (
            r"C:\windows\system32\winmm.dll and W:\archive\others",
            r"C:\windows\system32\winmm.dll and W:\archive\others",
        ),
        (
            "/mnt/savanna/other and /mnt/savanna/extras2",
            "/mnt/savanna/other and /mnt/savanna/extras2",
        ),
    ] {
        for shared in shared(line, &person) {
            assert_eq!(shared, format!("{wanted}\n"), "{line:?}");
        }
    }
}

/// A name goes in each form Windows, Wine and old programs write it in, beside a word that only
/// looks like one of them.
#[test]
fn a_name_never_shows_in_a_form_programs_give_it() {
    let person = |user: &str, host: &str| Person {
        user: user.into(),
        host: host.into(),
        home: PathBuf::from("/"),
        folders: Vec::new(),
    };
    let long_host = "zebra-workstation-of-stripes";
    for (user, host, line, wanted) in [
        // Wine's debug lines.
        (
            "josé",
            "",
            r#"L"Z:\\home\\jos\00e9\\x""#,
            r#"L"Z:\\home\\<user>\\x""#,
        ),
        (
            "斑马",
            "",
            r#"L"Z:\\home\\\6591\9a6c""#,
            r#"L"Z:\\home\\<user>""#,
        ),
        // Short names of Windows and of Wine.
        (
            "jane.smithson",
            "",
            r"C:\Users\JANE~1.SMI\x",
            r"C:\Users\<user>\x",
        ),
        (
            "jane.smithson",
            "",
            r"C:\Users\JA3F2C~1.SMI\x",
            r"C:\Users\<user>\x",
        ),
        (
            "jane.smithson",
            "",
            r"C:\Users\JANE~B2C.SMI\x",
            r"C:\Users\<user>\x",
        ),
        (
            "zebrasaurus",
            "",
            r"ZEBR~B2C and ZE3F2C~1, not ZEBU~B2C or ZEBRAS~X",
            r"<user> and <user>, not ZEBU~B2C or ZEBRAS~X",
        ),
        ("Jo Stripes", "", "JO_S~A01", "<user>"),
        // A computer's name of more than 15 letters, cut and whole.
        ("", long_host, "on ZEBRA-WORKSTATI.", "on <host>."),
        (
            "",
            long_host,
            "on zebra-workstation-of-stripes.lan",
            "on <host>.lan",
        ),
        (
            "",
            "ZEBRA-WORKSTATI",
            "on zebra-workstation-of-stripes.lan, not zebra-work",
            "on <host>.lan, not zebra-work",
        ),
        // Something no one sees parts it from the word before.
        ("zebra", "", "loading\rzebra", "loading <user>"),
        ("zebra", "", "loading\u{b}zebra\u{c}x", "loading <user> x"),
        ("zebra", "", "loading\u{8}zebra", "loading <user>"),
        (
            "zebra",
            "",
            "loading\u{1b}[2mzebra\u{1b}[0mx",
            "loading<user>x",
        ),
        ("zebra", "", "ze\u{1b}[1mbra", "<user>"),
        // Other accents, and none.
        (
            "José",
            "",
            "of JOSE, Jos? and JosÃ©",
            "of <user>, <user> and <user>",
        ),
        (
            "Łukasz",
            "",
            "Lukasz ?ukasz Å\u{81}ukasz",
            "<user> <user> <user>",
        ),
    ] {
        for shared in shared(line, &person(user, host)) {
            assert_eq!(shared, format!("{wanted}\n"), "{line:?}");
        }
    }
}

/// The crash panel keeps 8 KiB of a line: a name cut there loses its beginning too, as nobody
/// finds it in the piece.
#[test]
fn a_line_cut_inside_a_name_keeps_no_piece_of_it() {
    let person = Person {
        user: "zebrasaurus".into(),
        home: PathBuf::from("/home/zebrasaurus"),
        ..zebra()
    };
    let before = format!("{} /home/", "x".repeat((8 << 10) - 14));
    let log = format!("{before}zebrasaurus/saves\n");
    let [own, crash] = shared(&log, &person);
    let start = "x".repeat((8 << 10) - 14);
    assert!(own == format!("{start} ~/saves\n"), "the run's own log");
    assert!(
        crash == format!("{start} /home/...\n"),
        "{:?}",
        &crash[start.len()..]
    );
}

/// The number of a person's account and of their network card goes, and the line stays.
#[test]
fn account_numbers_and_network_cards_go_alone() {
    for (line, wanted) in [
        (
            "read /opt/Steam/userdata/123456789/config",
            "read /opt/Steam/userdata/<id>/config",
        ),
        (
            r"C:\\Steam\\userdata\\123456789\\7",
            r"C:\\Steam\\userdata\\<id>\\7",
        ),
        ("client [U:1:123456789] ready", "client [U:1:<id>] ready"),
        (
            "eth0 a1:b2:c3:d4:e5:f6 up, was A1-B2-C3-D4-E5-F6",
            "eth0 <mac> up, was <mac>",
        ),
    ] {
        for shared in shared(line, &zebra()) {
            assert_eq!(shared, format!("{wanted}\n"));
        }
    }
}

/// A long line of what a search begins at costs no more than its length: the report would never
/// come.
#[test]
fn a_long_line_is_filtered_at_once() {
    // Without optimisation the same work takes several times as long.
    let limit = Duration::from_secs(if cfg!(debug_assertions) { 5 } else { 1 });
    for part in [
        "@",
        "ab://",
        "a:b@c",
        "key: ab12cd ",
        "user id ",
        "session:[",
        r"\u{",
    ] {
        let line = part.repeat(200_000 / part.len());
        let begun = Instant::now();
        drop(report_with(&line, &zebra(), &Settings::default()));
        let took = begun.elapsed();
        assert!(took < limit, "{part:?} took {took:?}");
    }
}

/// More long lines whose searches must stop where the next one begins. For a release build: without
/// optimisation this takes minutes where it is red.
#[test]
fn a_long_line_of_half_addresses_or_of_the_computers_name_is_filtered_at_once() {
    let person = Person {
        host: "DESKTOP-ABC1234".into(),
        ..zebra()
    };
    let mut slow = Vec::new();
    for (part, length) in [
        ("=:x@a", 100_000),
        ("=@a.b", 100_000),
        ("DESKTOP-ABC1234-", 400_000),
        // As long as the last one, and nothing in it is a name.
        ("DESKTOP-XYZ1234-", 400_000),
    ] {
        let line = part.repeat(length / part.len());
        let begun = Instant::now();
        drop(report_with(&line, &person, &Settings::default()));
        let took = begun.elapsed();
        println!("{part:?} of {length} bytes took {took:?}");
        if took > Duration::from_secs(1) {
            slow.push((part, took));
        }
    }
    assert!(slow.is_empty(), "{slow:?}");
}

/// Addresses go whole, with the token in them, whatever their scheme and host, and so do emails.
#[test]
fn addresses_and_emails_go_whole() {
    for (line, wanted) in [
        ("ask https://example.org/a?b=c again", "ask <address> again"),
        ("http://[2001:db8::1]:8000/services/T0/B0/XYZ", "<address>"),
        ("ws://relay.example/room?k=abc123#x", "<address>"),
        ("ftp://someone:hunter2@localhost/files", "<address>"),
        (
            "{\"hook\": \"https:\\/\\/hooks.example\\/services\\/T0\"}",
            "{\"hook\": \"<address>\"}",
        ),
        (
            "mail ours@example.org or <someone@example.org>, not larp@v1.3.0",
            "mail <email> or <<email>>, not larp@v1.3.0",
        ),
        ("from git@forge.example:someone/stripes.git", "from <email>"),
        (
            "proxy=ours:hunter2@localhost:3128, then ours:p:w@10.0.0.7",
            "proxy=<address>, then <address>",
        ),
        (
            "ours:hunter2@forge.example:8080/x and C:/x@home",
            "<address> and C:/x@home",
        ),
    ] {
        for shared in shared(line, &zebra()) {
            assert_eq!(shared, format!("{wanted}\n"));
        }
    }
}

/// `text` as a Windows program's UTF-16 reads byte by byte.
fn wide(text: &str) -> String {
    text.chars().flat_map(|letter| [letter, '\0']).collect()
}

/// A report made from `C:\Users\<name>` holds the name in no spelling, and says what it knows of
/// the settings without a path.
#[test]
fn a_report_made_on_windows_never_names_the_person() {
    let person = Person {
        user: "Zebra Stripes".into(),
        host: "ZEBRA-PC".into(),
        home: PathBuf::from(r"C:\Users\Zebra Stripes"),
        folders: Vec::new(),
    };
    let path = r"C:\Users\Zebra Stripes\Games\x";
    for (log, wanted) in [
        (path.to_owned(), r"~\Games\x"),
        (path.to_uppercase(), r"~\GAMES\X"),
        (path.replace('\\', "/"), "~/Games/x"),
        (path.replace('\\', r"\\"), r"~\\Games\\x"),
        (path.replace('\\', r"\\\\"), r"~\\\\Games\\\\x"),
        (format!(r"\\?\{path}"), r"~\Games\x"),
        (format!(r"\\?\{path}").replace('\\', r"\\"), r"~\\Games\\x"),
        (r"\\?\D:\Games\x".to_owned(), r"\\?\D:\Games\x"),
        (
            path.replace('\\', r"\\").replace("Zebra", r"\u005aebra"),
            r"~\\Games\\x",
        ),
        (
            path.replace('\\', r"\\").replace("Zebra", r"\x5Aebra"),
            r"~\\Games\\x",
        ),
        // The backslash in front belongs to the folder or to the escape: nobody can tell.
        (
            path.replace("Zebra", r"\u005aebra"),
            r"C:\Users<user>\Games\x",
        ),
        (path.replace(' ', "%20"), r"~\Games\x"),
        (r"C:\Users\ZEBRAS~1\AppData".to_owned(), r"~\AppData"),
        (
            r"D:\saves\zebra_old on zebra-pc".to_owned(),
            r"D:\saves\<user>_old on <host>",
        ),
        ("\u{1b}[2mzebra\u{1b}[0m".to_owned(), "<user>"),
        (wide(path), r"~\Games\x"),
        (wide("\u{1b}[2mzebra\u{1b}[0m"), "<user>"),
    ] {
        for shared in shared(&log, &person) {
            assert_eq!(shared, format!("{wanted}\n"), "{log:?}");
        }
    }
    let on_a_server = Person {
        home: PathBuf::from(r"\\server\homes\Zebra Stripes"),
        ..person.clone()
    };
    for front in [r"\\", r"\\?\UNC\"] {
        let log = format!(r"{front}server\homes\Zebra Stripes\Games");
        for shared in shared(&log, &on_a_server) {
            assert_eq!(shared, "~\\Games\n", "{log:?}");
        }
    }
    // The same UTF-16 as JSON writes it.
    let escaped = |text: &str| -> String {
        text.chars()
            .map(|letter| format!("{}\\u0000", letter.to_string().replace('\\', r"\\")))
            .collect()
    };
    for shared in shared(&escaped(path), &person) {
        assert_eq!(shared, format!("~\\u0000{}\n", escaped(r"\Games\x")));
    }

    let mut settings = Settings::default();
    settings.game_folder = Some(path.into());
    settings.game_exe = Some(format!(r"{path}\zebra.exe").into());
    settings.data_folder = Some(path.into());
    settings.extra_folders = vec![ExtraFolder::new(path.into(), true)];
    settings.profile = Profile::own("Zebra's own".into());
    settings.own_presets = vec![OwnPreset::new(
        "Zebra's own".into(),
        [("gamma".into(), "20".into())].into(),
    )];
    settings.profile_switches = [
        ("gamma".into(), "20".into()),
        ("LARP_RESOLUTION".into(), path.into()),
        ("picture/zebra".into(), "zebra".into()),
    ]
    .into();
    settings.proton = Proton::Installed {
        path: path.into(),
        unknown: serde_json::Map::new(),
    };
    settings.extra_variables = [
        ("DXVK_HUD".into(), "fps".into()),
        ("PROTON_LOG".into(), "abcdefghijkl0123456789mnop".into()),
        ("ZEBRA".into(), "hunter2".into()),
    ]
    .into();
    let report = report_with("plain\n", &person, &settings);
    let (_, shown) = report
        .files
        .iter()
        .find(|(name, _)| name == "launcher-settings.json")
        .expect("the settings");
    assert_eq!(
        *shown,
        r#"{
  "sandbox_off": false,
  "lists_off": false,
  "sound": true,
  "controllers": true,
  "network": false,
  "microphone": false,
  "own_data_folder": true,
  "extra_folders": 1,
  "writable_extra_folders": 1,
  "build": "official",
  "own_sources": 0,
  "profile": "own",
  "own_presets": 1,
  "profile_switches": {
    "LARP_RESOLUTION": "(another value)",
    "gamma": "20"
  },
  "other_profile_switches": 1,
  "proton": "another installed one",
  "hdr": false,
  "ntsync": true,
  "wayland_driver_options": {},
  "other_wayland_driver_options": 0,
  "extra_variables": {
    "DXVK_HUD": "fps",
    "PROTON_LOG": "(another value)"
  },
  "other_extra_variables": 1,
  "automatic_backups": true,
  "daily_update_check": true,
  "interface_size": 100,
  "start_maximized": false
}
"#
    );
    assert!(!report.text.to_lowercase().contains("zebra"));
}

/// A name beyond ASCII goes in each escape of it; a line whose letters are broken, which can show
/// it in part, goes whole. A home behind a link goes both ways.
#[test]
fn a_name_beyond_ascii_and_a_home_behind_a_link_never_show() {
    let folder = tempfile::tempdir().expect("a test folder");
    let real = folder.path().join("drive/иванов");
    std::fs::create_dir_all(&real).expect("the real home");
    #[cfg(unix)]
    let home = {
        let link = folder.path().join("иван");
        std::os::unix::fs::symlink(&real, &link).expect("a link");
        link
    };
    #[cfg(not(unix))]
    let home = real.clone();
    let real = std::fs::canonicalize(&real).expect("the real home");
    let real = real.display();
    let person = Person {
        user: "иван".into(),
        host: String::new(),
        home,
        folders: Vec::new(),
    };
    for (line, wanted) in [
        (
            r"/srv/\u0438\u0432\u0430\u043d/Games".to_owned(),
            "/srv/<user>/Games",
        ),
        (
            r"/srv/\xd0\xb8\xd0\xb2\xd0\xb0\xd0\xbd/x".to_owned(),
            "/srv/<user>/x",
        ),
        ("/srv/%D0%98ван/x".to_owned(), "/srv/<user>/x"),
        (format!("{real}/saves"), "~/saves"),
        ("of ИВАНОВ".to_owned(), "of <user>"),
        ("/srv/\u{fffd}ван/x".to_owned(), LEFT_OUT.trim_end()),
    ] {
        for shared in shared(&line, &person) {
            assert_eq!(shared, format!("{wanted}\n"), "{line:?}");
        }
    }
    let wide = "C\0:\0\\\08\u{4}2\u{4}0\u{4}=\u{4}\\\0x\0";
    let [own, _] = shared(wide, &person);
    assert_eq!(own, LEFT_OUT);
}

/// Of larp's files a report takes the keys of the settings table alone, and no other file.
#[test]
fn only_known_lines_of_larps_files_are_shared() {
    let build = [
        (
            "settings.ini",
            "[picture]\ngamma = 20 ; mine\nresolution = /home/zebra\nhost = zebra\nplayer = x\n",
        ),
        ("menu_style.ini", "gamma = 20\n"),
        ("accounts.ini", "gamma = 20\n"),
    ]
    .map(|(name, contents)| (name.to_owned(), contents.to_owned()));
    let source = RunSource {
        run: &recorded(0, 60, None),
        log: None,
        recent: &[],
        settings: &Settings::default(),
        build_settings: &build,
        pc: &facts(),
    };
    let files = run_report(&source, &zebra(), &[]).files;
    let files: Vec<(&str, &str)> = files
        .iter()
        .filter(|(name, _)| name.starts_with("build-settings/"))
        .map(|(name, contents)| (&**name, &**contents))
        .collect();
    assert_eq!(
        files,
        [
            (
                "build-settings/settings.ini",
                "gamma = 20\nresolution = (another value)\n(2 other lines left out)\n"
            ),
            ("build-settings/menu_style.ini", "(1 other line left out)\n"),
        ]
    );
}
