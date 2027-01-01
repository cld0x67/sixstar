//! What the tool says it changed, who it talks to, and what it leaves for the maker.

use std::fs;
use std::path::Path;

use serde_json::{Value, json};
use sixstar::engine::list::{List, Lists};

use crate::run_with;

use super::*;

const READ_KEY: &str = "RWSZwDJk0FKRKeOBNYzU5v6BJ5kQqff5l7X8W8pV6bH9y5nfC7BLWVby";
const KEEP_HANDOVERS: &str =
    "Keep every earlier sixstar-key-*.json and its .minisig on the branch too.";

/// The standard draft, numbered 4, with the files already measured as the server serves them.
fn measured_before() -> Value {
    let mut value = draft();
    value["serial"] = json!(4);
    let measured = [
        ("/launcher/files/0/file", LAUNCHER_BYTES.len(), LAUNCHER_SHA),
        ("/larp/0/file", LARP_BYTES.len(), LARP_SHA),
        ("/proton/files/0", PROTON_BYTES.len(), PROTON_SHA),
        ("/umu/files/0", UMU_BYTES.len(), UMU_SHA),
        ("/sdl3/files/0", SDL3_BYTES.len(), SDL3_SHA),
        ("/d3dcompiler/files/0", CAB_BYTES.len(), CAB_SHA),
    ];
    for (pointer, size, sha) in measured {
        let file = value.pointer_mut(pointer).expect("a fixture file");
        file["size"] = json!(size);
        file["sha256"] = json!(sha);
    }
    value
}

fn low_preset() -> Value {
    let mut low = draft()["presets"][0].clone();
    low["id"] = json!("low");
    low["name"] = json!("Low");
    low["line"] = json!("1080p, textures much softer. Made for 6 GB cards.");
    low["memory_from"] = json!(5500);
    low["memory_to"] = json!(7000);
    low
}

fn file_value(address: &str, size: u64, sha: &str, kind: &str) -> Value {
    json!({
        "addresses": [address],
        "size": size,
        "sha256": sha,
        "kind": kind,
    })
}

fn file_text(address: &str, size: u64, sha: &str, kind: &str) -> String {
    format!("size {size} sha256 {sha} kind {kind} addresses [{address}]")
}

fn parsed(value: &Value) -> List {
    let lists = Lists::open_from(Path::new("/dev/null"), READ_KEY, &value.to_string())
        .expect("a valid fixture list");
    lists.current().clone()
}

/// The lines of the change list the report prints before `Wrote:`.
fn changes_of(report: &str) -> Vec<String> {
    let mut lines = report.lines();
    let header = lines.next().expect("the header line");
    assert!(header.starts_with("Changes against "), "{header}");
    let mut changes = Vec::new();
    for line in lines {
        if line == "Wrote:" {
            return changes;
        }
        changes.push(
            line.strip_prefix("  ")
                .expect("an indented change")
                .to_owned(),
        );
    }
    panic!("the report has no Wrote: line");
}

pub(crate) fn host_bases() -> Vec<String> {
    let source = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/engine/list/built-in.json"),
    )
    .expect("the launcher's built-in list");
    let value: Value = serde_json::from_str(&source).expect("the built-in list as JSON");
    parsed(&value).hosts
}

#[test]
fn the_report_says_what_changed_against_the_list_before() {
    let home = Scratch::new("report-changes");
    let out = home.path().join("out");
    fs::create_dir_all(&out).unwrap();

    let mut old = measured_before();
    old["date"] = json!("2026-12-14");
    old["stale_after"] = json!("2027-03-14");
    old["launcher"]["version"] = json!("0.1.0");
    old["launcher"]["news"] = json!("Old news.");
    old["larp"][0]["version"] = json!("v1.3.1");
    old["larp"][0]["shaders_compile_again"] = json!("none");
    old["larp"][0]["test_build"] = json!(true);
    old["proton"]["version"] = json!("GE-Proton11-16");
    old["presets"][0]["line"] = json!("Old line.");
    old["presets"].as_array_mut().unwrap().push(low_preset());
    old["fixes"] = json!([]);
    fs::write(out.join("sixstar.json"), old.to_string()).unwrap();

    let server = Server::new();
    serve(&server);
    let draft_path = write_json(home.path(), "draft.json", &draft());
    let local = Local::new(&server);

    let report = run_with(&options(&draft_path, &out), &local).expect("a report");
    assert_eq!(
        report.lines().next().unwrap(),
        format!("Changes against {}:", out.join("sixstar.json").display())
    );
    assert_eq!(
        changes_of(&report),
        [
            "serial: 4 -> 5",
            "date: 2026-12-14 -> 2026-12-15",
            "stale_after: 2027-03-14 -> 2027-03-15",
            "launcher version: \"0.1.0\" -> \"0.2.0\"",
            "launcher news: \"Old news.\" -> \"Plays sooner.\"",
            "larp linux/amd version: \"v1.3.1\" -> \"v1.3.2\"",
            "larp linux/amd shaders_compile_again: none -> full",
            "larp linux/amd test_build: true -> false",
            "proton version: \"GE-Proton11-16\" -> \"GE-Proton11-17\"",
            "preset balanced line: \"Old line.\" -> \"1080p, textures a bit softer. Made for 8 GB cards.\"",
            "preset low: removed (name \"Low\", line \"1080p, textures much softer. Made for 6 GB cards.\", memory_from 5500, memory_to 7000, ram_from 16384, cores_from 6, settings: --console=series-s (larp), measured: (none))",
            "fix frame-generation: added (crash: exit_codes=[-2005270523], cause: \"The graphics driver gave up.\", remedy: setting LARP_FRAME_GENERATION=off)",
        ]
    );
}

