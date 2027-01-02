//! What a signed list may say.

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime};

use serde_json::{Map, Value, json};
use sixstar::engine::list::{
    Build, CardMaker, Choice, Component, Crash, Date, Engine, Fault, File, Fix, Kind, Larp,
    Launcher, LauncherFile, Measurement, Mod, ModFile, Preset, Recompile, Refused, Remedy, Setting,
    Size, Soon, Source, System, When, is_host_base, is_local_host, is_repository_link,
};

use crate::bench::{Bench, build, curated, file, fix, kept, larp, list, preset};

#[test]
fn every_field_comes_back_as_written() {
    let mut full = list(11);
    full["presets"][0] = json!({
        "id": "high",
        "name": "High",
        "line": "1440p. Made for 12 GB cards.",
        "memory_from": 9000,
        "ram_from": 16384,
        "cores_from": 8,
        "settings": [
            {
                "name": "LARP_RESOLUTION", "value": "2560x1440", "source": "measured",
                "when": {
                    "maker": "nvidia", "families": ["rtx-40", "rtx-50"], "memory_from": 12000,
                    "display_from": { "width": 2560, "height": 1440 },
                },
            },
            { "name": "LARP_RESOLUTION", "value": "1920x1080", "source": "larp" },
        ],
        "measured": [{
            "frames": 47.5, "lowest": 31, "video_memory": 14600, "ram": 20100,
            "processor_load": 38.5, "machine": "RX 7900 XTX, Ryzen 9 7900X",
            "card": "AMD Radeon RX 7900 XTX", "run": "night-1",
        }],
    });
    full["fixes"] = json!([
        {
            "id": "heap",
            "crash": {
                "exit_codes": [-2_005_270_523, 3], "log": ["shader heap: 512 MiB", "removed"],
                "log_without": ["from the driver profile"], "system": "windows",
                "maker": "nvidia", "card": "RTX 40", "memory_most": 10240,
                "larp": ["v1.3.0", "v1.2.4"],
            },
            "cause": "The driver gives larp too little room for shaders.",
            "step": "Raise the shader heap in the driver's settings.",
        },
        fix("second"),
    ]);
    full["umu"]["files"] = json!([file("umu.tar", "tar"), file("umu.tar.xz", "tar.xz")]);
    let read = Bench::read(&full);

    let file = |name: &str, kind| {
        let mut sha256 = [0; 32];
        for (index, byte) in sha256.iter_mut().enumerate() {
            let step = u8::try_from(index % 16).unwrap() * 0x11;
            *byte = if index < 16 { step } else { 0xff - step };
        }
        File {
            addresses: vec![
                format!("https://one.example/{name}"),
                format!("https://two.example/{name}?raw=1"),
            ],
            size: 1234,
            sha256,
            kind,
        }
    };
    let component = |version: &str, files| Component {
        version: version.to_owned(),
        files,
    };
    let (year, month) = (2026, 12);
    assert_eq!((read.serial, read.left_out), (11, vec![]));
    assert_eq!(
        (read.date, read.stale_after),
        (
            Date {
                year,
                month,
                day: 11
            },
            Date {
                year: 2027,
                month: 3,
                day: 11
            },
        )
    );
    assert_eq!(
        read.launcher,
        Some(Launcher {
            version: "0.2.0".to_owned(),
            news: "Plays sooner.".to_owned(),
            files: vec![LauncherFile {
                system: System::Linux,
                file: file("sixstar.AppImage", Kind::Plain),
            }],
        })
    );
    assert_eq!(
        read.larp,
        [Larp {
            system: System::Linux,
            maker: CardMaker::Amd,
            version: "v1.3.1-linux-rc.4".to_owned(),
            file: file("larp.zip", Kind::Zip),
            shaders_compile_again: Recompile::Partial,
            test_build: true,
        }]
    );
    let proton = component("GE-Proton11-17", vec![file("proton.tar.gz", Kind::TarGz)]);
    let umu = component(
        "1.4.4",
        vec![file("umu.tar", Kind::Tar), file("umu.tar.xz", Kind::TarXz)],
    );
    let sdl3 = component("3.4.0", vec![file("sdl3.zip", Kind::Zip)]);
    let libraries = vec![file("one.dll", Kind::Plain), file("two.dll", Kind::TarZst)];
    assert_eq!(read.proton, proton);
    assert_eq!(read.umu, umu);
    assert_eq!(read.sdl3, sdl3);
    assert_eq!(read.d3dcompiler, component("47", libraries));
    let resolution = |value| Setting::new("LARP_RESOLUTION", value).unwrap();
    assert_eq!(
        read.presets,
        [Preset {
            id: "high".to_owned(),
            name: "High".to_owned(),
            line: "1440p. Made for 12 GB cards.".to_owned(),
            memory_from: 9000,
            memory_to: None,
            ram_from: 16_384,
            cores_from: 8,
            needs: Vec::new(),
            settings: vec![
                Choice {
                    setting: resolution("2560x1440"),
                    source: Source::Measured,
                    when: When {
                        maker: Some(CardMaker::Nvidia),
                        families: vec!["rtx-40".to_owned(), "rtx-50".to_owned()],
                        memory_from: Some(12_000),
                        display_from: Some(Size {
                            width: 2560,
                            height: 1440
                        }),
                    },
                },
                Choice {
                    setting: resolution("1920x1080"),
                    source: Source::Larp,
                    when: When::default(),
                },
            ],
            measured: vec![Measurement {
                frames: 47.5,
                lowest: 31.0,
                video_memory: 14_600,
                ram: 20_100,
                processor_load: 38.5,
                machine: "RX 7900 XTX, Ryzen 9 7900X".to_owned(),
                card: "AMD Radeon RX 7900 XTX".to_owned(),
                run: "night-1".to_owned(),
            }],
        }]
    );
    let nothing = Crash {
        exit_codes: vec![],
        log: vec![],
        log_without: vec![],
        system: None,
        maker: None,
        card: None,
        memory_most: None,
        larp: vec![],
    };
    assert_eq!(
        read.fixes,
        [
            Fix {
                id: "heap".to_owned(),
                crash: Crash {
                    exit_codes: vec![-2_005_270_523, 3],
                    log: vec!["shader heap: 512 MiB".to_owned(), "removed".to_owned()],
                    log_without: vec!["from the driver profile".to_owned()],
                    system: Some(System::Windows),
                    maker: Some(CardMaker::Nvidia),
                    card: Some("RTX 40".to_owned()),
                    memory_most: Some(10_240),
                    larp: vec!["v1.3.0".to_owned(), "v1.2.4".to_owned()],
                },
                cause: "The driver gives larp too little room for shaders.".to_owned(),
                remedy: Remedy::Step("Raise the shader heap in the driver's settings.".to_owned()),
            },
            Fix {
                id: "second".to_owned(),
                crash: Crash {
                    exit_codes: vec![-2_005_270_523],
                    ..nothing
                },
                cause: "The graphics driver gave up.".to_owned(),
                remedy: Remedy::Setting(Setting::new("LARP_FRAME_GENERATION", "off").unwrap()),
            },
        ]
    );
}

#[test]
fn hosts_come_back_in_order_and_a_list_without_them_stays_accepted() {
    let plain = Bench::read(&list(11));
    assert_eq!(plain.hosts, Vec::<String>::new());

    let mut with_hosts = list(11);
    with_hosts["hosts"] = json!([
        "https://one.example/list/",
        "https://two.example/list/path/"
    ]);
    let read = Bench::read(&with_hosts);
    assert_eq!(
        read.hosts,
        vec![
            "https://one.example/list/".to_owned(),
            "https://two.example/list/path/".to_owned()
        ]
    );
}

#[test]
fn a_host_that_is_not_an_https_base_refuses_the_list_with_its_reason() {
    for bad in [
        "http://one.example/list/",
        "https://one.example/list",
        "https://user@one.example/list/",
        "https://one.example:8443/list/",
        "https://one.example/list/?x=/",
    ] {
        let mut value = list(11);
        value["hosts"] = json!(["https://one.example/list/", bad]);
        let refused = Bench::refuse(&value);
        assert_eq!(
            refused,
            format!(
                "the hosts entry of the list cannot be used: the list host \"{bad}\" is not a plain https address ending in / or a Tangled or GitFlic list address"
            )
        );
    }
}

/// Tangled's and GitFlic's query shapes are the only query addresses a list host may have, and
/// their host, path, parameter names and order are fixed.
#[test]
fn the_two_query_shapes_are_list_hosts_and_every_near_miss_is_refused() {
    let tangled = "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&ref=list&path=";
    let gitflic = "https://gitflic.ru/project/uwuclxdy/sixstar-list/blob/raw?file=";
    for good in [
        tangled,
        gitflic,
        "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A000000000000000000000000&ref=release/v1&path=",
        "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5XV2VONE2LB35C4Z3I5GOI36&ref=list&path=",
    ] {
        assert!(is_host_base(good), "{good}");
    }
    for bad in [
        // another host, user or spelling
        "https://gitflic.ru.example/project/uwuclxdy/sixstar-list/blob/raw?file=",
        "https://user@gitflic.ru/project/uwuclxdy/sixstar-list/blob/raw?file=",
        "https://GitFlic.ru/project/uwuclxdy/sixstar-list/blob/raw?file=",
        "https://gitflic.ru:443/project/uwuclxdy/sixstar-list/blob/raw?file=",
        "http://gitflic.ru/project/uwuclxdy/sixstar-list/blob/raw?file=",
        "https://api.tangled.org.example/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&ref=list&path=",
        "https://user@api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&ref=list&path=",
        "https://API.TANGLED.ORG/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&ref=list&path=",
        // another path
        "https://gitflic.ru/projects/uwuclxdy/sixstar-list/blob/raw?file=",
        "https://gitflic.ru/project/uwuclxdy/sixstar-list/blob/raw/other?file=",
        "https://gitflic.ru/project/uwuclxdy/sixstar-list/raw?file=",
        "https://api.tangled.org/xrpc/org.tangled.other.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&ref=list&path=",
        // another parameter name or order
        "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?ref=list&repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&path=",
        "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&path=&ref=list",
        "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&ref=list&paths=",
        "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&ref=list&path=x&path=",
        "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&ref=a&ref=list&path=",
        "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&ref=&path=",
        "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&ref=..&path=",
        "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&ref=list&path=sixstar.json",
        "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi3&ref=list&path=",
        "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi366&ref=list&path=",
        "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi-6&ref=list&path=",
        "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi%2F&ref=list&path=",
        // GitFlic's owner, project and file parameter
        "https://gitflic.ru/project/uwu%2Fclxdy/sixstar-list/blob/raw?file=",
        "https://gitflic.ru/project/uwuclxdy/sixstar%2Dlist/blob/raw?file=",
        "https://gitflic.ru/project/uwuclxdy/sixstar-list/blob/raw?files=",
        "https://gitflic.ru/project/uwuclxdy/sixstar-list/blob/raw?file=sixstar.json&file=",
        "https://gitflic.ru/project/uwuclxdy/sixstar-list/blob/raw?file=#",
        "https://gitflic.ru/project/uwuclxdy/sixstar-list/blob/raw?file=sixstar.json",
        "https://gitflic.ru/project/uwuclxdy/sixstar-list/blob/raw?file=a&file=",
        "https://gitflic.ru/project//sixstar-list/blob/raw?file=",
        "https://gitflic.ru/project/uwuclxdy//blob/raw?file=",
        // any other address with a query
        "https://one.example/?file=",
        "https://one.example/list/?path=file=",
    ] {
        assert!(!is_host_base(bad), "{bad}");
    }

    let mut with_shapes = list(11);
    with_shapes["hosts"] = json!([tangled, gitflic]);
    assert_eq!(
        Bench::read(&with_shapes).hosts,
        vec![tangled.to_owned(), gitflic.to_owned()]
    );
    let swapped = tangled.replace("&ref=list&path=", "&path=&ref=list");
    let mut refused = list(11);
    refused["hosts"] = json!([swapped]);
    assert_eq!(
        Bench::refuse(&refused),
        format!(
            "the hosts entry of the list cannot be used: the list host \"{swapped}\" is not a plain https address ending in / or a Tangled or GitFlic list address"
        )
    );
}

