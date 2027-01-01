//! Lists the launcher of today would not take, refused before any download.

use std::fs;

use serde_json::{Value, json};

use crate::run_with;

use super::*;

/// Whether the expected failure text is the whole message or the start of one whose end the
/// launcher's own parser fills in (a position, a list of field names).
#[derive(Clone, Copy)]
enum Whole {
    Yes,
    Prefix,
}

type Case = (&'static str, fn(&mut Value), &'static str, Whole);

#[test]
fn a_list_the_launcher_would_not_accept_is_refused_before_any_download() {
    let home = Scratch::new("refusing");
    let cases: Vec<Case> = vec![
        (
            "format 2",
            |draft| draft["format"] = json!(2),
            "the launcher of today would not accept this list: the list has format 2: a newer launcher is needed to read it",
            Whole::Yes,
        ),
        (
            "missing sdl3",
            |draft| {
                draft.as_object_mut().unwrap().remove("sdl3");
            },
            "the launcher of today would not accept this list: the list cannot be read: missing field `sdl3`",
            Whole::Prefix,
        ),
        (
            "unknown preset setting",
            |draft| draft["presets"][0]["settings"][0]["name"] = json!("LARP_NOPE"),
            "the launcher of today would leave entries out:\npreset 1 (balanced) is left out: this launcher does not know the setting \"LARP_NOPE\"",
            Whole::Yes,
        ),
        (
            "preset needs no RAM",
            |draft| draft["presets"][0]["ram_from"] = json!(0),
            "the launcher of today would leave entries out:\npreset 1 (balanced) is left out: it needs no RAM",
            Whole::Yes,
        ),
        (
            "preset needs no cores",
            |draft| draft["presets"][0]["cores_from"] = json!(0),
            "the launcher of today would leave entries out:\npreset 1 (balanced) is left out: it needs no processor cores",
            Whole::Yes,
        ),
        (
            "preset without needs",
            |draft| {
                draft["presets"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("ram_from");
            },
            "the launcher of today would leave entries out:\npreset 1 (balanced) is left out: it does not have the form this launcher reads: missing field `ram_from`",
            Whole::Prefix,
        ),
        (
            "unknown field beside the needs",
            |draft| draft["presets"][0]["zz_new"] = json!(1),
            "the launcher of today would leave entries out:\npreset 1 (balanced) is left out: it does not have the form this launcher reads: unknown field `zz_new`",
            Whole::Prefix,
        ),
        (
            "measurement cannot be true",
            |draft| {
                draft["presets"][0]["measured"] = json!([{
                    "frames": 0, "lowest": 0, "video_memory": 1, "ram": 1,
                    "processor_load": 50, "machine": "a PC", "card": "a card", "run": "a run",
                }]);
            },
            "the launcher of today would leave entries out:\npreset 1 (balanced) is left out: the measurement on \"a PC\" cannot be true",
            Whole::Yes,
        ),
        (
            "measurement without a card",
            |draft| {
                draft["presets"][0]["measured"] = json!([{
                    "frames": 30, "lowest": 20, "video_memory": 1, "ram": 1,
                    "processor_load": 50, "machine": "a PC", "card": "", "run": "a run",
                }]);
            },
            "the launcher of today would leave entries out:\npreset 1 (balanced) is left out: the card is empty",
            Whole::Yes,
        ),
        (
            "unknown field in a measurement",
            |draft| {
                draft["presets"][0]["measured"] = json!([{
                    "frames": 30, "lowest": 20, "video_memory": 1, "ram": 1,
                    "processor_load": 50, "machine": "a PC", "card": "a card", "run": "a run",
                    "zz_new": 1,
                }]);
            },
            "the launcher of today would leave entries out:\npreset 1 (balanced) is left out: it does not have the form this launcher reads: unknown field `zz_new`",
            Whole::Prefix,
        ),
        (
            "setting value outside the table",
            |draft| {
                draft["fixes"][0]["setting"] = json!({ "name": "LARP_FRAME_RATE", "value": "0" });
            },
            "the launcher of today would leave entries out:\nfix 1 (frame-generation) is left out: the setting LARP_FRAME_RATE does not take the value \"0\"",
            Whole::Yes,
        ),
        (
            "unknown field in crash",
            |draft| draft["fixes"][0]["crash"]["when"] = json!({ "maker": "amd" }),
            "the launcher of today would leave entries out:\nfix 1 (frame-generation) is left out: it does not have the form this launcher reads: unknown field `when`",
            Whole::Prefix,
        ),
        (
            "plain http address",
            |draft| {
                draft["larp"][0]["file"]["addresses"] = json!(["http://files.example/x.zip"]);
            },
            "the launcher of today would not accept this list: the larp entry of the list cannot be used: none of its entries can be used",
            Whole::Yes,
        ),
        (
            "bad date",
            |draft| draft["date"] = json!("2026-13-01"),
            "the launcher of today would not accept this list: the list cannot be read: \"2026-13-01\" is not a day like 2026-12-31",
            Whole::Prefix,
        ),
        (
            "bad next_key",
            |draft| draft["next_key"] = json!("not a key"),
            "the launcher of today would not accept this list: the next_key entry of the list cannot be used: \"not a key\" is not a public key",
            Whole::Yes,
        ),
        (
            "hand-typed serial",
            |draft| draft["serial"] = json!(9),
            "the draft has a serial: sixstar-list raises the serial itself",
            Whole::Yes,
        ),
        (
            "stale_after not after date",
            |draft| draft["stale_after"] = json!("2026-12-15"),
            "stale_after 2026-12-15 is not after date 2026-12-15",
            Whole::Yes,
        ),
    ];

    for (number, (name, change, expected, whole)) in cases.into_iter().enumerate() {
        let server = Server::new();
        serve(&server);
        let mut draft_value = draft();
        change(&mut draft_value);
        let draft_path = write_json(home.path(), &format!("draft-{number}.json"), &draft_value);
        let out = home.path().join(format!("out-{number}"));
        fs::create_dir_all(&out).unwrap();
        let old = before(4).to_string().into_bytes();
        fs::write(out.join("sixstar.json"), &old).unwrap();
        let local = Local::new(&server);

        let failure = run_with(&options(&draft_path, &out), &local)
            .expect_err(name)
            .to_string();
        match whole {
            Whole::Yes => assert_eq!(failure, expected, "{name}"),
            Whole::Prefix => assert!(failure.starts_with(expected), "{name}: {failure}"),
        }
        assert_eq!(fs::read(out.join("sixstar.json")).unwrap(), old, "{name}");
        assert_eq!(server.requests(), Vec::<(String, String)>::new(), "{name}");
    }
}

#[test]
fn a_list_whose_entries_would_be_left_out_is_refused_with_their_reasons() {
    let home = Scratch::new("left-out");
    let server = Server::new();
    serve(&server);
    let mut draft_value = draft();
    draft_value["presets"][0]["settings"][0]["name"] = json!("LARP_NOPE");
    draft_value["fixes"][0]["setting"] = json!({ "name": "LARP_FRAME_RATE", "value": "0" });
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let out = home.path().join("out");
    let local = Local::new(&server);

    let failure = run_with(&options(&draft_path, &out), &local)
        .expect_err("entries left out")
        .to_string();
    assert_eq!(
        failure,
        "the launcher of today would leave entries out:\n\
preset 1 (balanced) is left out: this launcher does not know the setting \"LARP_NOPE\"\n\
fix 1 (frame-generation) is left out: the setting LARP_FRAME_RATE does not take the value \"0\""
    );
    assert_eq!(server.requests(), Vec::<(String, String)>::new());
    assert!(!out.join("sixstar.json").exists());
}

/// Every list that would block less, more or other than the maker wrote is refused before it can be
/// signed; one that says different things of different versions is not.
#[test]
fn an_entry_that_drops_something_other_than_it_says_is_refused() {
    let entry = |id: &str, versions: Value| {
        json!({
            "kind": "build", "id": id, "repository": format!("https://forge.example/maker/{id}"),
            "reason": "malware", "text": "It reads your files.", "versions": versions,
        })
    };
    let with = |field: &str, value: Value| {
        let mut entry = entry("fast", json!(["v1.2"]));
        entry[field] = value;
        entry
    };
    let without = |field: &str| {
        let mut entry = entry("fast", json!(["v1.2"]));
        entry.as_object_mut().unwrap().remove(field);
        entry
    };
    let left_out = "the launcher of today would leave entries out:\ndropped";
    let listed = "dropped fast names no versions, and the list still offers that build";
    let moved = "dropped moved names no versions, and the list still offers that build";
    let twice = "dropped fast and dropped fast give the same version different texts";
    let mut same_repository = without("versions");
    same_repository["id"] = json!("moved");
    for (dropped, expected) in [
        (json!({}), left_out),
        (json!([with("kind", json!("helper"))]), left_out),
        (json!([with("reason", json!("haunted"))]), left_out),
        (json!([with("text", json!("x".repeat(301)))]), left_out),
        (json!([without("text")]), left_out),
        (json!([without("repository")]), left_out),
        (json!([with("versions", json!([]))]), left_out),
        (json!([with("versions", json!(["v1/2"]))]), left_out),
        (json!([with("zz_new", json!(1))]), left_out),
        (json!([without("versions")]), listed),
        (json!([same_repository]), moved),
        (
            json!([
                with("text", json!("Other.")),
                with("reason", json!("broken"))
            ]),
            twice,
        ),
        (
            json!([
                with("text", json!("Other.")),
                with("versions", json!(["v1.1", "v1.2"])),
            ]),
            twice,
        ),
    ] {
        let home = Scratch::new("dropped");
        let server = Server::new();
        serve(&server);
        let mut draft_value = draft();
        draft_value["builds"] = json!([{
            "id": "fast", "name": "Fast", "line": "Made for speed.",
            "repository": "https://forge.example/maker/fast", "executable": "bin/fast.exe",
            "systems": ["linux"],
        }]);
        draft_value["dropped"] = dropped.clone();
        let draft_path = write_json(home.path(), "draft.json", &draft_value);
        let out = home.path().join("out");
        let local = Local::new(&server);
        let failure = run_with(&options(&draft_path, &out), &local)
            .err()
            .unwrap_or_else(|| panic!("{dropped} was written"))
            .to_string();
        assert!(failure.starts_with(expected), "{dropped}: {failure}");
        assert!(!out.join("sixstar.json").exists(), "{dropped}");
    }

    let home = Scratch::new("dropped-good");
    let server = Server::new();
    serve(&server);
    let mut gone = entry("wide", json!([]));
    gone.as_object_mut().unwrap().remove("versions");
    let mut slower = gone.clone();
    slower["reason"] = json!("discontinued");
    slower["text"] = json!("Its maker stopped.");
    let mut harmful = gone;
    harmful["versions"] = json!(["v2"]);
    let mut draft_value = draft();
    draft_value["dropped"] = json!([harmful, slower]);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let out = home.path().join("out");
    let local = Local::new(&server);
    run_with(&options(&draft_path, &out), &local).expect("two entries for other versions");
    let written = fs::read(out.join("sixstar.json")).unwrap();
    let written: Value = serde_json::from_slice(&written).unwrap();
    assert_eq!(written["dropped"], draft_value["dropped"]);
}

#[test]
fn a_draft_whose_host_is_not_a_list_address_is_refused_before_any_request() {
    for bad in [
        "http://raw.example/list/",
        "https://raw.example/list",
        "https://user@raw.example/list/",
        "https://raw.example:8443/list/",
        "https://raw.example/list/?x=/",
        "https://gitflic.ru.example/project/uwuclxdy/sixstar-list/blob/raw?file=",
        "https://user@gitflic.ru/project/uwuclxdy/sixstar-list/blob/raw?file=",
        "https://gitflic.ru/project/uwuclxdy/sixstar-list/blob/raw?file=#",
        "https://gitflic.ru/project/uwuclxdy/sixstar-list/blob/raw?file=sixstar.json&file=",
        "https://gitflic.ru/project/uwu%2Fclxdy/sixstar-list/blob/raw?file=",
        "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&path=&ref=list",
        "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?ref=list&repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&path=",
        "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&ref=a&ref=list&path=",
    ] {
        let home = Scratch::new("bad-host");
        let server = Server::new();
        serve(&server);
        let mut draft_value = draft();
        draft_value["hosts"] = json!([bad]);
        let draft_path = write_json(home.path(), "draft.json", &draft_value);
        let out = home.path().join("out");
        let local = Local::new(&server);

        let failure = run_with(&options(&draft_path, &out), &local)
            .expect_err("a host that is not a list address")
            .to_string();
        assert_eq!(
            failure,
            format!(
                "the launcher of today would not accept this list: the hosts entry of the list cannot be used: the list host \"{bad}\" is not a plain https address ending in / or a Tangled or GitFlic list address"
            )
        );
        assert_eq!(server.requests(), Vec::<(String, String)>::new());
        assert!(!out.join("sixstar.json").exists());
    }
}

#[test]
fn every_host_is_checked_for_a_serial_already_served() {
    let home = Scratch::new("host-serial");
    let server = Server::new();
    serve(&server);
    server.put("/mirror/sixstar.json", before(1).to_string().as_bytes());
    let mut draft_value = draft();
    draft_value["hosts"] = json!([GITHUB_HOST, MIRROR_HOST]);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let out = home.path().join("out");
    let local = Local::new(&server);

    let failure = run_with(&options(&draft_path, &out), &local)
        .expect_err("a host has the new serial already")
        .to_string();
    assert_eq!(
        failure,
        "https://mirror.example/list/sixstar.json serves serial 1 already, and a launcher that took it refuses serial 1: pass --before with that list and its .minisig beside it"
    );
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
    assert!(!out.join("sixstar.json").exists());
}

#[test]
fn a_host_list_over_a_megabyte_is_checked() {
    let home = Scratch::new("host-large");
    let server = Server::new();
    serve(&server);
    let mut served = before(0);
    served["padding"] = json!("x".repeat(1_100_000));
    let text = served.to_string();
    assert!(text.len() > 1 << 20);
    server.put("/github/sixstar.json", text.as_bytes());
    let mut draft_value = draft();
    draft_value["hosts"] = json!([GITHUB_HOST]);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let out = home.path().join("out");
    let local = Local::new(&server);

    run_with(&options(&draft_path, &out), &local).expect("a host list over a megabyte");
}

#[test]
fn a_draft_whose_build_or_mod_would_be_left_out_is_refused_with_the_reasons() {
    let home = Scratch::new("offer-left-out");
    let server = Server::new();
    serve(&server);
    let mut draft_value = draft();
    draft_value["builds"] = json!([{
        "id": "fast",
        "name": "Fast build",
        "line": "A larp fork made for speed.",
        "repository": "http://github.com/maker/fast",
        "executable": "bin/fast.exe",
        "systems": ["linux"],
    }]);
    draft_value["mods"] = json!([{
        "id": "trainer",
        "name": "Trainer",
        "line": "Spawns cars and changes the weather.",
        "licence": "GPL-3.0-or-later",
        "files": [{
            "addresses": [format!("https://files.example{PROTON_PATH}")],
            "kind": "zip",
            "installed": ["trainer.asi"],
        }],
    }]);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let out = home.path().join("out");
    let local = Local::new(&server);

    let failure = run_with(&options(&draft_path, &out), &local)
        .expect_err("a build and a mod left out")
        .to_string();
    let (build, curated) = failure
        .split_once("\nmod 1 (trainer) is left out: ")
        .expect("the mod's reason on a line of its own");
    assert_eq!(
        build,
        "the launcher of today would leave entries out:\n\
build 1 (fast) is left out: the repository \"http://github.com/maker/fast\" is not an https address like https://host/owner/name"
    );
    let missing = "it does not have the form this launcher reads: missing field `credits`";
    assert!(curated.starts_with(missing), "{curated}");
    assert_eq!(server.requests(), Vec::<(String, String)>::new());
    assert!(!out.join("sixstar.json").exists());
}

#[test]
fn a_draft_with_a_wrong_soon_entry_is_refused_with_its_reason() {
    let home = Scratch::new("soon-left-out");
    let server = Server::new();
    serve(&server);
    let mut draft_value = draft();
    draft_value["soon"] = json!([
        { "id": "victory", "name": "VIctory" },
        { "id": "bad id", "name": "Bad" },
    ]);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let out = home.path().join("out");
    let local = Local::new(&server);
    let failure = run_with(&options(&draft_path, &out), &local)
        .expect_err("a soon entry left out")
        .to_string();
    assert_eq!(
        failure,
        "the launcher of today would leave entries out:\n\
soon 2 is left out: the id \"bad id\" is not a plain word"
    );
    assert!(!out.join("sixstar.json").exists());
}

#[test]
fn a_list_before_that_cannot_be_read_is_refused_before_any_download() {
    let home = Scratch::new("before");
    let server = Server::new();
    serve(&server);
    let draft_path = write_json(home.path(), "draft.json", &draft());
    let out = home.path().join("out");
    fs::create_dir_all(&out).unwrap();
    fs::write(out.join("sixstar.json"), "{ not json").unwrap();
    let local = Local::new(&server);

    let failure = run_with(&options(&draft_path, &out), &local)
        .expect_err("an unreadable list before")
        .to_string();
    assert!(
        failure.starts_with(&format!(
            "the list before {} would not be accepted: ",
            out.join("sixstar.json").display()
        )),
        "{failure}"
    );
    assert!(failure.contains("the list cannot be read"), "{failure}");
    assert_eq!(server.requests(), Vec::<(String, String)>::new());
    assert_eq!(fs::read(out.join("sixstar.json")).unwrap(), b"{ not json");
}

#[test]
fn an_explicit_list_before_that_is_missing_is_named_in_the_error() {
    let home = Scratch::new("before-missing");
    let server = Server::new();
    serve(&server);
    let draft_path = write_json(home.path(), "draft.json", &draft());
    let out = home.path().join("out");
    let missing = home.path().join("no-such-before.json");
    let mut options = options(&draft_path, &out);
    options.before = Some(missing.clone());
    let local = Local::new(&server);

    let failure = run_with(&options, &local)
        .expect_err("a missing list before")
        .to_string();
    assert!(
        failure.starts_with(&format!(
            "cannot read the list before {}: ",
            missing.display()
        )),
        "{failure}"
    );
    assert_eq!(server.requests(), Vec::<(String, String)>::new());
}

#[test]
fn a_list_before_with_the_highest_serial_cannot_be_raised() {
    let home = Scratch::new("serial-full");
    let server = Server::new();
    serve(&server);
    let draft_path = write_json(home.path(), "draft.json", &draft());
    let out = home.path().join("out");
    fs::create_dir_all(&out).unwrap();
    fs::write(out.join("sixstar.json"), before(u64::MAX).to_string()).unwrap();
    let local = Local::new(&server);

    let failure = run_with(&options(&draft_path, &out), &local)
        .expect_err("no serial above the highest")
        .to_string();
    assert_eq!(
        failure,
        "the list before has the highest serial; no newer list can follow it"
    );
    assert_eq!(server.requests(), Vec::<(String, String)>::new());
}

#[test]
fn a_file_with_no_address_is_refused_by_the_launcher_before_downloading() {
    let home = Scratch::new("no-address");
    let server = Server::new();
    serve(&server);
    let mut draft_value = draft();
    draft_value["launcher"]["files"][0]["file"]["addresses"] = json!([]);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let out = home.path().join("out");
    let local = Local::new(&server);

    let failure = run_with(&options(&draft_path, &out), &local)
        .expect_err("no address")
        .to_string();
    assert_eq!(
        failure,
        "the launcher of today would leave entries out:\nlauncher file 1 is left out: a file has no address"
    );
    assert_eq!(server.requests(), Vec::<(String, String)>::new());
}

#[test]
fn a_list_larger_than_the_launchers_limit_is_refused_before_any_download() {
    let home = Scratch::new("too-large");
    let server = Server::new();
    serve(&server);
    let mut draft_value = draft();
    draft_value["blob"] = json!("x".repeat(LIMIT + 10_000));
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let out = home.path().join("out");
    let local = Local::new(&server);

    let failure = run_with(&options(&draft_path, &out), &local)
        .expect_err("a list over the launcher's limit")
        .to_string();
    assert!(failure.starts_with("the list is "), "{failure}");
    assert!(
        failure.contains(&format!("larger than the launcher's {LIMIT} bytes")),
        "{failure}"
    );
    assert_eq!(server.requests(), Vec::<(String, String)>::new());
    assert!(!out.join("sixstar.json").exists());
}

#[test]
fn malformed_draft_json_and_a_non_object_are_refused() {
    let home = Scratch::new("malformed-draft");
    let server = Server::new();
    serve(&server);
    let out = home.path().join("out");
    let local = Local::new(&server);

    let bad = home.path().join("bad.json");
    fs::write(&bad, b"{ not json").unwrap();
    let failure = run_with(&options(&bad, &out), &local)
        .expect_err("not JSON")
        .to_string();
    assert!(failure.starts_with("the draft is not JSON: "), "{failure}");

    let array = home.path().join("array.json");
    fs::write(&array, b"[]").unwrap();
    let failure = run_with(&options(&array, &out), &local)
        .expect_err("not an object")
        .to_string();
    assert_eq!(failure, "the draft is not a JSON object");
    assert_eq!(server.requests(), Vec::<(String, String)>::new());
}

#[test]
fn an_explicit_list_before_sets_the_raised_serial_and_the_report_label() {
    let home = Scratch::new("before-explicit");
    let server = Server::new();
    serve(&server);
    let out = home.path().join("out");
    fs::create_dir_all(&out).unwrap();
    fs::write(out.join("sixstar.json"), before(4).to_string()).unwrap();
    let older = home.path().join("older.json");
    fs::write(&older, before(9).to_string()).unwrap();
    let draft_path = write_json(home.path(), "draft.json", &draft());
    let mut options = options(&draft_path, &out);
    options.before = Some(older.clone());
    let local = Local::new(&server);

    let report = run_with(&options, &local).expect("an explicit list before");

    let list = read_json(&out.join("sixstar.json"));
    assert_eq!(list["serial"], 10);
    assert_eq!(
        report.lines().next().unwrap(),
        format!("Changes against {}:", older.display())
    );
    assert!(report.contains("  serial: 9 -> 10\n"), "{report}");
}

/// The launcher's `MAX_LIST` in `src/engine/list.rs`.
const LIMIT: usize = 4 << 20;

fn provisional_size(blob_len: usize) -> usize {
    let mut root = draft();
    root["serial"] = json!(1);
    root["blob"] = json!("x".repeat(blob_len));
    let zero = "0".repeat(64);
    for pointer in [
        "/launcher/files/0/file",
        "/larp/0/file",
        "/proton/files/0",
        "/umu/files/0",
        "/sdl3/files/0",
        "/d3dcompiler/files/0",
    ] {
        let file = root.pointer_mut(pointer).expect("a fixture file");
        file["size"] = json!(1);
        file["sha256"] = json!(zero.clone());
    }
    serde_json::to_string(&root).unwrap().len()
}

#[test]
fn a_pretty_list_over_the_limit_is_refused_after_downloads() {
    let home = Scratch::new("pretty-over");
    let server = Server::new();
    serve(&server);
    let mut draft_value = draft();
    draft_value["blob"] = json!(vec![0_u8; 640_000]);
    assert!(serde_json::to_string(&draft_value).unwrap().len() < LIMIT);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let out = home.path().join("out");
    let local = Local::new(&server);

    let failure = run_with(&options(&draft_path, &out), &local)
        .expect_err("a pretty list over the limit")
        .to_string();
    assert!(failure.starts_with("the list is "), "{failure}");
    assert!(
        failure.contains(&format!("larger than the launcher's {LIMIT} bytes")),
        "{failure}"
    );
    assert_ne!(server.requests(), Vec::<(String, String)>::new());
    assert!(!out.join("sixstar.json").exists());
}

#[test]
fn a_compact_list_at_the_exact_limit_still_downloads() {
    let home = Scratch::new("boundary");
    let server = Server::new();
    serve(&server);
    let blob_len = LIMIT - provisional_size(0);
    assert_eq!(provisional_size(blob_len), LIMIT);
    let mut draft_value = draft();
    draft_value["blob"] = json!("x".repeat(blob_len));
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let out = home.path().join("out");
    let local = Local::new(&server);

    let failure = run_with(&options(&draft_path, &out), &local)
        .expect_err("the pretty list is over the limit")
        .to_string();
    assert!(
        failure.contains(&format!("larger than the launcher's {LIMIT} bytes")),
        "{failure}"
    );
    assert_ne!(server.requests(), Vec::<(String, String)>::new());
    assert!(!out.join("sixstar.json").exists());
}

fn final_pretty_size(blob_len: usize) -> usize {
    let mut root = draft();
    root["serial"] = json!(5);
    let measured = [
        ("/launcher/files/0/file", LAUNCHER_BYTES.len(), LAUNCHER_SHA),
        ("/larp/0/file", LARP_BYTES.len(), LARP_SHA),
        ("/proton/files/0", PROTON_BYTES.len(), PROTON_SHA),
        ("/umu/files/0", UMU_BYTES.len(), UMU_SHA),
        ("/sdl3/files/0", SDL3_BYTES.len(), SDL3_SHA),
        ("/d3dcompiler/files/0", CAB_BYTES.len(), CAB_SHA),
    ];
    for (pointer, size, sha) in measured {
        let file = root.pointer_mut(pointer).expect("a fixture file");
        file["size"] = json!(size);
        file["sha256"] = json!(sha);
    }
    root["blob"] = json!("x".repeat(blob_len));
    let mut text = serde_json::to_string_pretty(&root).unwrap();
    text.push('\n');
    text.len()
}

#[test]
fn a_pretty_list_at_the_exact_limit_is_accepted() {
    let home = Scratch::new("pretty-boundary");
    let server = Server::new();
    serve(&server);
    let blob_len = LIMIT - final_pretty_size(0);
    assert_eq!(final_pretty_size(blob_len), LIMIT);
    let mut draft_value = draft();
    draft_value["blob"] = json!("x".repeat(blob_len));
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let out = home.path().join("out");
    fs::create_dir_all(&out).unwrap();
    fs::write(out.join("sixstar.json"), before(4).to_string()).unwrap();
    let local = Local::new(&server);

    let report = run_with(&options(&draft_path, &out), &local)
        .expect("a list exactly at the launcher's limit");
    assert!(report.contains("serial: 4 -> 5"), "{report}");
    let written = fs::read(out.join("sixstar.json")).unwrap();
    assert_eq!(written.len(), LIMIT);
}

/// K-5: a build whose `unread` or `swaps` names a row or value the table does not take, or names
/// a row twice, is refused before any download.
#[test]
fn a_build_with_an_unknown_rule_a_bad_swap_or_a_name_twice_is_refused() {
    let cases = [
        (
            "unknown name in unread",
            json!({"unread": ["LARP_NOPE"]}),
            "build fast: unread names an unknown setting \"LARP_NOPE\"",
        ),
        (
            "name twice in unread",
            json!({"unread": ["stretch", "stretch"]}),
            "build fast: unread names \"stretch\" twice",
        ),
        (
            "unknown name in swaps",
            json!({"swaps": {"LARP_NOPE": {"0.15": "0.1"}}}),
            "build fast: swaps names an unknown setting \"LARP_NOPE\"",
        ),
        (
            "swap value not taken",
            json!({"swaps": {"LARP_SHARPENING": {"0.99": "0.1"}}}),
            "build fast: the table does not take LARP_SHARPENING = \"0.99\"",
        ),
        (
            "swap target not taken",
            json!({"swaps": {"LARP_SHARPENING": {"0.15": "9.99"}}}),
            "build fast: the table does not take LARP_SHARPENING = \"9.99\"",
        ),
        (
            "swap to itself",
            json!({"swaps": {"LARP_SHARPENING": {"0.15": "0.15"}}}),
            "build fast: LARP_SHARPENING swaps \"0.15\" to itself",
        ),
    ];
    for (label, rules, expected) in cases {
        let home = Scratch::new("build-rules");
        let server = Server::new();
        serve(&server);
        let mut draft_value = draft();
        let mut build = json!({
            "id": "fast",
            "name": "Fast build",
            "line": "A larp fork made for speed.",
            "repository": "https://github.com/maker/fast",
            "executable": "bin/fast.exe",
            "systems": ["linux"],
        });
        for (key, value) in rules.as_object().unwrap() {
            build[key] = value.clone();
        }
        draft_value["builds"] = json!([build]);
        let draft_path = write_json(home.path(), "draft.json", &draft_value);
        let out = home.path().join("out");
        let local = Local::new(&server);
        let failure = run_with(&options(&draft_path, &out), &local)
            .expect_err(label)
            .to_string();
        assert_eq!(
            failure,
            format!("the draft cannot be used: {expected}"),
            "{label}"
        );
        assert_eq!(server.requests(), Vec::<(String, String)>::new(), "{label}");
    }
}

/// K-5: a build whose `direct3d` the list does not hold in exactly that version is refused before
/// any download; one the list holds in that version is written.
#[test]
fn a_build_whose_direct3d_the_list_does_not_hold_is_refused() {
    let component = |version: &str| {
        json!({
            "version": version,
            "files": [{
                "addresses": ["https://files.example/direct3d.zip"],
                "kind": "zip",
            }],
        })
    };
    let build = json!({
        "id": "fast",
        "name": "Fast build",
        "line": "A larp fork made for speed.",
        "repository": "https://github.com/maker/fast",
        "executable": "bin/fast.exe",
        "systems": ["windows"],
        "direct3d": "620",
    });
    let refusal = "the draft cannot be used: build fast: the list holds no direct3d \"620\"";
    for (label, held) in [
        ("no component", None),
        ("another version", Some(component("621"))),
    ] {
        let home = Scratch::new("build-direct3d");
        let server = Server::new();
        serve(&server);
        let mut draft_value = draft();
        draft_value["builds"] = json!([build.clone()]);
        if let Some(held) = held {
            draft_value["direct3d"] = held;
        }
        let draft_path = write_json(home.path(), "draft.json", &draft_value);
        let out = home.path().join("out");
        let local = Local::new(&server);
        let failure = run_with(&options(&draft_path, &out), &local)
            .expect_err(label)
            .to_string();
        assert_eq!(failure, refusal, "{label}");
        assert_eq!(server.requests(), Vec::<(String, String)>::new(), "{label}");
    }
    let home = Scratch::new("build-direct3d-held");
    let server = Server::new();
    serve(&server);
    server.put("/direct3d.zip", b"PK zip");
    let mut draft_value = draft();
    draft_value["builds"] = json!([build]);
    draft_value["direct3d"] = component("620");
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let out = home.path().join("out");
    let local = Local::new(&server);
    run_with(&options(&draft_path, &out), &local).expect("the list holds direct3d 620");
    assert_eq!(
        read_json(&out.join("sixstar.json"))["direct3d"]["version"],
        "620"
    );
}