#[test]
fn fields_that_did_not_change_are_not_reported() {
    let home = Scratch::new("report-quiet");
    let out = home.path().join("out");
    fs::create_dir_all(&out).unwrap();
    fs::write(out.join("sixstar.json"), measured_before().to_string()).unwrap();
    let server = Server::new();
    serve(&server);
    let draft_path = write_json(home.path(), "draft.json", &draft());
    let local = Local::new(&server);

    let report = run_with(&options(&draft_path, &out), &local).expect("a quiet report");
    assert_eq!(changes_of(&report), ["serial: 4 -> 5"]);
}

#[test]
fn each_new_changed_and_gone_dropped_entry_is_named() {
    let entry = |kind: &str, id: &str, reason: &str| {
        json!({
            "kind": kind, "id": id, "repository": format!("https://forge.example/maker/{id}"),
            "reason": reason, "text": "Why.",
        })
    };
    let mut limited = entry("build", "fast", "malware");
    limited["versions"] = json!(["v1.2"]);
    let mut old = measured_before();
    old["dropped"] = json!([
        entry("build", "fast", "broken"),
        entry("build", "wide", "broken")
    ]);
    let mut new = old.clone();
    new["dropped"] = json!([entry("build", "fast", "discontinued"), limited]);
    let lines = crate::report::changes(&parsed(&old), "", &parsed(&new), "");
    let named = |start: &str| lines.iter().any(|line| line.starts_with(start));
    assert!(
        named("dropped build fast reason: broken -> discontinued"),
        "{lines:?}"
    );
    assert!(named("dropped build wide: removed ("), "{lines:?}");
    assert!(named("dropped build fast [v1.2]: added ("), "{lines:?}");

    // Two about the same versions, one of which changes.
    old["dropped"] = json!([
        entry("build", "fast", "malware"),
        entry("build", "fast", "broken")
    ]);
    new["dropped"] = json!([
        entry("build", "fast", "malware"),
        entry("build", "fast", "discontinued")
    ]);
    let lines = crate::report::changes(&parsed(&old), "", &parsed(&new), "");
    let mut entries = lines.iter().filter(|line| line.starts_with("dropped "));
    let (Some(gone), Some(added), None) = (entries.next(), entries.next(), entries.next()) else {
        panic!("the one changed entry: {lines:?}");
    };
    assert!(gone.starts_with("dropped build fast Broken: removed ("));
    assert!(added.starts_with("dropped build fast Discontinued: added ("));
}

#[test]
fn added_and_removed_entries_print_their_fields() {
    let old = measured_before();
    let mut new = old.clone();
    new["serial"] = json!(5);
    let mut old_without_launcher = old.clone();
    old_without_launcher["launcher"] = json!({});

    let launcher_summary = format!(
        "version \"0.2.0\", news \"Plays sooner.\", files: linux {}",
        file_text(
            &format!("https://files.example{LAUNCHER_PATH}"),
            LAUNCHER_BYTES.len() as u64,
            LAUNCHER_SHA,
            "plain"
        )
    );
    assert_eq!(
        crate::report::changes(&parsed(&old_without_launcher), "", &parsed(&new), ""),
        [
            "serial: 4 -> 5".to_owned(),
            format!("launcher: added ({launcher_summary})"),
        ]
    );
    old_without_launcher["serial"] = json!(5);
    assert_eq!(
        crate::report::changes(&parsed(&old), "", &parsed(&old_without_launcher), ""),
        [
            "serial: 4 -> 5".to_owned(),
            format!("launcher: removed ({launcher_summary})"),
        ]
    );

    let mut with_windows = new.clone();
    let mut larp = draft()["larp"][0].clone();
    larp["system"] = json!("windows");
    larp["file"] = file_value(
        &format!("https://files.example{LARP_PATH}"),
        LARP_BYTES.len() as u64,
        LARP_SHA,
        "zip",
    );
    with_windows["larp"].as_array_mut().unwrap().push(larp);
    assert_eq!(
        crate::report::changes(&parsed(&old), "", &parsed(&with_windows), ""),
        [
            "serial: 4 -> 5".to_owned(),
            format!(
                "larp windows/amd: added (version \"v1.3.2\", {}, shaders_compile_again full, test_build false)",
                file_text(
                    &format!("https://files.example{LARP_PATH}"),
                    LARP_BYTES.len() as u64,
                    LARP_SHA,
                    "zip"
                )
            ),
        ]
    );
    let mut old_with_windows = with_windows.clone();
    old_with_windows["serial"] = json!(5);
    assert_eq!(
        crate::report::changes(&parsed(&with_windows), "", &parsed(&old_with_windows), ""),
        ["serial: 5 -> 5".to_owned()]
    );
    let mut old_two_larps = with_windows.clone();
    old_two_larps["serial"] = json!(4);
    old_two_larps["larp"].as_array_mut().unwrap().remove(0);
    assert_eq!(
        crate::report::changes(&parsed(&with_windows), "", &parsed(&old_two_larps), ""),
        [
            "serial: 5 -> 4".to_owned(),
            format!(
                "larp linux/amd: removed (version \"v1.3.2\", {}, shaders_compile_again full, test_build false)",
                file_text(
                    &format!("https://files.example{LARP_PATH}"),
                    LARP_BYTES.len() as u64,
                    LARP_SHA,
                    "zip"
                )
            ),
        ]
    );

    let low_summary = "name \"Low\", line \"1080p, textures much softer. Made for 6 GB cards.\", memory_from 5500, memory_to 7000, ram_from 16384, cores_from 6, settings: --console=series-s (larp), measured: (none)";
    let mut new_with_low = new.clone();
    new_with_low["presets"]
        .as_array_mut()
        .unwrap()
        .push(low_preset());
    assert_eq!(
        crate::report::changes(&parsed(&old), "", &parsed(&new_with_low), ""),
        [
            "serial: 4 -> 5".to_owned(),
            format!("preset low: added ({low_summary})"),
        ]
    );
    let mut old_with_low = old.clone();
    old_with_low["presets"]
        .as_array_mut()
        .unwrap()
        .push(low_preset());
    assert_eq!(
        crate::report::changes(&parsed(&old_with_low), "", &parsed(&new), ""),
        [
            "serial: 4 -> 5".to_owned(),
            format!("preset low: removed ({low_summary})"),
        ]
    );

    let mut old_without_fix = old.clone();
    old_without_fix["fixes"] = json!([]);
    assert_eq!(
        crate::report::changes(&parsed(&old_without_fix), "", &parsed(&new), ""),
        [
            "serial: 4 -> 5".to_owned(),
            "fix frame-generation: added (crash: exit_codes=[-2005270523], cause: \"The graphics driver gave up.\", remedy: setting LARP_FRAME_GENERATION=off)".to_owned(),
        ]
    );
    let mut old_extra_fix = old;
    old_extra_fix["fixes"].as_array_mut().unwrap().push(json!({
        "id": "extra-fix",
        "crash": { "log": ["one line"] },
        "cause": "A cause.",
        "step": "Do the thing.",
    }));
    assert_eq!(
        crate::report::changes(&parsed(&old_extra_fix), "", &parsed(&new), ""),
        [
            "serial: 4 -> 5".to_owned(),
            "fix extra-fix: removed (crash: log=[\"one line\"], cause: \"A cause.\", remedy: step \"Do the thing.\")".to_owned(),
        ]
    );
}