#[test]
fn a_loopback_http_host_is_refused_in_the_shipped_build() {
    for host in [
        "http://127.0.0.1:1/",
        "http://127.0.0.1:8080/",
        "http://127.0.0.1:65535/",
    ] {
        assert!(!is_host_base(host), "{host}");
        let mut value = list(11);
        value["hosts"] = json!(["https://one.example/list/", host]);
        let mut bench = Bench::new();
        match bench.accept(&value) {
            Err(Refused::Broken { part, why }) => {
                assert_eq!(part, "hosts", "{host}");
                assert_eq!(why, Fault::Host(host.to_owned()), "{host}");
            }
            other => panic!("expected the host to be refused: {other:?}"),
        }
        assert_eq!(bench.lists.current().serial, 10, "{host}");
        assert!(!kept(&bench.folder).exists(), "{host}");
    }
}

/// A host that names this computer or a private network, in every spelling IPv4 and IPv6
/// allow, is refused as a repository link; public hosts stay taken.
#[test]
fn a_local_or_private_host_is_refused_in_every_spelling() {
    for local in [
        "localhost",
        "LOCALHOST",
        "localhost.",
        "localhost.localdomain",
        "ip6-localhost",
        "ip6-loopback",
        "foo.localhost",
        "local",
        "this-pc.local",
        "127.0.0.1",
        "127.1",
        "127.0.1",
        "127.255.255.254",
        "2130706433",
        "0x7f000001",
        "0X7F000001",
        "0177.0.0.1",
        "017700000001",
        "100.64.0.0",
        "100.64.0.1",
        "100.100.100.100",
        "100.127.255.255",
        "10.0.0.1",
        "172.16.0.1",
        "172.31.255.255",
        "192.168.0.1",
        "169.254.0.1",
        "169.254.169.254",
        "0.0.0.0",
        "0",
        "0.0.0.1",
        "255.255.255.255",
        "::1",
        "[::1]",
        "0:0:0:0:0:0:0:1",
        "::",
        "[::]",
        "fe80::1",
        "[fe80::1]",
        "fe80::1%eth0",
        "febf::1",
        "fc00::1",
        "fd12:3456::1",
        "[fd00::1]",
        "fec0::1",
        "::ffff:127.0.0.1",
        "::ffff:7f00:1",
        "::ffff:192.168.1.1",
        "::ffff:0:0",
        "::127.0.0.1",
        "64:ff9b::127.0.0.1",
    ] {
        assert!(is_local_host(local), "{local}");
    }
    for public in [
        "forge.example",
        "github.com",
        "raw.githubusercontent.com",
        "localhost.example",
        "mylocal.example",
        "127.0.0.1.example",
        "0.example",
        "8.8.8.8",
        "1.1.1.1",
        "100.63.255.255",
        "100.128.0.0",
        "172.15.255.255",
        "172.32.0.1",
        "192.169.0.1",
        "198.18.0.1",
        "198.19.255.255",
        "2001:4860:4860::8888",
        "::ffff:8.8.8.8",
    ] {
        assert!(!is_local_host(public), "{public}");
    }
    for local in [
        "https://localhost/maker/larp",
        "https://127.0.0.1/maker/larp",
        "https://127.1/maker/larp",
        "https://2130706433/maker/larp",
        "https://0x7f000001/maker/larp",
        "https://10.0.0.5/maker/larp",
        "https://100.64.0.1/maker/larp",
        "https://100.127.255.255/maker/larp",
        "https://172.16.0.1/maker/larp",
        "https://192.168.1.1/maker/larp",
        "https://169.254.169.254/maker/larp",
        "https://0.0.0.0/maker/larp",
        "https://[::1]/maker/larp",
        "https://foo.localhost/maker/larp",
        "https://my-pc.local/maker/larp",
    ] {
        assert!(!is_repository_link(local), "{local}");
    }
    for public in [
        "https://forge.example/maker/larp",
        "https://github.com/maker/larp",
        "https://forge.example/maker/larp.git",
        "https://forge.example/maker/larp/",
        "https://198.18.0.1/maker/larp",
    ] {
        assert!(is_repository_link(public), "{public}");
    }
}

#[test]
fn stale_list_stays_in_use_whatever_the_clock_says() {
    let list = Bench::read(&list(11));
    let at = |seconds| SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
    // `date -u -d '2027-03-11 23:59:59' +%s` and one second later.
    for (now, stale) in [
        (
            SystemTime::UNIX_EPOCH - Duration::from_hours(24 * 365),
            false,
        ),
        (at(0), false),
        (at(1_804_809_599), false),
        (at(1_804_809_600), true),
        (at(250_000_000_000), true),
    ] {
        assert_eq!(list.is_stale(now), stale, "{now:?}");
        assert_eq!(list.serial, 11);
    }
}

#[test]
fn days_follow_the_calendar() {
    // The last second of the day before, then of the day itself, from `date -u`.
    for (day, over) in [
        ("2026-12-31", 1_798_761_600),
        ("2028-02-28", 1_835_395_200),
        ("2028-02-29", 1_835_481_600),
        ("2100-02-28", 4_107_542_400),
        ("1970-01-01", 86_400),
    ] {
        let mut dated = list(11);
        dated["stale_after"] = day.into();
        let read = Bench::read(&dated);
        let at = |seconds| SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
        assert!(!read.is_stale(at(over - 1)), "{day}");
        assert!(read.is_stale(at(over)), "{day}");
    }
    for day in [
        "2026-13-01",
        "2026-00-10",
        "2026-02-29",
        "2100-02-29",
        "2026-04-31",
        "2026-01-00",
        "1969-12-31",
        "2026-1-1",
        "2026-12-11T00:00",
        "+026-12-11",
        "2026/12/11",
        "",
    ] {
        let mut dated = list(11);
        dated["date"] = day.into();
        let refused = Bench::refuse(&dated);
        let reason = format!("\"{day}\" is not a day like 2026-12-31");
        assert!(refused.contains(&reason), "{refused}");
    }
}

#[test]
fn list_without_a_field_is_refused_whole() {
    for field in [
        "format",
        "serial",
        "date",
        "stale_after",
        "next_key",
        "launcher",
        "larp",
        "proton",
        "umu",
        "sdl3",
        "d3dcompiler",
        "presets",
        "fixes",
    ] {
        let mut short = list(11);
        short.as_object_mut().unwrap().remove(field);
        let refused = Bench::refuse(&short);
        let reason = format!("the list cannot be read: missing field `{field}`");
        assert!(refused.starts_with(&reason), "{refused}");
    }
}

#[test]
fn newer_format_asks_for_a_newer_launcher() {
    let newer = json!({ "format": 2, "everything": ["is", "different"] });
    assert_eq!(
        Bench::refuse(&newer),
        "the list has format 2: a newer launcher is needed to read it"
    );
    let mut never = list(11);
    never["format"] = 0.into();
    assert_eq!(
        Bench::refuse(&never),
        "the list cannot be read: there is no format 0"
    );
}

#[test]
fn fields_of_a_newer_list_are_in_nobodys_way() {
    let plain = Bench::read(&list(11));
    let mut newer = list(11);
    add_unknown_fields(&mut newer);
    assert_eq!(Bench::read(&newer), plain);
}

fn add_unknown_fields(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            add_unknown_fields_beside(fields);
            fields.insert("zz_new".to_owned(), json!({ "deep": [null, { "er": 1 }] }));
        }
        Value::Array(entries) => entries.iter_mut().for_each(add_unknown_fields),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

/// Into every field of `fields` but the conditions; the fields of a preset or a fix themselves are
/// their conditions too and get none, and so does a preset's measurement.
fn add_unknown_fields_beside(fields: &mut Map<String, Value>) {
    for (name, field) in fields.iter_mut() {
        match (name.as_str(), field) {
            ("crash" | "when" | "measured", _) => {}
            ("presets" | "fixes", Value::Array(entries)) => {
                for entry in entries {
                    add_unknown_fields_beside(entry.as_object_mut().unwrap());
                }
            }
            (_, field) => add_unknown_fields(field),
        }
    }
}

/// Read without it, the entry would count on computers and for crashes it is not for.
#[test]
fn condition_this_launcher_does_not_know_costs_its_entry_alone() {
    let preset = preset("other");
    let fix = fix("other");
    for (sort, entry, path, value, field) in [
        (
            "presets",
            &preset,
            "/settings/0/when",
            json!({ "zz_new": 1 }),
            "zz_new",
        ),
        (
            "presets",
            &preset,
            "/settings/0/when",
            json!({ "display_from": { "width": 1, "height": 1, "zz_new": 1 } }),
            "zz_new",
        ),
        ("fixes", &fix, "/crash/zz_new", json!(1), "zz_new"),
        ("presets", &preset, "/zz_new", json!(1), "zz_new"),
        ("fixes", &fix, "/when", json!({ "maker": "nvidia" }), "when"),
    ] {
        let reason = left_out(sort, entry, path, value.clone()).unwrap_or_default();
        let start =
            format!("it does not have the form this launcher reads: unknown field `{field}`");
        assert!(
            reason.starts_with(&start),
            "{sort} {path} {value}: {reason:?}"
        );
    }
}

#[test]
fn huge_and_deep_lists_end_in_a_reason() {
    let mut huge = list(11);
    huge["padding"] = "x".repeat(5_000_000).into();
    assert_eq!(
        Bench::refuse(&huge),
        "the list is larger than 4194304 bytes"
    );

    let deep = format!("{}{}", "[".repeat(200_000), "]".repeat(200_000));
    let place = |text: &str, deep: &str| {
        let mut bench = Bench::new();
        let text = text.replace("\"HERE\"", deep);
        let signature = bench.key.sign(text.as_bytes());
        let outcome = bench.lists.accept(text.as_bytes(), &signature);
        outcome.map(|_| bench.lists.current().clone())
    };
    let refused = place("\"HERE\"", &deep).unwrap_err();
    assert!(matches!(refused, Refused::Unreadable { .. }), "{refused}");
    let mut unknown = list(11);
    unknown["unknown"] = "HERE".into();
    assert_eq!(
        place(&unknown.to_string(), &deep).unwrap().serial,
        11,
        "an unknown field"
    );
    for sort in ["presets", "fixes", "larp"] {
        let mut entry = list(11);
        entry[sort].as_array_mut().unwrap().push("HERE".into());
        let read = place(&entry.to_string(), &deep).unwrap();
        assert_eq!(read.left_out.len(), 1, "{sort}");
        assert_eq!(
            (read.left_out[0].place, &read.left_out[0].id),
            (Some(2), &None)
        );
    }
}

#[test]
fn crowd_of_entries_is_refused_whole() {
    for (sort, part) in [("presets", "preset"), ("fixes", "fix"), ("larp", "larp")] {
        let mut crowd = list(11);
        crowd[sort] = vec![0; 257].into();
        assert_eq!(
            Bench::refuse(&crowd),
            format!(
                "the {part} entry of the list cannot be used: it has 257 entries, more than 256"
            )
        );
    }
    let mut full = list(11);
    full["presets"] = (0..256).map(|n| preset(&format!("p{n}"))).collect();
    assert_eq!(Bench::read(&full).presets.len(), 256);
}

/// Puts `value` at `path` of a preset or fix and returns why the entry is left out.
fn left_out(sort: &str, entry: &Value, path: &str, value: Value) -> Option<String> {
    let mut changed = list(11);
    let mut entry = entry.clone();
    match entry.pointer_mut(path) {
        Some(place) => *place = value,
        None => {
            let (parent, field) = path.rsplit_once('/').unwrap();
            entry.pointer_mut(parent).unwrap()[field] = value;
        }
    }
    changed[sort].as_array_mut().unwrap().insert(0, entry);
    let read = Bench::read(&changed);
    assert!(read.left_out.len() < 2, "{:?}", read.left_out);
    assert_eq!(read.presets[read.presets.len() - 1].id, "balanced");
    assert_eq!(read.fixes[read.fixes.len() - 1].id, "frame-generation");
    read.left_out.first().map(|entry| entry.why.to_string())
}

