//! The report a person copies after a game.

use std::env;
#[cfg(target_os = "linux")]
use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use sixstar::engine::watch::{About, Card, Ended, Person, Watch, without_sources};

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