#[test]
fn changed_fields_and_orders_are_reported() {
    let old = measured_before();
    let mut new = old.clone();
    new["serial"] = json!(5);

    let launcher_address = format!("https://files.example{LAUNCHER_PATH}");
    let launcher = file_text(
        &launcher_address,
        LAUNCHER_BYTES.len() as u64,
        LAUNCHER_SHA,
        "plain",
    );
    let mut with_windows_launcher = new.clone();
    with_windows_launcher["launcher"]["files"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "system": "windows",
            "file": file_value(
                &launcher_address,
                LAUNCHER_BYTES.len() as u64,
                LAUNCHER_SHA,
                "plain"
            ),
        }));
    assert_eq!(
        crate::report::changes(&parsed(&old), "", &parsed(&with_windows_launcher), ""),
        [
            "serial: 4 -> 5".to_owned(),
            format!("launcher file windows: added ({launcher})"),
        ]
    );
    let mut old_launcher_file = old.clone();
    old_launcher_file["launcher"]["files"][0]["file"]["size"] = json!(9);
    assert_eq!(
        crate::report::changes(&parsed(&old_launcher_file), "", &parsed(&new), ""),
        [
            "serial: 4 -> 5".to_owned(),
            format!(
                "launcher file linux: {} -> {launcher}",
                file_text(&launcher_address, 9, LAUNCHER_SHA, "plain")
            ),
        ]
    );
    let mut old_compiler = old.clone();
    old_compiler["d3dcompiler"]["version"] = json!("46");
    old_compiler["d3dcompiler"]["files"][0]["size"] = json!(5);
    assert_eq!(
        crate::report::changes(&parsed(&old_compiler), "", &parsed(&new), ""),
        [
            "serial: 4 -> 5".to_owned(),
            "d3dcompiler version: \"46\" -> \"47\"".to_owned(),
            format!(
                "d3dcompiler file 1: {} -> {}",
                file_text("https://files.example/files/61d.cab", 5, CAB_SHA, "plain"),
                file_text(
                    &format!("https://files.example{CAB_PATH}"),
                    CAB_BYTES.len() as u64,
                    CAB_SHA,
                    "plain"
                )
            ),
        ]
    );

    let mut old_files = old.clone();
    old_files["launcher"]["files"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "system": "windows",
            "file": file_value(
                &format!("https://files.example{LAUNCHER_PATH}"),
                LAUNCHER_BYTES.len() as u64,
                LAUNCHER_SHA,
                "plain"
            ),
        }));
    old_files["proton"]["files"][0]["size"] = json!(9);
    old_files["sdl3"]["files"]
        .as_array_mut()
        .unwrap()
        .push(file_value(
            "https://files.example/files/sdl3-extra.dll",
            4,
            SDL3_SHA,
            "plain",
        ));
    let mut new_files = new.clone();
    new_files["umu"]["files"]
        .as_array_mut()
        .unwrap()
        .push(file_value(
            "https://files.example/files/umu-extra.tar",
            3,
            UMU_SHA,
            "tar",
        ));
    assert_eq!(
        crate::report::changes(&parsed(&old_files), "", &parsed(&new_files), ""),
        [
            "serial: 4 -> 5".to_owned(),
            format!(
                "launcher file windows: removed ({})",
                file_text(
                    &format!("https://files.example{LAUNCHER_PATH}"),
                    LAUNCHER_BYTES.len() as u64,
                    LAUNCHER_SHA,
                    "plain"
                )
            ),
            format!(
                "proton file 1: {} -> {}",
                file_text(
                    &format!("https://files.example{PROTON_PATH}"),
                    9,
                    PROTON_SHA,
                    "tar.gz"
                ),
                file_text(
                    &format!("https://files.example{PROTON_PATH}"),
                    PROTON_BYTES.len() as u64,
                    PROTON_SHA,
                    "tar.gz"
                )
            ),
            format!(
                "umu file 2: added ({})",
                file_text(
                    "https://files.example/files/umu-extra.tar",
                    3,
                    UMU_SHA,
                    "tar"
                )
            ),
            format!(
                "sdl3 file 2: removed ({})",
                file_text(
                    "https://files.example/files/sdl3-extra.dll",
                    4,
                    SDL3_SHA,
                    "plain"
                )
            ),
        ]
    );

    let mut old_larp = old.clone();
    let old_sha = "a".repeat(64);
    old_larp["larp"][0]["version"] = json!("v1.3.1");
    old_larp["larp"][0]["file"] =
        file_value("https://files.example/old/larp.tar", 9, &old_sha, "tar");
    old_larp["larp"][0]["shaders_compile_again"] = json!("none");
    old_larp["larp"][0]["test_build"] = json!(true);
    assert_eq!(
        crate::report::changes(&parsed(&old_larp), "", &parsed(&new), ""),
        [
            "serial: 4 -> 5".to_owned(),
            "larp linux/amd version: \"v1.3.1\" -> \"v1.3.2\"".to_owned(),
            "larp linux/amd size: 9 -> 10".to_owned(),
            format!("larp linux/amd sha256: {old_sha} -> {LARP_SHA}"),
            "larp linux/amd kind: tar -> zip".to_owned(),
            format!(
                "larp linux/amd addresses: [https://files.example/old/larp.tar] -> [https://files.example{LARP_PATH}]"
            ),
            "larp linux/amd shaders_compile_again: none -> full".to_owned(),
            "larp linux/amd test_build: true -> false".to_owned(),
        ]
    );

    let mut old_preset = old.clone();
    old_preset["presets"][0]["name"] = json!("Old Balanced");
    old_preset["presets"][0]["memory_from"] = json!(6000);
    old_preset["presets"][0]["memory_to"] = json!(9500);
    old_preset["presets"][0]["ram_from"] = json!(8192);
    old_preset["presets"][0]["cores_from"] = json!(4);
    old_preset["presets"][0]["settings"][0]["value"] = json!("series-x");
    old_preset["presets"][0]["measured"] = json!([{
        "frames": 30.0,
        "lowest": 20.0,
        "video_memory": 8000,
        "ram": 16000,
        "processor_load": 80.0,
        "machine": "box",
        "card": "Old card",
        "run": "old-run",
    }]);
    assert_eq!(
        crate::report::changes(&parsed(&old_preset), "", &parsed(&new), ""),
        [
            "serial: 4 -> 5".to_owned(),
            "preset balanced name: \"Old Balanced\" -> \"Balanced\"".to_owned(),
            "preset balanced memory_from: 6000 -> 7000".to_owned(),
            "preset balanced memory_to: 9500 -> 9000".to_owned(),
            "preset balanced ram_from: 8192 -> 16384".to_owned(),
            "preset balanced cores_from: 4 -> 6".to_owned(),
            "preset balanced settings: --console=series-x (larp) -> --console=series-s (larp)".to_owned(),
            "preset balanced measured: frames=30 lowest=20 video_memory=8000 ram=16000 processor_load=80 machine=\"box\" card=\"Old card\" run=\"old-run\" -> (none)".to_owned(),
        ]
    );

    let mut old_fix = old.clone();
    old_fix["fixes"][0]["crash"] = json!({ "exit_codes": [-1] });
    old_fix["fixes"][0]["cause"] = json!("Old cause.");
    old_fix["fixes"][0]["setting"] = json!({ "name": "LARP_FRAME_GENERATION", "value": "2x" });
    assert_eq!(
        crate::report::changes(&parsed(&old_fix), "", &parsed(&new), ""),
        [
            "serial: 4 -> 5".to_owned(),
            "fix frame-generation crash: exit_codes=[-1] -> exit_codes=[-2005270523]".to_owned(),
            "fix frame-generation cause: \"Old cause.\" -> \"The graphics driver gave up.\"".to_owned(),
            "fix frame-generation remedy: setting LARP_FRAME_GENERATION=2x -> setting LARP_FRAME_GENERATION=off".to_owned(),
        ]
    );

    let mut old_order = old.clone();
    old_order["presets"]
        .as_array_mut()
        .unwrap()
        .push(low_preset());
    let mut new_order = new.clone();
    new_order["presets"]
        .as_array_mut()
        .unwrap()
        .insert(0, low_preset());
    assert_eq!(
        crate::report::changes(&parsed(&old_order), "", &parsed(&new_order), ""),
        [
            "serial: 4 -> 5".to_owned(),
            "preset order: [balanced, low] -> [low, balanced]".to_owned(),
        ]
    );
    let mut old_fix_order = old.clone();
    old_fix_order["fixes"].as_array_mut().unwrap().push(json!({
        "id": "second-fix",
        "crash": { "exit_codes": [-1] },
        "cause": "A cause.",
        "step": "A step.",
    }));
    let mut new_fix_order = new.clone();
    new_fix_order["fixes"].as_array_mut().unwrap().insert(
        0,
        json!({
            "id": "second-fix",
            "crash": { "exit_codes": [-1] },
            "cause": "A cause.",
            "step": "A step.",
        }),
    );
    assert_eq!(
        crate::report::changes(&parsed(&old_fix_order), "", &parsed(&new_fix_order), ""),
        [
            "serial: 4 -> 5".to_owned(),
            "fix order: [frame-generation, second-fix] -> [second-fix, frame-generation]"
                .to_owned(),
        ]
    );
    assert_eq!(
        crate::report::changes(&parsed(&old), "", &parsed(&new), "ABC"),
        [
            "serial: 4 -> 5".to_owned(),
            "next_key: \"\" -> \"ABC\"".to_owned(),
        ]
    );
}