#[test]
fn text_that_cannot_be_shown_costs_its_entry_alone() {
    let long = "x".repeat(10_000);
    let preset = preset("other");
    let fix = fix("other");
    let bidi = format!("safe{}", char::from_u32(0x202e).unwrap());
    for (sort, entry, path, field, limit) in [
        ("presets", &preset, "/name", "name", 64),
        ("presets", &preset, "/line", "line under the name", 300),
        ("fixes", &fix, "/cause", "cause", 300),
        ("fixes", &fix, "/crash/card", "card's name", 64),
    ] {
        let cases = [
            (
                long.clone(),
                format!("the {field} has 10000 characters, more than {limit}"),
            ),
            (
                "x".repeat(limit + 1),
                format!(
                    "the {field} has {} characters, more than {limit}",
                    limit + 1
                ),
            ),
            (
                "one\u{7}".to_owned(),
                format!("the {field} has a character that cannot be shown"),
            ),
            (
                "one\ntwo".to_owned(),
                format!("the {field} has a character that cannot be shown"),
            ),
            (
                bidi.clone(),
                format!("the {field} has a character that cannot be shown"),
            ),
            (String::new(), format!("the {field} is empty")),
            ("  ".to_owned(), format!("the {field} is empty")),
        ];
        for (text, reason) in cases {
            assert_eq!(left_out(sort, entry, path, text.into()), Some(reason));
        }
        let longest = "x".repeat(limit);
        assert_eq!(left_out(sort, entry, path, longest.into()), None, "{field}");
    }
    for hidden in [
        0x061c, 0x200b, 0x200f, 0x2028, 0x202e, 0x2060, 0x206f, 0xfeff,
    ] {
        let name = format!("safe{}", char::from_u32(hidden).unwrap());
        assert_eq!(
            left_out("presets", &preset, "/name", name.into()).as_deref(),
            Some("the name has a character that cannot be shown"),
            "{hidden:x}"
        );
    }
    for shown in [0x061b, 0x200a, 0x2030, 0x205f, 0x2070, 0xfefe] {
        let name = format!("safe{}", char::from_u32(shown).unwrap());
        assert_eq!(
            left_out("presets", &preset, "/name", name.into()),
            None,
            "{shown:x}"
        );
    }
    let reason = "the piece of the log has 10000 characters, more than 300";
    for path in ["/crash/log", "/crash/log_without"] {
        let pieces = json!(["fine", long.clone()]);
        assert_eq!(
            left_out("fixes", &fix, path, pieces).as_deref(),
            Some(reason)
        );
        let pieces = json!([""]);
        assert_eq!(
            left_out("fixes", &fix, path, pieces).as_deref(),
            Some("the piece of the log is empty")
        );
    }
}

#[test]
fn foreign_text_in_a_reason_is_short_and_can_be_shown() {
    let unknown = format!("{}\u{1b}[31m{}", "x".repeat(10), "y".repeat(10_000));
    let setting = json!({ "name": unknown, "value": "1", "source": "larp" });
    let reason = left_out("presets", &preset("other"), "/settings/0", setting).unwrap();
    let start = "this launcher does not know the setting \"xxxxxxxxxx";
    assert!(reason.starts_with(start), "{reason}");
    assert!(reason.len() < 200 && !reason.contains('\u{1b}'), "{reason}");

    let system = json!(unknown);
    let reason = left_out("fixes", &fix("other"), "/crash/system", system).unwrap();
    assert!(reason.len() < 200 && !reason.contains('\u{1b}'), "{reason}");
}

#[test]
fn entry_that_makes_no_sense_costs_itself_alone() {
    let preset = preset("other");
    let fix = fix("other");
    let word = |field, text| format!("the {field} \"{text}\" is not a plain word");
    let impossible = "the measurement on \"a PC\" cannot be true";
    let measured = |field: &str, value: Value| {
        let mut run = json!({
            "frames": 60, "lowest": 40, "video_memory": 1, "ram": 1, "processor_load": 100,
            "machine": "a PC", "card": "a card", "run": "a run",
        });
        run[field] = value;
        json!([run])
    };
    let step = "Install it again.";
    let both = json!({ "name": "LARP_REFLEX", "value": "on" });
    for (sort, entry, path, value, reason) in [
        (
            "presets",
            &preset,
            "/id",
            json!("../up"),
            word("id", "../up"),
        ),
        ("presets", &preset, "/id", json!(""), word("id", "")),
        ("presets", &preset, "/id", json!("a b"), word("id", "a b")),
        (
            "presets",
            &preset,
            "/memory_from",
            json!(9000),
            "it is for no amount of video memory".to_owned(),
        ),
        (
            "presets",
            &preset,
            "/ram_from",
            json!(0),
            "it needs no RAM".to_owned(),
        ),
        (
            "presets",
            &preset,
            "/cores_from",
            json!(0),
            "it needs no processor cores".to_owned(),
        ),
        (
            "presets",
            &preset,
            "/settings/0/when",
            json!({ "families": ["a/b"] }),
            word("card's family", "a/b"),
        ),
        (
            "presets",
            &preset,
            "/measured",
            measured("frames", json!(0)),
            impossible.to_owned(),
        ),
        (
            "presets",
            &preset,
            "/measured",
            measured("lowest", json!(61)),
            impossible.to_owned(),
        ),
        (
            "presets",
            &preset,
            "/measured",
            measured("lowest", json!(-1)),
            impossible.to_owned(),
        ),
        (
            "presets",
            &preset,
            "/measured",
            measured("processor_load", json!(100.5)),
            impossible.to_owned(),
        ),
        (
            "presets",
            &preset,
            "/measured",
            measured("processor_load", json!(-0.5)),
            impossible.to_owned(),
        ),
        (
            "presets",
            &preset,
            "/measured",
            measured("machine", json!("")),
            "the machine is empty".to_owned(),
        ),
        (
            "presets",
            &preset,
            "/measured",
            measured("machine", json!("  ")),
            "the machine is empty".to_owned(),
        ),
        (
            "presets",
            &preset,
            "/measured",
            measured("card", json!("")),
            "the card is empty".to_owned(),
        ),
        (
            "presets",
            &preset,
            "/measured",
            measured("card", json!("  ")),
            "the card is empty".to_owned(),
        ),
        (
            "presets",
            &preset,
            "/measured",
            measured("run", json!("")),
            "the run is empty".to_owned(),
        ),
        (
            "presets",
            &preset,
            "/measured",
            measured("run", json!("  ")),
            "the run is empty".to_owned(),
        ),
        (
            "fixes",
            &fix,
            "/crash",
            json!({ "log_without": ["fine"], "system": "linux" }),
            "it names neither an exit code nor a piece of the log".to_owned(),
        ),
        (
            "fixes",
            &fix,
            "/crash/memory_most",
            json!(0),
            "it is for no amount of video memory".to_owned(),
        ),
        (
            "fixes",
            &fix,
            "/crash/larp",
            json!(["v1", "/tmp"]),
            word("version", "/tmp"),
        ),
        (
            "fixes",
            &fix,
            "/setting",
            json!(null),
            "it names neither a setting nor a step".to_owned(),
        ),
        (
            "fixes",
            &fix,
            "/step",
            json!(step),
            "it names both a setting and a step".to_owned(),
        ),
    ] {
        assert_eq!(
            left_out(sort, entry, path, value.clone()),
            Some(reason),
            "{path} {value}"
        );
    }
    assert_eq!(
        left_out("presets", &preset, "/measured", measured("ram", json!(2))),
        None,
        "the control"
    );
    for (field, value) in [
        ("lowest", json!(0)),
        ("lowest", json!(60)),
        ("processor_load", json!(0)),
        ("processor_load", json!(100)),
    ] {
        assert_eq!(
            left_out(
                "presets",
                &preset,
                "/measured",
                measured(field, value.clone())
            ),
            None,
            "the control at the edge: {field} {value}"
        );
    }
    for field in ["card", "machine", "run"] {
        let longest = "x".repeat(64);
        assert_eq!(
            left_out(
                "presets",
                &preset,
                "/measured",
                measured(field, longest.clone().into())
            ),
            None,
            "the longest {field}"
        );
        assert_eq!(
            left_out(
                "presets",
                &preset,
                "/measured",
                measured(field, format!("{longest}x").into())
            ),
            Some(format!("the {field} has 65 characters, more than 64")),
            "too long {field}"
        );
        assert_eq!(
            left_out(
                "presets",
                &preset,
                "/measured",
                measured(field, "one\u{7}".into())
            ),
            Some(format!("the {field} has a character that cannot be shown")),
            "hidden {field}"
        );
    }

    let mut only_step = fix.clone();
    only_step.as_object_mut().unwrap().remove("setting");
    for (step, reason) in [
        (json!(step), None),
        (json!(""), Some("the step is empty".to_owned())),
        (
            json!("x".repeat(301)),
            Some("the step has 301 characters, more than 300".to_owned()),
        ),
    ] {
        assert_eq!(left_out("fixes", &only_step, "/step", step), reason);
    }
    only_step["setting"] = both;
    assert_eq!(left_out("fixes", &only_step, "/id", json!("ok")), None);

    for path in ["/crash/system", "/crash/maker"] {
        let reason = left_out("fixes", &fix, path, json!("beos")).unwrap();
        let start = "it does not have the form this launcher reads: unknown variant `beos`";
        assert!(reason.starts_with(start), "{reason}");
    }
}

#[test]
fn second_entry_for_the_same_is_left_out() {
    let mut twice = list(11);
    let mut second = preset("balanced");
    second["name"] = "Other".into();
    twice["presets"].as_array_mut().unwrap().push(second);
    let mut second = fix("frame-generation");
    second["cause"] = "Other.".into();
    twice["fixes"].as_array_mut().unwrap().push(second);
    let mut second = larp("linux", "amd");
    second["version"] = "other".into();
    twice["larp"] = json!([
        larp("linux", "amd"),
        larp("linux", "nvidia"),
        larp("windows", "amd"),
        second,
    ]);
    twice["launcher"]["files"] = json!([
        { "system": "linux", "file": file("one", "plain") },
        { "system": "linux", "file": file("two", "plain") },
    ]);
    let read = Bench::read(&twice);
    let left_out: Vec<_> = read.left_out.iter().map(ToString::to_string).collect();
    assert_eq!(
        left_out,
        [
            "larp 4 is left out: an entry before it is for the same",
            "launcher file 2 is left out: an entry before it is for the same",
            "preset 2 (balanced) is left out: an entry before it is for the same",
            "fix 2 (frame-generation) is left out: an entry before it is for the same",
        ]
    );
    assert_eq!(read.presets[0].name, "Balanced");
    assert_eq!(read.fixes[0].cause, "The graphics driver gave up.");
    let larps: Vec<_> = read
        .larp
        .iter()
        .map(|larp| (larp.system, larp.maker))
        .collect();
    assert_eq!(
        larps,
        [
            (System::Linux, CardMaker::Amd),
            (System::Linux, CardMaker::Nvidia),
            (System::Windows, CardMaker::Amd),
        ]
    );
    assert_eq!(read.larp[0].version, "v1.3.1-linux-rc.4");
}

