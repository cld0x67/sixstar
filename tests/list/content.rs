//! What a signed list may say.

use std::time::{Duration, SystemTime};

use serde_json::{Map, Value, json};
use sixstar::engine::list::{
    CardMaker, Choice, Component, Crash, Date, File, Fix, Kind, Larp, Launcher, LauncherFile,
    Measurement, Preset, Recompile, Refused, Remedy, Setting, Size, Source, System, When,
};

use crate::bench::{Bench, file, fix, larp, list, preset};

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
        "the list is larger than 1048576 bytes"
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
            "it is for no amount of RAM".to_owned(),
        ),
        (
            "presets",
            &preset,
            "/cores_from",
            json!(0),
            "it is for no number of processor cores".to_owned(),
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
            "it is for no amount of RAM".to_owned(),
        ),
        (
            |bad| bad["cores_from"] = json!(0),
            "it is for no number of processor cores".to_owned(),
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