#[test]
fn builds_and_mods_are_reported_with_their_fields() {
    let zip_address = "https://files.example/files/trainer.zip";
    let dll_address = "https://files.example/files/trainer.dll";
    let (zip_sha, dll_sha) = ("aa".repeat(32), "bb".repeat(32));
    let build = |id: &str, name: &str, line: &str, systems: Value| {
        json!({
            "id": id,
            "name": name,
            "line": line,
            "repository": format!("https://github.com/maker/{id}"),
            "executable": format!("bin/{id}.exe"),
            "systems": systems,
        })
    };
    let mut fast = build("fast", "Fast build", "Made for speed.", json!(["linux"]));
    fast["not_makers"] = json!(["amd"]);
    let slow = build("slow", "Slow build", "Slower.", json!(["windows"]));
    let mut zip = file_value(zip_address, 11, &zip_sha, "zip");
    zip["installed"] = json!(["Trainer/trainer.asi"]);
    let trainer = json!({
        "id": "trainer",
        "name": "Trainer",
        "line": "Spawns cars.",
        "licence": "MIT",
        "credits": "Old credits.",
        "files": [zip],
    });
    let mut old = measured_before();
    old["builds"] = json!([fast, slow]);
    old["mods"] = json!([trainer]);

    let mut new = old.clone();
    new["serial"] = json!(5);
    let fast = &mut new["builds"][0];
    fast["repository"] = json!("https://git.forge.example/maker/fast");
    fast["makers"] = json!(["amd"]);
    fast.as_object_mut().unwrap().remove("not_makers");
    let everyone = build(
        "everyone",
        "Everyone's build",
        "For every card.",
        json!(["linux", "windows", "macos"]),
    );
    new["builds"] = json!([new["builds"][0], everyone]);
    let trainer = &mut new["mods"][0];
    trainer["licence"] = json!("GPL-3.0-or-later");
    trainer["credits"] = json!("Made by the trainer's makers.");
    trainer["files"][0]["installed"] = json!(["Trainer/trainer.asi", "Trainer/trainer.ini"]);
    let mut dll = file_value(dll_address, 22, &dll_sha, "plain");
    dll["installed"] = json!(["menu.dll"]);
    new["mods"].as_array_mut().unwrap().push(json!({
        "id": "menu",
        "name": "Menu",
        "line": "Opens a menu in the game.",
        "licence": "MIT",
        "credits": "Thanks to the menu's makers.",
        "files": [dll],
    }));

    let zip_text = file_text(zip_address, 11, &zip_sha, "zip");
    let dll_text = file_text(dll_address, 22, &dll_sha, "plain");
    let old_files = format!("[{zip_text} installed [\"Trainer/trainer.asi\"]]");
    assert_eq!(
        crate::report::changes(&parsed(&old), "", &parsed(&new), ""),
        [
            "serial: 4 -> 5".to_owned(),
            "build fast repository: https://github.com/maker/fast -> https://git.forge.example/maker/fast".to_owned(),
            "build fast makers: [] -> [amd]".to_owned(),
            "build fast not_makers: [amd] -> []".to_owned(),
            "build slow: removed (name \"Slow build\", line \"Slower.\", repository https://github.com/maker/slow, executable \"bin/slow.exe\", systems [windows], makers [], not_makers [])".to_owned(),
            "build everyone: added (name \"Everyone's build\", line \"For every card.\", repository https://github.com/maker/everyone, executable \"bin/everyone.exe\", systems [linux, windows, macos], makers [], not_makers [])".to_owned(),
            "mod trainer licence: \"MIT\" -> \"GPL-3.0-or-later\"".to_owned(),
            "mod trainer credits: \"Old credits.\" -> \"Made by the trainer's makers.\"".to_owned(),
            format!(
                "mod trainer files: {old_files} -> [{zip_text} installed [\"Trainer/trainer.asi\", \"Trainer/trainer.ini\"]]"
            ),
            format!(
                "mod menu: added (name \"Menu\", line \"Opens a menu in the game.\", licence \"MIT\", credits \"Thanks to the menu's makers.\", files [{dll_text} installed [\"menu.dll\"]])"
            ),
        ]
    );

    let mut turned = old.clone();
    turned["serial"] = json!(5);
    turned["builds"] = json!([old["builds"][1], old["builds"][0]]);
    turned["mods"] = json!([]);
    assert_eq!(
        crate::report::changes(&parsed(&old), "", &parsed(&turned), ""),
        [
            "serial: 4 -> 5".to_owned(),
            "build order: [fast, slow] -> [slow, fast]".to_owned(),
            format!(
                "mod trainer: removed (name \"Trainer\", line \"Spawns cars.\", licence \"MIT\", credits \"Old credits.\", files {old_files})"
            ),
        ]
    );
}