/// Every way to spoil a file, with the reason it gets.
fn spoiled_files() -> Vec<(&'static str, Value, String)> {
    let address = |text: &str| {
        let reason = format!("the address \"{text}\" is not a plain https address");
        ("addresses", json!(["https://one.example/a", text]), reason)
    };
    let size = |size: u64| {
        let reason = format!("a file of {size} bytes is not between 1 byte and 10 GB");
        ("size", json!(size), reason)
    };
    let sum = |text: String| {
        let reason = format!("\"{text}\" is not a SHA-256");
        ("sha256", json!(text), reason)
    };
    vec![
        address("http://one.example/a"),
        address("HTTPS://one.example/a"),
        address("file:///etc/passwd"),
        address("/etc/passwd"),
        address("https://one.example"),
        address("https:///a"),
        address("https://one.example@evil.example/a"),
        address("https://one.example/a b"),
        address("https://one.example/a\\..\\b"),
        address("https://one.example/a`id`"),
        address("https://-one.example/a"),
        address(""),
        ("addresses", json!([]), "a file has no address".to_owned()),
        size(0),
        size(10_000_000_001),
        size(u64::MAX),
        sum("0".repeat(63)),
        sum("0".repeat(65)),
        sum("+0".repeat(32)),
        sum(format!("{}g", "0".repeat(63))),
        sum(String::new()),
    ]
}

#[test]
fn spoiled_file_costs_its_entry_or_the_list() {
    for (field, value, reason) in spoiled_files() {
        let mut spoiled = list(11);
        spoiled["larp"]
            .as_array_mut()
            .unwrap()
            .push(larp("windows", "nvidia"));
        spoiled["larp"][1]["file"][field] = value.clone();
        spoiled["launcher"]["files"][0]["file"][field] = value.clone();
        let read = Bench::read(&spoiled);
        let left_out: Vec<_> = read.left_out.iter().map(ToString::to_string).collect();
        assert_eq!(
            left_out,
            [
                format!("larp 2 is left out: {reason}"),
                format!("launcher file 1 is left out: {reason}"),
            ]
        );
        assert_eq!(read.larp.len(), 1);
        assert_eq!(read.launcher.unwrap().files, []);

        let mut spoiled = list(11);
        spoiled["proton"]["files"][0][field] = value;
        assert_eq!(
            Bench::refuse(&spoiled),
            format!("the proton entry of the list cannot be used: {reason}")
        );
    }
    let mut edge = list(11);
    edge["umu"]["files"][0]["size"] = 1.into();
    edge["sdl3"]["files"][0]["size"] = 10_000_000_000_u64.into();
    let read = Bench::read(&edge);
    assert_eq!(read.umu.files[0].size, 1);
    assert_eq!(read.sdl3.files[0].size, 10_000_000_000);
}

#[test]
fn version_is_never_a_path() {
    for version in [
        "", ".", "..", "../x", "a/b", "a\\b", ".hidden", "-rf", "a b", "x.",
    ] {
        for part in ["proton", "umu", "sdl3", "d3dcompiler"] {
            let mut spoiled = list(11);
            spoiled[part]["version"] = version.into();
            assert_eq!(
                Bench::refuse(&spoiled),
                format!(
                    "the {part} entry of the list cannot be used: \
                     the version \"{version}\" is not a plain word"
                )
            );
        }
        let mut spoiled = list(11);
        spoiled["launcher"]["version"] = version.into();
        let read = Bench::read(&spoiled);
        assert_eq!(read.launcher, None);
        assert_eq!(
            read.left_out[0].to_string(),
            format!("launcher is left out: the version \"{version}\" is not a plain word")
        );
    }
}

#[test]
fn list_without_what_setup_needs_is_refused() {
    let mut empty = list(11);
    empty["proton"]["files"] = json!([]);
    assert_eq!(
        Bench::refuse(&empty),
        "the proton entry of the list cannot be used: it has no file"
    );
    let mut empty = list(11);
    empty["larp"][0]["system"] = "beos".into();
    assert_eq!(
        Bench::refuse(&empty),
        "the larp entry of the list cannot be used: none of its entries can be used"
    );
}

#[test]
fn preset_needs_and_measured_runs_come_back_as_written() {
    let mut full = list(11);
    full["presets"][0] = json!({
        "id": "high",
        "name": "High",
        "line": "1440p. Made for 12 GB cards.",
        "memory_from": 9000,
        "memory_to": 13500,
        "ram_from": 16384,
        "cores_from": 8,
        "settings": [{ "name": "--console", "value": "series-s", "source": "larp" }],
        "measured": [
            {
                "frames": 47.5, "lowest": 31.25, "video_memory": 14600, "ram": 20100,
                "processor_load": 38.5, "machine": "RX 7900 XTX, Ryzen 9 7900X",
                "card": "AMD Radeon RX 7900 XTX", "run": "very-high-night-1",
            },
            {
                "frames": 60.0, "lowest": 60.0, "video_memory": 1, "ram": 2,
                "processor_load": 0.0, "machine": "PC", "card": "Card", "run": "second",
            },
        ],
    });
    let read = Bench::read(&full);
    assert_eq!(read.left_out, []);
    assert_eq!(read.presets.len(), 1);
    let preset = &read.presets[0];
    assert_eq!((preset.ram_from, preset.cores_from), (16_384, 8));
    assert_eq!(
        preset.measured,
        [
            Measurement {
                frames: 47.5,
                lowest: 31.25,
                video_memory: 14_600,
                ram: 20_100,
                processor_load: 38.5,
                machine: "RX 7900 XTX, Ryzen 9 7900X".to_owned(),
                card: "AMD Radeon RX 7900 XTX".to_owned(),
                run: "very-high-night-1".to_owned(),
            },
            Measurement {
                frames: 60.0,
                lowest: 60.0,
                video_memory: 1,
                ram: 2,
                processor_load: 0.0,
                machine: "PC".to_owned(),
                card: "Card".to_owned(),
                run: "second".to_owned(),
            },
        ]
    );

    let without_run = list(11);
    let read = Bench::read(&without_run);
    assert_eq!(read.left_out, []);
    assert_eq!(read.presets.len(), 1);
    assert_eq!(read.presets[0].measured.len(), 0);
}

#[test]
fn impossible_need_or_measurement_leaves_its_preset_out_alone() {
    let with_needs = |change: fn(&mut Value)| {
        let mut bad = preset("other");
        change(&mut bad);
        let mut changed = list(11);
        changed["presets"].as_array_mut().unwrap().insert(0, bad);
        Bench::read(&changed)
    };
    for (change, reason) in [
        (
            (|bad: &mut Value| bad["ram_from"] = json!(0)) as fn(&mut Value),
            "it needs no RAM".to_owned(),
        ),
        (
            |bad| bad["cores_from"] = json!(0),
            "it needs no processor cores".to_owned(),
        ),
        (
            |bad| {
                bad.as_object_mut().unwrap().remove("ram_from");
            },
            "it does not have the form this launcher reads: missing field `ram_from`".to_owned(),
        ),
        (
            |bad| {
                bad.as_object_mut().unwrap().remove("cores_from");
            },
            "it does not have the form this launcher reads: missing field `cores_from`".to_owned(),
        ),
        (
            |bad| bad["zz_new"] = json!(1),
            "it does not have the form this launcher reads: unknown field `zz_new`".to_owned(),
        ),
        (
            |bad| {
                bad["measured"] = json!([{
                    "frames": 60, "lowest": 40, "video_memory": 1, "ram": 1, "processor_load": 100,
                    "machine": "a PC", "card": "a card", "run": "a run", "zz_new": 1,
                }]);
            },
            "it does not have the form this launcher reads: unknown field `zz_new`".to_owned(),
        ),
    ] {
        let read = with_needs(change);
        assert_eq!(read.left_out.len(), 1, "{reason}");
        let left = &read.left_out[0];
        assert_eq!(
            (left.part, left.place, left.id.as_deref()),
            ("preset", Some(1), Some("other"))
        );
        let text = left.to_string();
        assert!(
            text.starts_with(&format!("preset 1 (other) is left out: {reason}")),
            "{text}"
        );
        assert_eq!(read.presets.len(), 1);
        assert_eq!(read.presets[0].id, "balanced");
    }
}

/// `00112233445566778899aabbccddeeffFFEEDDCCBBAA99887766554433221100`, the SHA-256 `file` writes.
const SUM: [u8; 32] = [
    0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff,
    0xff, 0xee, 0xdd, 0xcc, 0xbb, 0xaa, 0x99, 0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, 0x00,
];

#[test]
fn builds_and_mods_come_back_as_written() {
    let mut amd = build("fast-amd");
    amd["name"] = "Fast build for AMD".into();
    amd["line"] = "The fast build, made for Radeon cards.".into();
    amd["repository"] = "https://git.forge.example/other.maker/Fast-AMD".into();
    amd["systems"] = json!(["windows"]);
    amd["makers"] = json!(["amd", "intel"]);
    amd.as_object_mut().unwrap().remove("not_makers");
    let mut everyone = build("everyone");
    everyone["systems"] = json!(["macos", "linux"]);
    everyone.as_object_mut().unwrap().remove("not_makers");
    let mut two_files = curated("trainer");
    two_files["files"].as_array_mut().unwrap().push(json!({
        "addresses": ["https://one.example/menu.dll"],
        "size": 10_000_000_000_u64,
        "sha256": "ff".repeat(32),
        "kind": "plain",
        "installed": ["menu.dll"],
    }));
    let mut menu = curated("menu");
    menu["name"] = "Menu".into();
    menu["line"] = "Opens a menu in the game.".into();
    menu["licence"] = "MIT OR Apache-2.0".into();
    menu["credits"] = "Thanks to the menu's makers and testers.".into();
    menu["files"][0]["kind"] = "tar.zst".into();
    menu["files"][0]["size"] = 1.into();
    menu["files"][0]["installed"] = json!(["menu v2 (beta)/menu.asi"]);
    let mut full = list(11);
    full["builds"] = json!([build("fast"), amd, everyone]);
    full["mods"] = json!([two_files, menu]);
    let read = Bench::read(&full);

    let text = str::to_owned;
    let zip = |size, kind| File {
        addresses: vec![
            text("https://one.example/trainer.zip"),
            text("https://two.example/trainer.zip?raw=1"),
        ],
        size,
        sha256: SUM,
        kind,
    };
    assert_eq!(read.left_out, []);
    assert_eq!(
        read.builds,
        [
            Build {
                id: text("fast"),
                name: text("Fast build"),
                line: text("A larp fork made for speed."),
                repository: text("https://forge.example/maker/fast"),
                executable: text("bin/fast.exe"),
                tag_prefix: None,
                tag_suffix: None,
                other_suffixes: Vec::new(),
                archive_name: None,
                archive_parts: None,
                systems: vec![System::Linux, System::Windows],
                makers: vec![],
                not_makers: vec![CardMaker::Amd],
                rules: sixstar::engine::list::Rules::default(),
                direct3d: None,
                engine: sixstar::engine::list::Engine::Larp,
            },
            Build {
                id: text("fast-amd"),
                name: text("Fast build for AMD"),
                line: text("The fast build, made for Radeon cards."),
                repository: text("https://git.forge.example/other.maker/Fast-AMD"),
                executable: text("bin/fast.exe"),
                tag_prefix: None,
                tag_suffix: None,
                other_suffixes: Vec::new(),
                archive_name: None,
                archive_parts: None,
                systems: vec![System::Windows],
                makers: vec![CardMaker::Amd, CardMaker::Intel],
                not_makers: vec![],
                rules: sixstar::engine::list::Rules::default(),
                direct3d: None,
                engine: sixstar::engine::list::Engine::Larp,
            },
            Build {
                id: text("everyone"),
                name: text("Fast build"),
                line: text("A larp fork made for speed."),
                repository: text("https://forge.example/maker/fast"),
                executable: text("bin/fast.exe"),
                tag_prefix: None,
                tag_suffix: None,
                other_suffixes: Vec::new(),
                archive_name: None,
                archive_parts: None,
                systems: vec![System::MacOs, System::Linux],
                makers: vec![],
                not_makers: vec![],
                rules: sixstar::engine::list::Rules::default(),
                direct3d: None,
                engine: sixstar::engine::list::Engine::Larp,
            },
        ]
    );
    assert_eq!(
        read.mods,
        [
            Mod {
                id: text("trainer"),
                name: text("Trainer"),
                line: text("Spawns cars and changes the weather."),
                licence: text("GPL-3.0-or-later"),
                credits: text("Made by the trainer's makers."),
                group: None,
                maker: None,
                tested: false,
                needs: vec![],
                files: vec![
                    ModFile {
                        file: zip(1234, Kind::Zip),
                        installed: vec![text("Trainer/trainer.asi"), text("Trainer/trainer.ini")],
                        within: None,
                    },
                    ModFile {
                        file: File {
                            addresses: vec![text("https://one.example/menu.dll")],
                            size: 10_000_000_000,
                            sha256: [0xff; 32],
                            kind: Kind::Plain,
                        },
                        installed: vec![text("menu.dll")],
                        within: None,
                    },
                ],
            },
            Mod {
                id: text("menu"),
                name: text("Menu"),
                line: text("Opens a menu in the game."),
                licence: text("MIT OR Apache-2.0"),
                credits: text("Thanks to the menu's makers and testers."),
                group: None,
                maker: None,
                tested: false,
                needs: vec![],
                files: vec![ModFile {
                    file: zip(1, Kind::TarZst),
                    installed: vec![text("menu v2 (beta)/menu.asi")],
                    within: None,
                }],
            },
        ]
    );
}