#[test]
fn a_build_whose_executable_moved_is_reported_with_both_paths() {
    let build = json!({
        "id": "fast",
        "name": "Fast build",
        "line": "Made for speed.",
        "repository": "https://forge.example/maker/fast",
        "executable": "fast.exe",
        "systems": ["linux"],
    });
    let mut old = measured_before();
    old["builds"] = json!([build]);
    let mut new = old.clone();
    new["serial"] = json!(5);
    new["builds"][0]["executable"] = json!("Fast Build/bin/fast.exe");
    assert_eq!(
        crate::report::changes(&parsed(&old), "", &parsed(&new), ""),
        [
            "serial: 4 -> 5",
            "build fast executable: \"fast.exe\" -> \"Fast Build/bin/fast.exe\"",
        ]
    );
}

#[test]
fn each_change_of_archive_selection_is_reported() {
    let mut old = measured_before();
    old["builds"] = json!([{
        "id": "fast", "name": "Fast", "line": "Made for speed.",
        "repository": "https://forge.example/maker/fast", "executable": "fast.exe",
        "systems": ["linux"], "tag_prefix": "v", "archive_name": "a.zip", "archive_parts": 2,
    }]);
    let mut new = old.clone();
    new["builds"][0]["tag_prefix"] = json!("v2-");
    new["builds"][0]["archive_name"] = json!("a-{tag}.zip");
    new["builds"][0]["archive_parts"] = json!(3);
    assert_eq!(
        crate::report::changes(&parsed(&old), "", &parsed(&new), ""),
        [
            "serial: 4 -> 4",
            "build fast tag_prefix: \"v\" -> \"v2-\"",
            "build fast archive_name: \"a.zip\" -> \"a-{tag}.zip\"",
            "build fast archive_parts: 2 -> 3",
        ]
    );
}

#[test]
fn the_report_names_soon_entries_added_removed_and_changed() {
    let mut old = measured_before();
    old["soon"] = json!([
        { "id": "victory", "name": "VIctory" },
        { "id": "gone", "name": "Gone", "line": "Was here." },
    ]);
    let mut new = old.clone();
    new["serial"] = json!(5);
    new["soon"] = json!([
        { "id": "victory", "name": "VIctory", "line": "Starts soon." },
        { "id": "soon", "name": "Soon build" },
    ]);
    assert_eq!(
        crate::report::changes(&parsed(&old), "", &parsed(&new), ""),
        [
            "serial: 4 -> 5",
            "soon victory line:  -> \"Starts soon.\"",
            "soon gone: removed (name \"Gone\", line \"Was here.\")",
            "soon soon: added (name \"Soon build\")",
        ]
    );
}

#[test]
fn an_existing_temporary_file_is_left_alone() {
    let home = Scratch::new("temp-file");
    let out = home.path().join("out");
    fs::create_dir_all(&out).unwrap();
    let sentinel = out.join(".sixstar.json.tmp");
    fs::write(&sentinel, b"a person's file").unwrap();
    let server = Server::new();
    serve(&server);
    let draft_path = write_json(home.path(), "draft.json", &draft());
    let local = Local::new(&server);

    run_with(&options(&draft_path, &out), &local).expect("a list is made");
    assert_eq!(fs::read(&sentinel).unwrap(), b"a person's file");
    assert!(out.join("sixstar.json").exists());
}

#[test]
fn a_colliding_unique_temp_name_is_not_truncated() {
    let home = Scratch::new("temp-collide");
    let out = home.path().join("out");
    fs::create_dir_all(&out).unwrap();
    let test_pid = std::process::id();
    let sentinel = out.join(format!(".sixstar.json.{test_pid}.0.tmp"));
    fs::write(&sentinel, b"a person's file").unwrap();
    let server = Server::new();
    serve(&server);
    let draft_path = write_json(home.path(), "draft.json", &draft());
    let local = Local::new(&server);

    run_with(&options(&draft_path, &out), &local).expect("a list is made");
    assert_eq!(fs::read(&sentinel).unwrap(), b"a person's file");
    assert!(out.join("sixstar.json").exists());
    assert!(!out.join(format!(".sixstar.json.{test_pid}.1.tmp")).exists());
}

#[test]
fn paths_with_spaces_are_quoted_in_the_minisign_command() {
    let home = Scratch::new("report-spaces");
    let out = home.path().join("out with space");
    let server = Server::new();
    serve(&server);
    let draft_path = write_json(home.path(), "draft.json", &draft());
    let mut options = options(&draft_path, &out);
    let key = if cfg!(windows) {
        Path::new(r"C:\no such\key here\sixstar.key")
    } else {
        Path::new("/no such/key here/sixstar.key")
    };
    options.key = key.to_owned();
    let local = Local::new(&server);

    let report = run_with(&options, &local).expect("a list is made");
    let last = report
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap();
    let key_text = std::path::absolute(key).expect("an absolute key path");
    assert_eq!(
        last.trim_start(),
        format!(
            "minisign -S -s {} -m {} -x {}",
            command_word(&key_text),
            command_word(&out.join("sixstar.json")),
            command_word(&out.join("sixstar.json.minisig"))
        )
    );
    assert!(out.join("sixstar.json").exists());
}

#[test]
fn tool_never_touches_a_key_and_ends_with_one_minisign_command() {
    let home = Scratch::new("report-key");
    let out = home.path().join("out");
    let server = Server::new();
    serve(&server);
    let draft_path = write_json(home.path(), "draft.json", &draft());
    let mut options = options(&draft_path, &out);
    let key = if cfg!(windows) {
        Path::new(r"C:\no\such\key\sixstar.key")
    } else {
        Path::new("/no/such/key/sixstar.key")
    };
    options.key = key.to_owned();
    let local = Local::new(&server);

    let report = run_with(&options, &local).expect("no key is needed");
    assert_eq!(
        report
            .lines()
            .map(str::trim_start)
            .filter(|line| line.starts_with("minisign -S "))
            .count(),
        1,
        "{report}"
    );
    let last = report
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap();
    let key_text = std::path::absolute(key).expect("an absolute key path");
    assert_eq!(
        last.trim_start(),
        format!(
            "minisign -S -s {} -m {} -x {}",
            command_word(&key_text),
            command_word(&out.join("sixstar.json")),
            command_word(&out.join("sixstar.json.minisig"))
        )
    );
    assert!(!out.join("sixstar.json.minisig").exists());
    assert!(out.join("sixstar.json").exists());
    for (method, _) in server.requests() {
        assert_eq!(method, "GET");
    }
}

#[test]
fn report_lays_out_the_list_branch_for_every_host_and_pushes_nothing() {
    let home = Scratch::new("report-hosts");
    let out = home.path().join("out");
    let server = Server::new();
    serve(&server);
    let draft_path = write_json(home.path(), "draft.json", &{
        let mut value = draft();
        value["hosts"] = json!(BUILT_IN_HOSTS);
        value
    });
    let local = Local::new(&server);

    let report = run_with(&options(&draft_path, &out), &local).expect("host steps");
    let hosts = host_bases();
    for host in &hosts {
        assert!(report.contains(host), "{host} is missing from:\n{report}");
    }
    assert_eq!(
        listed_hosts(&report),
        hosts.iter().map(String::as_str).collect::<Vec<_>>()
    );
    assert!(report.contains("nothing was pushed"), "{report}");
    assert!(
        report.contains("The launcher reads them at these list addresses:"),
        "{report}"
    );
    assert!(report.contains(KEEP_HANDOVERS), "{report}");
    assert!(report.contains("sixstar.json.minisig"), "{report}");
    assert!(
        report.contains("git fetch https://github.com/cld0x67/sixstar list"),
        "{report}"
    );
    assert!(
        report.contains(&format!(
            "mkdir -p .sixstar-list-1 && mv {} {} .sixstar-list-1/",
            command_word(&out.join("sixstar.json")),
            command_word(&out.join("sixstar.json.minisig"))
        )),
        "{report}"
    );
    assert!(
        report.contains("if git rev-parse --verify -q FETCH_HEAD >/dev/null; then git switch -C list-1 FETCH_HEAD; else git switch --orphan list-1; fi && mv .sixstar-list-1/* . && rmdir .sixstar-list-1 && git add sixstar.json sixstar.json.minisig && git commit -m \"chore(list): publish serial 1\""),
        "{report}"
    );
    assert!(
        report.contains("git push https://github.com/cld0x67/sixstar list-1:list"),
        "{report}"
    );
    assert!(!out.join("sixstar.json.minisig").exists());
    for (method, _) in server.requests() {
        assert_eq!(method, "GET");
    }
}