#[test]
fn builds_are_offered_by_their_systems_and_card_makers() {
    let entry = |id: &str, systems: &[&str], makers: &[&str], not_makers: &[&str]| {
        let mut entry = json!({
            "id": id,
            "name": format!("Build {id}"),
            "line": "A build of the test's own.",
            "repository": format!("https://example.org/maker/{id}"),
            "executable": "bin/fast.exe",
            "systems": systems,
        });
        if !makers.is_empty() {
            entry["makers"] = json!(makers);
        }
        if !not_makers.is_empty() {
            entry["not_makers"] = json!(not_makers);
        }
        entry
    };
    let mut full = list(11);
    full["builds"] = json!([
        entry("fast", &["linux", "windows"], &[], &["amd"]),
        entry("windows-only", &["windows"], &[], &["amd"]),
        entry("mac-only", &["macos"], &["nvidia", "intel"], &[]),
        entry("everyone", &["linux", "macos"], &[], &[]),
    ]);
    let read = Bench::read(&full);
    assert_eq!(read.left_out, []);
    let offered = |system, maker| {
        read.builds
            .iter()
            .filter(|build| build.is_for(system, maker))
            .map(|build| build.id.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(offered(System::Linux, Some(CardMaker::Amd)), ["everyone"]);
    assert_eq!(
        offered(System::Linux, Some(CardMaker::Nvidia)),
        ["fast", "everyone"]
    );
    assert_eq!(offered(System::Linux, None), ["fast", "everyone"]);
    assert_eq!(
        offered(System::Windows, Some(CardMaker::Amd)),
        Vec::<&str>::new()
    );
    assert_eq!(
        offered(System::Windows, Some(CardMaker::Nvidia)),
        ["fast", "windows-only"]
    );
    assert_eq!(
        offered(System::MacOs, Some(CardMaker::Nvidia)),
        ["mac-only", "everyone"]
    );
    assert_eq!(
        offered(System::MacOs, Some(CardMaker::Intel)),
        ["mac-only", "everyone"]
    );
    assert_eq!(offered(System::MacOs, Some(CardMaker::Amd)), ["everyone"]);
    assert_eq!(offered(System::MacOs, Some(CardMaker::Apple)), ["everyone"]);
    assert_eq!(offered(System::MacOs, None), ["everyone"]);
}

/// A build of an engine only a newer launcher knows is a card that says so, whatever else its
/// entry holds, and the other builds stay: a person's launcher never starts it as a larp.
#[test]
fn a_build_of_an_unknown_engine_is_a_soon_card_beside_the_others() {
    let mut known = build("known");
    known["engine"] = "victory".into();
    let mut other = json!({ "id": "other", "name": "Other", "line": "Later.", "zz_new": 1 });
    for engine in [json!("other"), json!(2), json!(null)] {
        other["engine"] = engine.clone();
        let mut full = list(11);
        full["builds"] = json!([build("fast"), other, known]);
        full["soon"] = json!([
            { "id": "other", "name": "Other for an older launcher" },
            { "id": "second", "name": "Second" },
        ]);
        let read = Bench::read(&full);
        assert_eq!(read.left_out, [], "{engine}");
        let builds: Vec<(&str, Engine)> = read
            .builds
            .iter()
            .map(|build| (build.id.as_str(), build.engine))
            .collect();
        assert_eq!(
            builds,
            [("fast", Engine::Larp), ("known", Engine::Victory)],
            "{engine}"
        );
        let soon: Vec<(&str, &str)> = read
            .soon
            .iter()
            .map(|soon| (soon.id.as_str(), soon.name.as_str()))
            .collect();
        assert_eq!(soon, [("second", "Second"), ("other", "Other")], "{engine}");
    }
}

/// "Soon" entries follow a build's rules: a wrong one is left out alone with its reason, an id that
/// stands twice counts once, past 256 entries the whole list is refused, and a field this launcher
/// does not know is ignored since the entry can start nothing.
#[test]
fn soon_entries_are_read_by_a_builds_rules_and_unknown_fields_are_ignored() {
    let mut full = list(11);
    full["soon"] = json!([
        { "id": "victory", "name": "VIctory" },
        { "id": "second", "name": "Second", "line": "Later.", "zz_new": 1 },
    ]);
    let read = Bench::read(&full);
    assert_eq!(read.left_out, []);
    assert_eq!(
        read.soon,
        [
            Soon {
                id: "victory".to_owned(),
                name: "VIctory".to_owned(),
                line: None,
            },
            Soon {
                id: "second".to_owned(),
                name: "Second".to_owned(),
                line: Some("Later.".to_owned()),
            },
        ]
    );
    // A list without the section has none.
    assert_eq!(Bench::read(&list(11)).soon, []);

    let word = |field: &str, text: &str| format!("the {field} \"{text}\" is not a plain word");
    for (entry, why) in [
        (json!({ "id": "../up", "name": "Up" }), word("id", "../up")),
        (json!({ "id": "", "name": "Empty" }), word("id", "")),
        (
            json!({ "id": "empty", "name": "" }),
            "the name is empty".to_owned(),
        ),
        (
            json!({ "id": "long", "name": "x".repeat(65) }),
            "the name has 65 characters, more than 64".to_owned(),
        ),
        (
            json!({ "id": "blank", "name": "Blank", "line": "  " }),
            "the line under the name is empty".to_owned(),
        ),
        (
            json!({ "id": "long-line", "name": "Long", "line": "x".repeat(301) }),
            "the line under the name has 301 characters, more than 300".to_owned(),
        ),
    ] {
        let mut changed = full.clone();
        changed["soon"] = json!([entry, { "id": "good", "name": "Good" }]);
        let read = Bench::read(&changed);
        let kept: Vec<&str> = read.soon.iter().map(|soon| soon.id.as_str()).collect();
        assert_eq!(kept, ["good"], "{entry}");
        assert_eq!(read.left_out.len(), 1, "{entry}: {:?}", read.left_out);
        let left = &read.left_out[0];
        assert_eq!((left.part, left.place), ("soon", Some(1)), "{entry}");
        assert_eq!(left.why.to_string(), why, "{entry}");
    }
    // A missing field and a null line are left out alone with a shape reason.
    for entry in [
        json!({ "name": "No id" }),
        json!({ "id": "null-line", "name": "Null", "line": null }),
    ] {
        let mut changed = full.clone();
        changed["soon"] = json!([entry, { "id": "good", "name": "Good" }]);
        let read = Bench::read(&changed);
        assert_eq!(read.soon.len(), 1, "{entry}");
        assert_eq!(read.left_out.len(), 1, "{entry}");
        assert_eq!(
            (read.left_out[0].part, read.left_out[0].place),
            ("soon", Some(1)),
            "{entry}"
        );
        let why = read.left_out[0].why.to_string();
        assert!(
            why.starts_with("it does not have the form this launcher reads: "),
            "{entry}: {why}"
        );
    }
    // An id that stands twice counts once.
    let mut twice = full.clone();
    twice["soon"] = json!([
        { "id": "victory", "name": "VIctory" },
        { "id": "victory", "name": "Victory again" },
    ]);
    let read = Bench::read(&twice);
    assert_eq!(read.soon.len(), 1);
    assert_eq!(read.soon[0].name, "VIctory");
    assert_eq!(
        read.left_out
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        ["soon 2 (victory) is left out: an entry before it is for the same"]
    );
    // Past the section's cap the whole list is refused, as any other section is.
    let mut crowd = list(11);
    crowd["soon"] = vec![0; 257].into();
    assert_eq!(
        Bench::refuse(&crowd),
        "the soon entry of the list cannot be used: it has 257 entries, more than 256"
    );
}

#[test]
fn list_written_before_builds_and_mods_counts_with_an_empty_offer() {
    let read = Bench::read(&list(11));
    assert_eq!(read.serial, 11);
    assert_eq!(
        (read.builds, read.mods, read.left_out),
        (vec![], vec![], vec![])
    );
}

/// Changes the field at `path` of a build or mod entry, `None` removing it, puts the entry before
/// a good one and returns why the entry is left out.
fn offer_left_out(sort: &str, entry: &Value, path: &str, value: Option<Value>) -> Option<String> {
    let (part, good) = match sort {
        "builds" => ("build", build("good")),
        _ => ("mod", curated("good")),
    };
    let mut entry = entry.clone();
    let (parent, field) = path.rsplit_once('/').unwrap();
    let fields = entry.pointer_mut(parent).unwrap().as_object_mut().unwrap();
    if let Some(value) = value {
        fields.insert(field.to_owned(), value);
    } else {
        fields.remove(field);
    }
    let mut changed = list(11);
    changed[sort] = json!([entry, good]);
    let read = Bench::read(&changed);
    let kept: Vec<&str> = match sort {
        "builds" => read.builds.iter().map(|kept| kept.id.as_str()).collect(),
        _ => read.mods.iter().map(|kept| kept.id.as_str()).collect(),
    };
    assert_eq!(kept.last(), Some(&"good"), "{sort} {path}");
    assert!(read.left_out.len() < 2, "{:?}", read.left_out);
    read.left_out.first().map(|left| {
        assert_eq!((left.part, left.place), (part, Some(1)), "{sort} {path}");
        left.why.to_string()
    })
}

/// A plain mod file that installs `installed`.
fn plain(installed: &[&str]) -> Value {
    let mut plain = file("trainer.dll", "plain");
    plain["installed"] = json!(installed);
    plain
}

#[test]
fn broken_build_or_mod_costs_itself_alone() {
    let build = build("other");
    let curated = curated("other");
    let mut makers_only = build.clone();
    makers_only.as_object_mut().unwrap().remove("not_makers");
    let word = |field: &str, text: &str| format!("the {field} \"{text}\" is not a plain word");
    let repository = |text: &str| {
        format!("the repository \"{text}\" is not an https address like https://host/owner/name")
    };
    let inside = |shown: &str| format!("\"{shown}\" is not a plain path inside its file");
    let one_name = "a plain file is installed under more than one name or in a subfolder";
    let mut second_zip = file("other.zip", "zip");
    second_zip["installed"] = json!(["Trainer/trainer.asi"]);
    let mut exact: Vec<(&str, &Value, &str, Value, String)> = vec![
        ("builds", &build, "/id", json!("../up"), word("id", "../up")),
        ("builds", &build, "/id", json!("a b"), word("id", "a b")),
        (
            "builds",
            &build,
            "/name",
            json!(""),
            "the name is empty".into(),
        ),
        (
            "builds",
            &build,
            "/name",
            json!("x".repeat(65)),
            "the name has 65 characters, more than 64".into(),
        ),
        (
            "builds",
            &build,
            "/line",
            json!("  "),
            "the line under the name is empty".into(),
        ),
        (
            "builds",
            &build,
            "/line",
            json!("x".repeat(301)),
            "the line under the name has 301 characters, more than 300".into(),
        ),
        (
            "builds",
            &build,
            "/systems",
            json!([]),
            "it is for no system".into(),
        ),
        (
            "builds",
            &build,
            "/makers",
            json!(["nvidia"]),
            "it names both the card makers it is for and the ones it is not for".into(),
        ),
        ("mods", &curated, "/id", json!(""), word("id", "")),
        (
            "mods",
            &curated,
            "/name",
            json!(""),
            "the name is empty".into(),
        ),
        (
            "mods",
            &curated,
            "/line",
            json!(""),
            "the line under the name is empty".into(),
        ),
        (
            "mods",
            &curated,
            "/licence",
            json!(""),
            "the licence is empty".into(),
        ),
        (
            "mods",
            &curated,
            "/licence",
            json!("x".repeat(65)),
            "the licence has 65 characters, more than 64".into(),
        ),
        (
            "mods",
            &curated,
            "/credits",
            json!(" "),
            "the credits line is empty".into(),
        ),
        (
            "mods",
            &curated,
            "/credits",
            json!("x".repeat(301)),
            "the credits line has 301 characters, more than 300".into(),
        ),
        (
            "mods",
            &curated,
            "/files",
            json!([]),
            "it has no file".into(),
        ),
        (
            "mods",
            &curated,
            "/files/0/addresses",
            json!([]),
            "a file has no address".into(),
        ),
        (
            "mods",
            &curated,
            "/files/0/addresses",
            json!(["http://one.example/trainer.zip"]),
            "the address \"http://one.example/trainer.zip\" is not a plain https address".into(),
        ),
        (
            "mods",
            &curated,
            "/files/0/size",
            json!(0),
            "a file of 0 bytes is not between 1 byte and 10 GB".into(),
        ),
        (
            "mods",
            &curated,
            "/files/0/size",
            json!(10_000_000_001_u64),
            "a file of 10000000001 bytes is not between 1 byte and 10 GB".into(),
        ),
        (
            "mods",
            &curated,
            "/files/0/sha256",
            json!("0".repeat(63)),
            format!("\"{}\" is not a SHA-256", "0".repeat(63)),
        ),
        (
            "mods",
            &curated,
            "/files/0/addresses",
            json!(vec!["https://one.example/trainer.zip"; 17]),
            "a file has 17 addresses, more than 16".into(),
        ),
        (
            "mods",
            &curated,
            "/files/0/installed",
            json!([]),
            "a file installs nothing".into(),
        ),
        (
            "mods",
            &curated,
            "/files",
            json!([plain(&["a.dll", "b.dll"])]),
            one_name.into(),
        ),
        (
            "mods",
            &curated,
            "/files",
            json!([plain(&["dir/a.dll"])]),
            one_name.into(),
        ),
        (
            "mods",
            &curated,
            "/files/0/installed",
            json!(["a.asi", "A.ASI"]),
            "\"A.ASI\" is installed twice".into(),
        ),
        (
            "mods",
            &curated,
            "/files",
            json!([curated["files"][0], plain(&["trainer.dll"]), second_zip]),
            "\"Trainer/trainer.asi\" is installed twice".into(),
        ),
    ];
    for text in [
        "http://forge.example/maker/fast",
        "https://forge.example/maker",
        "https://forge.example/maker/fast/releases",
        "https://forge.example/maker/fast/",
        "https://forge.example/maker/fast?tab=releases",
        "https://user@forge.example/maker/fast",
        "https://forge.example:8443/maker/fast",
        "https://forge.example/../fast",
        "https://forge.example//fast",
        "",
    ] {
        exact.push((
            "builds",
            &build,
            "/repository",
            json!(text),
            repository(text),
        ));
    }
    let (long, long_shown) = ("a".repeat(256), format!("{}...", "a".repeat(120)));
    let replaced = "x\u{fffd}.asi";
    for (path, shown) in [
        ("../x.asi", "../x.asi"),
        ("/x.asi", "/x.asi"),
        ("a\\b.asi", "a\\b.asi"),
        ("C:/x.asi", "C:/x.asi"),
        ("a//b.asi", "a//b.asi"),
        ("x.asi.", "x.asi."),
        ("x.asi ", "x.asi "),
        ("Trainer/", "Trainer/"),
        (".", "."),
        ("a/./b.asi", "a/./b.asi"),
        ("a/../b.asi", "a/../b.asi"),
        ("x*.asi", "x*.asi"),
        ("x?.asi", "x?.asi"),
        ("x<.asi", "x<.asi"),
        ("x|.asi", "x|.asi"),
        ("x\".asi", "x\".asi"),
        ("x\u{202e}.asi", replaced),
        ("x\u{7}.asi", replaced),
        ("x\u{0}.asi", replaced),
        (long.as_str(), long_shown.as_str()),
    ] {
        exact.push((
            "mods",
            &curated,
            "/files/0/installed",
            json!([path]),
            inside(shown),
        ));
    }
    for (sort, entry, path, value, reason) in exact {
        assert_eq!(
            offer_left_out(sort, entry, path, Some(value.clone())),
            Some(reason),
            "{sort} {path} {value}"
        );
    }

    let shape = |what: &str, name: &str| {
        format!("it does not have the form this launcher reads: {what} `{name}`")
    };
    let (missing, unknown, variant) = ("missing field", "unknown field", "unknown variant");
    let mut shaped: Vec<(&str, &Value, String, Option<Value>, String)> = vec![
        (
            "builds",
            &build,
            "/systems".into(),
            Some(json!(["beos"])),
            shape(variant, "beos"),
        ),
        (
            "builds",
            &build,
            "/not_makers".into(),
            Some(json!(["beos"])),
            shape(variant, "beos"),
        ),
        (
            "builds",
            &makers_only,
            "/makers".into(),
            Some(json!(["beos"])),
            shape(variant, "beos"),
        ),
        (
            "builds",
            &build,
            "/size".into(),
            Some(json!(1234)),
            shape(unknown, "size"),
        ),
        (
            "builds",
            &build,
            "/sha256".into(),
            Some(json!("00".repeat(32))),
            shape(unknown, "sha256"),
        ),
        (
            "builds",
            &build,
            "/zz_new".into(),
            Some(json!(1)),
            shape(unknown, "zz_new"),
        ),
        (
            "builds",
            &build,
            "/maker".into(),
            Some(json!(["amd"])),
            shape(unknown, "maker"),
        ),
        (
            "mods",
            &curated,
            "/files/0/kind".into(),
            Some(json!("rar")),
            shape(variant, "rar"),
        ),
        (
            "mods",
            &curated,
            "/files/0/zz_new".into(),
            Some(json!(1)),
            shape(unknown, "zz_new"),
        ),
        (
            "mods",
            &curated,
            "/zz_new".into(),
            Some(json!(1)),
            shape(unknown, "zz_new"),
        ),
    ];
    for field in ["id", "name", "line", "repository", "systems"] {
        shaped.push((
            "builds",
            &build,
            format!("/{field}"),
            None,
            shape(missing, field),
        ));
    }
    for field in ["id", "name", "line", "licence", "credits", "files"] {
        shaped.push((
            "mods",
            &curated,
            format!("/{field}"),
            None,
            shape(missing, field),
        ));
    }
    for field in ["addresses", "size", "sha256", "kind", "installed"] {
        let path = format!("/files/0/{field}");
        shaped.push(("mods", &curated, path, None, shape(missing, field)));
    }
    for (sort, entry, path, value, start) in shaped {
        let reason = offer_left_out(sort, entry, &path, value.clone()).unwrap_or_default();
        assert!(
            reason.starts_with(&start),
            "{sort} {path} {value:?}: {reason}"
        );
    }

    let mut every_maker = build.clone();
    every_maker.as_object_mut().unwrap().remove("not_makers");
    for (sort, entry, path, value) in [
        ("builds", &makers_only, "/makers", json!(["amd"])),
        ("builds", &build, "/not_makers", json!([])),
        ("builds", &every_maker, "/systems", json!(["macos"])),
        (
            "builds",
            &build,
            "/repository",
            json!("https://forge.example/maker/fast.git"),
        ),
        ("builds", &build, "/name", json!("x".repeat(64))),
        ("mods", &curated, "/files", json!([plain(&["trainer.dll"])])),
        (
            "mods",
            &curated,
            "/files/0/addresses",
            json!(vec!["https://one.example/trainer.zip"; 16]),
        ),
        (
            "mods",
            &curated,
            "/files/0/installed",
            json!(["sub dir/x-y_z+(1).dll", "Trainer/.config/x.ini"]),
        ),
        (
            "mods",
            &curated,
            "/files/0/installed",
            json!(["a".repeat(255)]),
        ),
        ("mods", &curated, "/files/0/size", json!(10_000_000_000_u64)),
        ("mods", &curated, "/credits", json!("x".repeat(300))),
    ] {
        assert_eq!(
            offer_left_out(sort, entry, path, Some(value.clone())),
            None,
            "the control: {sort} {path} {value}"
        );
    }
}

#[test]
fn each_archive_selector_is_literal_bounded_and_local_to_one_build() {
    let mut entry = build("engine");
    let mut full = list(11);
    for (prefix, name, count) in [
        (Some("engine-"), None, None),
        (None, Some("Engine.zip"), None),
        (Some("v"), Some("Engine-{tag}.zip"), Some(2)),
        (None, Some("{tag}.tar.gz"), Some(999)),
    ] {
        let mut selected = entry.clone();
        if let Some(prefix) = prefix {
            selected["tag_prefix"] = json!(prefix);
        }
        if let Some(name) = name {
            selected["archive_name"] = json!(name);
        }
        if let Some(count) = count {
            selected["archive_parts"] = json!(count);
        }
        full["builds"] = json!([selected, build("neighbor")]);
        let read = Bench::read(&full);
        assert_eq!(read.left_out, []);
        let [kept, neighbor] = read.builds.as_slice() else {
            panic!("{selected}");
        };
        assert_eq!(
            (
                kept.tag_prefix.as_deref(),
                kept.archive_name.as_deref(),
                kept.archive_parts,
            ),
            (prefix, name, count)
        );
        assert_eq!(neighbor.id, "neighbor");
        assert_eq!(neighbor.archive_name, None);
        // An entry with a field unknown to the reader is skipped, not broadened.
        selected["future_selector"] = json!("next");
        full["builds"] = json!([selected, build("neighbor")]);
        assert_eq!(Bench::read(&full).builds, std::slice::from_ref(neighbor));
    }
    for field in ["/archive_name", "/tag_prefix"] {
        for bad in [
            json!(null),
            json!(false),
            json!(1),
            json!([]),
            json!({}),
            json!(""),
            json!("../a.zip"),
            json!("C:\\a.zip"),
            json!("*.zip"),
            json!("a?.zip"),
            json!("$(cmd).zip"),
            json!("a;cmd.zip"),
            json!("https://host/a.zip"),
            json!("a{tag}{tag}.zip"),
            json!("{other}.zip"),
            json!("x".repeat(256)),
        ] {
            assert!(
                offer_left_out("builds", &entry, field, Some(bad.clone())).is_some(),
                "{field}: {bad}"
            );
        }
    }
    for (field, bad) in [
        ("/tag_prefix", json!("{tag}")),
        ("/archive_parts", json!(2)),
        ("/archive_name", json!("setup.exe")),
    ] {
        assert!(offer_left_out("builds", &entry, field, Some(bad)).is_some());
    }
    entry["archive_name"] = json!("engine.zip");
    for bad in [
        json!(null),
        json!(true),
        json!("2"),
        json!(-1),
        json!(0),
        json!(1),
        json!(2.5),
        json!(1000),
    ] {
        assert!(
            offer_left_out("builds", &entry, "/archive_parts", Some(bad.clone())).is_some(),
            "{bad}"
        );
    }
}

#[test]
fn a_build_names_the_executable_inside_its_release() {
    let mut deep = build("deep");
    deep["executable"] = "Fast Build/bin/fast v2 (x64).exe".into();
    let mut top = build("top");
    top["executable"] = "fast.exe".into();
    let mut full = list(11);
    full["builds"] = json!([deep, top]);
    let read = Bench::read(&full);
    assert_eq!(read.left_out, []);
    let executables: Vec<&str> = read
        .builds
        .iter()
        .map(|kept| kept.executable.as_str())
        .collect();
    assert_eq!(
        executables,
        ["Fast Build/bin/fast v2 (x64).exe", "fast.exe"]
    );

    let refused = |shown: &str| {
        format!(
            "the executable \"{shown}\" is not a plain path inside the release like bin/start.exe"
        )
    };
    let long = "a".repeat(252) + ".exe";
    let long_shown = format!("{}...", "a".repeat(120));
    let entry = build("other");
    for (path, shown) in [
        ("/fast.exe", "/fast.exe"),
        ("C:/fast.exe", "C:/fast.exe"),
        ("../fast.exe", "../fast.exe"),
        ("bin/../fast.exe", "bin/../fast.exe"),
        ("./fast.exe", "./fast.exe"),
        ("bin\\fast.exe", "bin\\fast.exe"),
        ("bin//fast.exe", "bin//fast.exe"),
        ("bin/", "bin/"),
        ("", ""),
        (long.as_str(), long_shown.as_str()),
    ] {
        assert_eq!(
            offer_left_out("builds", &entry, "/executable", Some(json!(path))),
            Some(refused(shown)),
            "{path:?}"
        );
    }
    let missing = offer_left_out("builds", &entry, "/executable", None).unwrap_or_default();
    assert!(
        missing.starts_with(
            "it does not have the form this launcher reads: missing field `executable`"
        ),
        "{missing}"
    );
    let longest = "a".repeat(251) + ".exe";
    assert_eq!(
        offer_left_out("builds", &entry, "/executable", Some(json!(longest))),
        None,
        "the control: the longest path"
    );
}

#[test]
fn second_build_or_mod_with_an_id_is_left_out() {
    let mut twice = list(11);
    let mut second = build("fast");
    second["repository"] = "https://forge.example/thief/fast".into();
    twice["builds"] = json!([build("fast"), build("slow"), second]);
    let mut second = curated("trainer");
    second["licence"] = "MIT".into();
    twice["mods"] = json!([curated("trainer"), second]);
    let read = Bench::read(&twice);
    let left_out: Vec<_> = read.left_out.iter().map(ToString::to_string).collect();
    assert_eq!(
        left_out,
        [
            "build 3 (fast) is left out: an entry before it is for the same",
            "mod 2 (trainer) is left out: an entry before it is for the same",
        ]
    );
    let builds: Vec<_> = read
        .builds
        .iter()
        .map(|kept| (kept.id.as_str(), kept.repository.as_str()))
        .collect();
    let maker = "https://forge.example/maker/fast";
    assert_eq!(builds, [("fast", maker), ("slow", maker)]);
    let mods: Vec<_> = read
        .mods
        .iter()
        .map(|kept| (kept.id.as_str(), kept.licence.as_str()))
        .collect();
    assert_eq!(mods, [("trainer", "GPL-3.0-or-later")]);
}

#[test]
fn list_whose_builds_and_mods_are_all_broken_still_counts() {
    let mut broken = list(11);
    let mut sized = build("fast");
    sized["size"] = 1234.into();
    let mut unlicensed = curated("trainer");
    unlicensed.as_object_mut().unwrap().remove("licence");
    broken["builds"] = json!([sized]);
    broken["mods"] = json!([unlicensed]);
    let read = Bench::read(&broken);
    let left: Vec<_> = read
        .left_out
        .iter()
        .map(|left| (left.part, left.place, left.id.as_deref()))
        .collect();
    assert_eq!(
        left,
        [
            ("build", Some(1), Some("fast")),
            ("mod", Some(1), Some("trainer"))
        ]
    );
    assert_eq!(
        (read.serial, read.builds.len(), read.mods.len()),
        (11, 0, 0)
    );
    assert_eq!(
        (read.larp.len(), read.presets.len(), read.fixes.len()),
        (1, 1, 1)
    );

    broken["proton"]["files"] = json!([]);
    assert_eq!(
        Bench::refuse(&broken),
        "the proton entry of the list cannot be used: it has no file"
    );
}

#[test]
fn crowd_of_builds_or_mods_is_refused_whole() {
    let mut crowd = list(11);
    crowd["builds"] = vec![0; 257].into();
    assert_eq!(
        Bench::refuse(&crowd),
        "the build entry of the list cannot be used: it has 257 entries, more than 256"
    );
    let mut full = list(11);
    full["builds"] = (0..256).map(|n| build(&format!("e{n}"))).collect();
    let read = Bench::read(&full);
    assert_eq!(read.left_out, []);
    assert_eq!(read.builds.len(), 256);
    let mut crowd = list(11);
    crowd["mods"] = vec![0; 1025].into();
    assert_eq!(
        Bench::refuse(&crowd),
        "the mod entry of the list cannot be used: it has 1025 entries, more than 1024"
    );
}

#[test]
fn hostile_build_and_mod_text_and_addresses_cost_their_entry_alone() {
    let build = build("other");
    let curated = curated("other");
    let bidi = format!("safe{}", char::from_u32(0x202e).unwrap());
    for hidden in [bidi.as_str(), "one\u{7}", "one\ntwo"] {
        for (sort, entry, path, field) in [
            ("builds", &build, "/name", "name"),
            ("builds", &build, "/line", "line under the name"),
            ("mods", &curated, "/name", "name"),
            ("mods", &curated, "/line", "line under the name"),
            ("mods", &curated, "/licence", "licence"),
            ("mods", &curated, "/credits", "credits line"),
        ] {
            assert_eq!(
                offer_left_out(sort, entry, path, Some(hidden.into())),
                Some(format!("the {field} has a character that cannot be shown")),
                "{sort} {path} {hidden:?}"
            );
        }
    }

    let addresses = |count: usize| -> Vec<String> {
        (0..count)
            .map(|n| format!("https://mirror{n}.example/trainer.zip"))
            .collect()
    };
    let path = "/files/0/addresses";
    assert_eq!(
        offer_left_out("mods", &curated, path, Some(json!(addresses(1000)))),
        Some("a file has 1000 addresses, more than 16".to_owned())
    );
    assert_eq!(
        offer_left_out("mods", &curated, path, Some(json!(addresses(16)))),
        None
    );
    // "https://one.example/" is 20 characters, "https://forge.example/maker/" 28.
    let address = |length: usize| format!("https://one.example/{}", "a".repeat(length - 20));
    let shown = format!("{}...", &address(2049)[..120]);
    assert_eq!(
        offer_left_out("mods", &curated, path, Some(json!([address(2049)]))),
        Some(format!(
            "the address \"{shown}\" is not a plain https address"
        ))
    );
    assert_eq!(
        offer_left_out("mods", &curated, path, Some(json!([address(2048)]))),
        None
    );
    let repository =
        |length: usize| format!("https://forge.example/maker/{}", "a".repeat(length - 28));
    let shown = format!("{}...", &repository(2049)[..120]);
    let path = "/repository";
    assert_eq!(
        offer_left_out("builds", &build, path, Some(repository(2049).into())),
        Some(format!(
            "the repository \"{shown}\" is not an https address like https://host/owner/name"
        ))
    );
    assert_eq!(
        offer_left_out("builds", &build, path, Some(repository(2048).into())),
        None
    );
}

/// The list's own limit of 4 MiB holds the reading: memory itself is not measured here.
#[test]
fn megabyte_of_big_builds_and_mods_ends_in_reasons() {
    let mut big = list(11);
    big["builds"] = (0..225)
        .map(|n| {
            let mut entry = build(&format!("b{n}"));
            entry["name"] = "x".repeat(2000).into();
            entry
        })
        .collect();
    big["mods"] = (0..225)
        .map(|n| {
            let mut entry = curated(&format!("m{n}"));
            entry["credits"] = "y".repeat(2000).into();
            entry
        })
        .collect();
    let size = big.to_string().len();
    assert!((1_000_000..=1 << 20).contains(&size), "{size}");
    let read = Bench::read(&big);
    assert_eq!(
        (read.builds.len(), read.mods.len(), read.left_out.len()),
        (0, 0, 450)
    );
    let reasons: Vec<String> = [0, 224, 225, 449]
        .iter()
        .map(|&place| read.left_out[place].to_string())
        .collect();
    assert_eq!(
        reasons,
        [
            "build 1 (b0) is left out: the name has 2000 characters, more than 64",
            "build 225 (b224) is left out: the name has 2000 characters, more than 64",
            "mod 1 (m0) is left out: the credits line has 2000 characters, more than 300",
            "mod 225 (m224) is left out: the credits line has 2000 characters, more than 300",
        ]
    );

    let deep = format!("{}{}", "[".repeat(200_000), "]".repeat(200_000));
    for (sort, part) in [("builds", "build"), ("mods", "mod")] {
        let mut entry = list(11);
        entry[sort] = json!(["HERE"]);
        let text = entry.to_string().replace("\"HERE\"", &deep);
        let mut bench = Bench::new();
        let signature = bench.key.sign(text.as_bytes());
        bench.lists.accept(text.as_bytes(), &signature).unwrap();
        let left: Vec<_> = bench
            .lists
            .current()
            .left_out
            .iter()
            .map(|left| (left.part, left.place, left.id.clone()))
            .collect();
        assert_eq!(left, [(part, Some(1), None)], "{sort}");
    }
}

/// A helper with one zip whose file lies under `bin/` in its archive.
fn helper(id: &str) -> Value {
    let mut zip = file("vicehook.zip", "zip");
    zip["within"] = json!("bin/");
    zip["installed"] = json!(["ViceHook.dll"]);
    json!({
        "id": id,
        "name": "ViceHook",
        "licence": "MIT",
        "credits": "Made by ViceHook's makers.",
        "files": [zip],
    })
}

/// A list with the helper `vicehook`, a mod `trainer` that needs it, and a good mod `good`.
fn with_helper() -> Value {
    let mut full = list(11);
    full["helpers"] = json!([helper("vicehook")]);
    let mut trainer = curated("trainer");
    trainer["needs"] = json!(["vicehook"]);
    full["mods"] = json!([trainer, curated("good")]);
    full
}

type Change = Box<dyn Fn(&mut Value)>;

#[test]
fn helpers_and_new_mod_fields_come_back_as_written() {
    let mut full = with_helper();
    full["mods"][0]["group"] = json!("Better driving");
    full["mods"][0]["maker"] = json!("The Trainer Makers");
    full["mods"][0]["tested"] = json!(true);
    full["mods"][0]["files"][0]["within"] = json!("Trainer/");
    full["mods"][0]["files"][0]["installed"] = json!(["trainer.asi", "trainer.ini"]);
    let read = Bench::read(&full);
    assert_eq!(read.left_out, []);
    assert_eq!(read.helpers.len(), 1);
    let helper = &read.helpers[0];
    assert_eq!(
        (
            helper.id.as_str(),
            helper.name.as_str(),
            helper.licence.as_str(),
            helper.credits.as_str()
        ),
        ("vicehook", "ViceHook", "MIT", "Made by ViceHook's makers.")
    );
    assert_eq!(helper.files[0].within.as_deref(), Some("bin/"));
    assert_eq!(helper.files[0].installed, ["ViceHook.dll"]);
    let trainer = &read.mods[0];
    assert_eq!(trainer.group.as_deref(), Some("Better driving"));
    assert_eq!(trainer.maker.as_deref(), Some("The Trainer Makers"));
    assert!(trainer.tested);
    assert_eq!(trainer.needs, ["vicehook"]);
    assert_eq!(trainer.files[0].within.as_deref(), Some("Trainer/"));
    assert_eq!(
        trainer.files[0].source("trainer.asi"),
        "Trainer/trainer.asi"
    );
    assert_eq!(trainer.files[0].installed, ["trainer.asi", "trainer.ini"]);
}

#[test]
fn an_old_list_has_no_helpers_and_no_new_mod_fields() {
    let mut old = list(11);
    old["mods"] = json!([curated("trainer")]);
    let read = Bench::read(&old);
    assert_eq!(read.left_out, []);
    assert_eq!(read.helpers, []);
    let entry = &read.mods[0];
    assert_eq!(
        (entry.group.as_deref(), entry.maker.as_deref()),
        (None, None)
    );
    assert_eq!(entry.needs, Vec::<String>::new());
    assert!(!entry.tested, "nobody said that it was tried");
    assert!(entry.files.iter().all(|file| file.within.is_none()));
}

#[test]
fn wrong_new_fields_cost_their_entry_and_its_dependants() {
    let read = |change: &dyn Fn(&mut Value)| {
        let mut full = with_helper();
        change(&mut full);
        Bench::read(&full)
    };
    let reasons = |full: &Value| -> Vec<String> {
        Bench::read(full)
            .left_out
            .iter()
            .map(ToString::to_string)
            .collect()
    };
    let cases: Vec<(&str, Change)> = vec![
        (
            "the group has 25 characters, more than 24",
            Box::new(|full: &mut Value| full["mods"][0]["group"] = json!("x".repeat(25))),
        ),
        (
            "the group is empty",
            Box::new(|full: &mut Value| full["mods"][0]["group"] = json!(" ")),
        ),
        (
            "the group has a character that cannot be shown",
            Box::new(|full: &mut Value| full["mods"][0]["group"] = json!("a\u{202e}b")),
        ),
        (
            "it does not have the form this launcher reads: invalid type: null",
            Box::new(|full: &mut Value| full["mods"][0]["group"] = json!(null)),
        ),
        (
            "it does not have the form this launcher reads: invalid type: null",
            Box::new(|full: &mut Value| full["mods"][0]["maker"] = json!(null)),
        ),
        (
            "it does not have the form this launcher reads: invalid type: null",
            Box::new(|full: &mut Value| full["mods"][0]["needs"] = json!(null)),
        ),
        (
            "the maker has 41 characters, more than 40",
            Box::new(|full: &mut Value| full["mods"][0]["maker"] = json!("x".repeat(41))),
        ),
        (
            "the maker is empty",
            Box::new(|full: &mut Value| full["mods"][0]["maker"] = json!("")),
        ),
        (
            "it needs the helper \"missing\", which no usable helper of the list has",
            Box::new(|full: &mut Value| full["mods"][0]["needs"] = json!(["missing"])),
        ),
        (
            "it needs the helper \"vicehook\" twice",
            Box::new(|full: &mut Value| full["mods"][0]["needs"] = json!(["vicehook", "vicehook"])),
        ),
    ];
    for (reason, change) in &cases {
        let mut full = with_helper();
        change(&mut full);
        let left = reasons(&full);
        let prefix = format!("mod 1 (trainer) is left out: {reason}");
        assert!(
            left.len() == 1 && left[0].starts_with(&prefix),
            "{reason}: {left:?}"
        );
        assert_eq!(Bench::read(&full).mods.len(), 1, "{reason}");
    }
    let long_group = read(&|full| full["mods"][0]["group"] = json!("x".repeat(24)));
    assert_eq!(long_group.left_out, []);
    let long_maker = read(&|full| full["mods"][0]["maker"] = json!("x".repeat(40)));
    assert_eq!(long_maker.left_out, []);
    let same_spelling = read(&|full| {
        let mut second = curated("second");
        second["group"] = json!("Better driving");
        full["mods"][0]["group"] = json!("Better driving");
        let first = full["mods"][0].clone();
        full["mods"] = json!([first, second]);
    });
    assert_eq!(same_spelling.left_out, []);
    assert_eq!(same_spelling.mods.len(), 2);
    assert_eq!(same_spelling.mods[0].group, same_spelling.mods[1].group);

    for within in ["../mods/", "/mods/", "mods", "mods//", "mods/../other/"] {
        let mut full = with_helper();
        full["mods"][0]["files"][0]["within"] = json!(within);
        assert_eq!(
            reasons(&full),
            [format!(
                "mod 1 (trainer) is left out: \"{within}\" is not a plain folder inside its file, ending in /"
            )],
            "{within}"
        );
    }
    let mut full = with_helper();
    full["mods"][0]["files"][0]["within"] = json!(null);
    assert!(
        reasons(&full)[0]
            .contains("it does not have the form this launcher reads: invalid type: null"),
        "{:?}",
        reasons(&full)
    );
    let mut full = with_helper();
    let mut plain_file = plain(&["trainer.dll"]);
    plain_file["within"] = json!("bin/");
    full["mods"][0]["files"] = json!([plain_file]);
    assert_eq!(
        reasons(&full),
        [
            "mod 1 (trainer) is left out: a plain file is installed from the top of its file and has no within"
        ]
    );
    let mut full = with_helper();
    full["mods"][0]["files"][0]["within"] = json!("bin/");
    assert_eq!(reasons(&full), Vec::<String>::new());

    let mut full = with_helper();
    full["helpers"][0]["group"] = json!("Menus");
    let left = reasons(&full);
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(
        left[0].starts_with(
            "helper 1 (vicehook) is left out: it does not have the form this launcher reads: unknown field `group`"
        ),
        "{left:?}"
    );
    assert_eq!(
        left[1],
        "mod 1 (trainer) is left out: it needs the helper \"vicehook\", which no usable helper of the list has"
    );
    assert_eq!(Bench::read(&full).mods.len(), 1);
    let mut full = with_helper();
    full["helpers"][0]["files"] = json!([]);
    assert_eq!(
        reasons(&full),
        [
            "helper 1 (vicehook) is left out: it has no file",
            "mod 1 (trainer) is left out: it needs the helper \"vicehook\", which no usable helper of the list has",
        ]
    );
    let mut full = with_helper();
    full["helpers"] = json!([helper("vicehook"), helper("vicehook")]);
    assert_eq!(
        reasons(&full),
        ["helper 2 (vicehook) is left out: an entry before it is for the same"]
    );
    assert_eq!(Bench::read(&full).helpers.len(), 1);
    assert_eq!(Bench::read(&full).mods.len(), 2);
}

#[test]
fn a_helper_with_a_bad_checksum_leaves_out_only_itself_and_its_mods() {
    let mut full = list(11);
    full["helpers"] = json!([helper("vicehook")]);
    full["helpers"][0]["files"][0]["sha256"] = json!("not a hash");
    let mut first = curated("trainer");
    first["needs"] = json!(["vicehook"]);
    let mut second = curated("second");
    second["needs"] = json!(["vicehook"]);
    full["mods"] = json!([first, second, curated("good")]);
    let read = Bench::read(&full);
    let reasons: Vec<String> = read.left_out.iter().map(ToString::to_string).collect();
    assert_eq!(
        reasons,
        [
            "helper 1 (vicehook) is left out: \"not a hash\" is not a SHA-256",
            "mod 1 (trainer) is left out: it needs the helper \"vicehook\", which no usable helper of the list has",
            "mod 2 (second) is left out: it needs the helper \"vicehook\", which no usable helper of the list has",
        ]
    );
    assert_eq!(read.mods.len(), 1);
    assert_eq!(read.mods[0].id, "good");
    assert_eq!(read.larp.len(), 1);
    assert_eq!(read.proton.version, "GE-Proton11-17");
}

#[test]
fn a_list_may_hold_a_thousand_and_twenty_four_mods_but_no_more() {
    let many = |count: usize| {
        let mut full = list(11);
        full["mods"] = (0..count).map(|n| curated(&format!("m{n}"))).collect();
        full
    };
    let read = Bench::read(&many(300));
    assert_eq!((read.mods.len(), read.left_out.len()), (300, 0));
    let read = Bench::read(&many(1024));
    assert_eq!((read.mods.len(), read.left_out.len()), (1024, 0));
    assert_eq!(
        Bench::refuse(&many(1025)),
        "the mod entry of the list cannot be used: it has 1025 entries, more than 1024"
    );
    let mut helpers = list(11);
    helpers["helpers"] = (0..257).map(|n| helper(&format!("h{n}"))).collect();
    assert_eq!(
        Bench::refuse(&helpers),
        "the helper entry of the list cannot be used: it has 257 entries, more than 256"
    );
}

/// K-5: a build whose `unread` or `swaps` names a row or value the table cannot take, or names a
/// row twice, stays offered with the rest of its rules counting.
#[test]
fn a_builds_unread_and_swaps_skip_what_the_table_lacks_and_count_a_name_once() {
    let mut full = list(11);
    full["builds"] = json!([{
        "id": "vodka-continued",
        "name": "Vodka Continued",
        "line": "1.1.5.",
        "repository": "https://github.com/maker/vodka",
        "executable": "bin/larp.exe",
        "systems": ["windows"],
        "unread": ["stretch", "no_such_setting", "stretch", "LARP_RESOLUTION"],
        "swaps": {
            "LARP_SHARPENING": {"0.15": "0.1", "0.99": "0.1", "0.25": "0.25", "0.35": "9.99"},
            "no_such_setting": {"a": "b"},
            "LARP_FRAME_GENERATOR": {"mvfg": null},
        },
    }]);
    let read = Bench::read(&full);
    assert_eq!(read.left_out, []);
    let [build] = read.builds.as_slice() else {
        panic!("the build stays offered");
    };
    assert!(build.is_for(System::Windows, None));
    assert_eq!(
        build.rules.unread,
        ["stretch".to_owned(), "LARP_RESOLUTION".to_owned()]
    );
    assert_eq!(
        build.rules.swaps,
        BTreeMap::from([
            (
                "LARP_FRAME_GENERATOR".to_owned(),
                BTreeMap::from([("mvfg".to_owned(), None)])
            ),
            (
                "LARP_SHARPENING".to_owned(),
                BTreeMap::from([("0.15".to_owned(), Some("0.1".to_owned()))])
            ),
        ])
    );
}

/// The list's `direct3d` component and a build's `direct3d` are read when the list holds them; a
/// list without the component, or with one this launcher cannot read, reads as before.
#[test]
fn a_list_may_name_direct3d_and_a_build_that_asks_for_it() {
    let mut full = list(12);
    full["direct3d"] = json!({
        "version": "620",
        "files": [file("d3d12.zip", "zip")],
    });
    full["builds"] = json!([{
        "id": "vodka",
        "name": "Vodka",
        "line": "A build.",
        "repository": "https://forge.example/maker/vodka",
        "executable": "vodka.exe",
        "systems": ["windows"],
        "direct3d": "620",
    }]);
    let read = Bench::read(&full);
    assert_eq!(read.left_out, []);
    assert_eq!(
        read.direct3d.map(|component| component.version),
        Some("620".to_owned())
    );
    assert_eq!(read.builds[0].direct3d.as_deref(), Some("620"));

    let mut without = full.clone();
    without.as_object_mut().unwrap().remove("direct3d");
    let read = Bench::read(&without);
    assert_eq!((read.direct3d, read.left_out), (None, vec![]));
    assert_eq!(read.builds[0].direct3d.as_deref(), Some("620"));

    let mut broken = full.clone();
    broken["direct3d"] = json!({ "version": "620" });
    let read = Bench::read(&broken);
    assert_eq!((read.direct3d, read.left_out), (None, vec![]));
    assert_eq!(read.builds[0].direct3d.as_deref(), Some("620"));

    let mut odd = full;
    odd["builds"][0]["direct3d"] = json!("not a word");
    let read = Bench::read(&odd);
    assert_eq!(read.builds, []);
    let [left_out] = read.left_out.as_slice() else {
        panic!("the build is left out: {:?}", read.left_out);
    };
    assert_eq!(left_out.part, "build");
}