#[test]
fn report_puts_each_of_the_four_hosts_files_where_its_address_reads_them() {
    let home = Scratch::new("report-four-hosts");
    let out = home.path().join("out");
    let server = Server::new();
    serve(&server);
    let draft_path = write_json(home.path(), "draft.json", &{
        let mut value = draft();
        value["hosts"] = json!(BUILT_IN_HOSTS);
        value
    });
    let local = Local::new(&server);

    let report = run_with(&options(&draft_path, &out), &local).expect("four hosts");
    assert_eq!(listed_hosts(&report), BUILT_IN_HOSTS.to_vec());
    for line in [
        "GitHub: branch list of https://github.com/cld0x67/sixstar, at its root",
        "gtahub: branch list of ssh://git@ssh.gtahub.st/cloudy/sixstar.git, at its root",
        "Tangled: branch list of the repository did:plc:5xv2vone2lb35c4z3i5goi36, at its root",
        "GitFlic: branch master of the project uwuclxdy/sixstar-list, at its root (branch names are ignored)",
    ] {
        assert!(report.contains(line), "{line} is missing from:\n{report}");
    }
    assert!(
        report.contains("git push https://github.com/cld0x67/sixstar list-1:list"),
        "{report}"
    );
    assert!(
        report.contains("git push ssh://git@ssh.gtahub.st/cloudy/sixstar.git list-1:list"),
        "{report}"
    );
    assert!(
        report.contains(
            "  For Tangled, push branch list-1 to branch list of the repository did:plc:5xv2vone2lb35c4z3i5goi36 with your own remote.\n"
        ),
        "{report}"
    );
    assert!(
        report.contains(
            "  For GitFlic, push branch list-1 to branch master of the project uwuclxdy/sixstar-list with your own remote.\n"
        ),
        "{report}"
    );
    assert!(!report.contains("For any other host"), "{report}");
    let commands: Vec<&str> = report
        .lines()
        .filter(|line| line.starts_with("     "))
        .collect();
    assert!(!commands.is_empty(), "{report}");
    for host in BUILT_IN_HOSTS {
        assert!(
            !commands.iter().any(|line| line.contains(host)),
            "{host} in a command: {commands:?}"
        );
    }
}

/// A host outside the four built in is told how to push the list to it, and a step names only the
/// hosts the list itself names.
#[test]
fn step_three_covers_a_host_outside_the_four_and_names_only_the_hosts_listed() {
    let home = Scratch::new("report-other-host");
    let out = home.path().join("out");
    let server = Server::new();
    serve(&server);
    let draft_path = write_json(home.path(), "draft.json", &{
        let mut value = draft();
        value["hosts"] = json!([MIRROR_HOST, TANGLED_HOST]);
        value
    });
    let local = Local::new(&server);

    let report = run_with(&options(&draft_path, &out), &local).expect("other hosts");
    let heading = "  3. Push the branch to each host the list names:\n";
    let at = report.find(heading).expect("the push step");
    let step = &report[at..];
    assert!(
        step.contains(
            "  For any other host, push branch list-1 to the branch its base reads, with your own remote.\n"
        ),
        "{report}"
    );
    assert!(
        step.contains(
            "  For Tangled, push branch list-1 to branch list of the repository did:plc:5xv2vone2lb35c4z3i5goi36 with your own remote.\n"
        ),
        "{report}"
    );
    assert!(!step.contains("GitFlic"), "{report}");
    assert!(!step.contains("git push https://github.com"), "{report}");
    assert!(
        !step.contains("git push ssh://git@ssh.gtahub.st"),
        "{report}"
    );
    assert!(!out.join("sixstar.json.minisig").exists());
}

#[test]
fn the_report_names_every_host_and_lists_its_change_without_putting_a_host_in_a_command() {
    let home = Scratch::new("report-two-hosts");
    let out = home.path().join("out");
    let server = Server::new();
    serve(&server);
    let draft_path = write_json(home.path(), "draft.json", &{
        let mut value = draft();
        value["hosts"] = json!([GITHUB_HOST, MIRROR_HOST]);
        value
    });
    let local = Local::new(&server);

    let report = run_with(&options(&draft_path, &out), &local).expect("two hosts");
    let github = report.find(GITHUB_HOST).expect("the GitHub host");
    let mirror = report.find(MIRROR_HOST).expect("the mirror host");
    assert!(github < mirror, "{report}");
    let changes = changes_of(&report);
    assert!(
        changes.contains(&format!(
            "hosts: [{}] -> [{GITHUB_HOST}, {MIRROR_HOST}]",
            BUILT_IN_HOSTS.join(", ")
        )),
        "{changes:?}"
    );
    let mut commands = 0;
    for line in report.lines().filter(|line| line.starts_with("     ")) {
        commands += 1;
        assert!(!line.contains(MIRROR_HOST), "a host in a command: {line}");
        assert!(!line.contains(GITHUB_HOST), "a host in a command: {line}");
    }
    assert!(commands > 0, "no command lines were checked:\n{report}");
    let asked: Vec<String> = server
        .requests()
        .into_iter()
        .map(|(_, path)| path)
        .collect();
    assert!(
        asked.contains(&"/github/sixstar.json".to_owned()),
        "{asked:?}"
    );
    assert!(
        asked.contains(&"/mirror/sixstar.json".to_owned()),
        "{asked:?}"
    );
    assert_eq!(
        read_json(&out.join("sixstar.json"))["hosts"],
        json!([GITHUB_HOST, MIRROR_HOST])
    );
}

#[test]
fn a_draft_without_hosts_takes_the_list_befores_hosts_or_the_four_built_in_hosts() {
    assert_eq!(crate::report::DEFAULT_HOSTS, BUILT_IN_HOSTS);

    let home = Scratch::new("report-before-host");
    let out = home.path().join("out");
    fs::create_dir_all(&out).unwrap();
    let mut old = measured_before();
    old["hosts"] = json!([MIRROR_HOST]);
    fs::write(out.join("sixstar.json"), old.to_string()).unwrap();
    let server = Server::new();
    serve(&server);
    let mut draft_value = draft();
    draft_value.as_object_mut().unwrap().remove("hosts");
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let report = run_with(&options(&draft_path, &out), &Local::new(&server))
        .expect("a hostless draft after a list naming a host");
    assert_eq!(listed_hosts(&report), [MIRROR_HOST]);

    let home = Scratch::new("report-default-host");
    let out = home.path().join("out");
    fs::create_dir_all(&out).unwrap();
    let mut old = measured_before();
    old.as_object_mut().unwrap().remove("hosts");
    fs::write(out.join("sixstar.json"), old.to_string()).unwrap();
    let server = Server::new();
    serve(&server);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let report = run_with(&options(&draft_path, &out), &Local::new(&server))
        .expect("a hostless draft with no list naming a host");
    assert_eq!(listed_hosts(&report), BUILT_IN_HOSTS.to_vec());
}

/// The hosts the report says the launcher reads the list at, in order.
fn listed_hosts(report: &str) -> Vec<&str> {
    report
        .lines()
        .skip_while(|line| *line != "  The launcher reads them at these list addresses:")
        .skip(1)
        .take_while(|line| line.starts_with("    "))
        .map(str::trim_start)
        .collect()
}

/// K-5: a change of a build's `unread` or `swaps` is named in the report.
#[test]
fn a_builds_unread_and_swaps_changes_are_named() {
    let build = |unread: Value, swaps: Value| {
        json!({
            "id": "vodka-continued",
            "name": "Vodka Continued",
            "line": "1.1.5.",
            "repository": "https://github.com/maker/vodka",
            "executable": "bin/larp.exe",
            "systems": ["windows"],
            "unread": unread,
            "swaps": swaps,
        })
    };
    let mut old = measured_before();
    old["builds"] = json!([build(
        json!(["stretch"]),
        json!({"LARP_SHARPENING": {"0.15": "0.1"}})
    )]);
    let mut new = old.clone();
    new["serial"] = json!(5);
    new["builds"] = json!([build(
        json!(["stretch", "tearing"]),
        json!({"LARP_SHARPENING": {"0.15": "0.1", "0.25": "0.2"}})
    )]);
    assert_eq!(
        crate::report::changes(&parsed(&old), "", &parsed(&new), ""),
        [
            "serial: 4 -> 5".to_owned(),
            "build vodka-continued unread: [stretch] -> [stretch, tearing]".to_owned(),
            "build vodka-continued swaps: LARP_SHARPENING {0.15 -> \"0.1\"} -> \
             LARP_SHARPENING {0.15 -> \"0.1\", 0.25 -> \"0.2\"}"
                .to_owned(),
        ]
    );
}

/// K-5: the report names a change of a build's `direct3d`.
#[test]
fn a_builds_direct3d_change_is_named() {
    let build = |direct3d: Option<&str>| {
        let mut value = json!({
            "id": "vodka-continued",
            "name": "Vodka Continued",
            "line": "1.1.5.",
            "repository": "https://github.com/maker/vodka",
            "executable": "bin/larp.exe",
            "systems": ["windows"],
        });
        if let Some(direct3d) = direct3d {
            value["direct3d"] = json!(direct3d);
        }
        value
    };
    let mut old = measured_before();
    old["builds"] = json!([build(None)]);
    let mut new = old.clone();
    new["serial"] = json!(5);
    new["builds"] = json!([build(Some("620"))]);
    assert_eq!(
        crate::report::changes(&parsed(&old), "", &parsed(&new), ""),
        [
            "serial: 4 -> 5".to_owned(),
            "build vodka-continued direct3d:  -> 620".to_owned(),
        ]
    );
}

/// K-5: the report names the adding, changing and removing of the `direct3d` component.
#[test]
fn a_direct3d_component_change_is_named() {
    let component = |version: &str, sha: &str| {
        json!({
            "version": version,
            "files": [file_value("https://files.example/direct3d.zip", 70, sha, "zip")],
        })
    };
    let first = "77".repeat(32);
    let second = "88".repeat(32);
    let mut old = measured_before();
    let mut added = old.clone();
    added["serial"] = json!(5);
    added["direct3d"] = component("620", &first);
    assert_eq!(
        crate::report::changes(&parsed(&old), "", &parsed(&added), ""),
        [
            "serial: 4 -> 5".to_owned(),
            "direct3d version:  -> \"620\"".to_owned(),
        ]
    );
    old["direct3d"] = component("620", &first);
    let mut changed = old.clone();
    changed["serial"] = json!(5);
    changed["direct3d"] = component("621", &second);
    assert_eq!(
        crate::report::changes(&parsed(&old), "", &parsed(&changed), ""),
        [
            "serial: 4 -> 5".to_owned(),
            "direct3d version: \"620\" -> \"621\"".to_owned(),
            format!(
                "direct3d file 1: {} -> {}",
                file_text("https://files.example/direct3d.zip", 70, &first, "zip"),
                file_text("https://files.example/direct3d.zip", 70, &second, "zip")
            ),
        ]
    );
    let mut gone = old.clone();
    gone["serial"] = json!(5);
    gone.as_object_mut().unwrap().remove("direct3d");
    assert_eq!(
        crate::report::changes(&parsed(&old), "", &parsed(&gone), ""),
        [
            "serial: 4 -> 5".to_owned(),
            "direct3d version: \"620\" -> ".to_owned(),
        ]
    );
}
