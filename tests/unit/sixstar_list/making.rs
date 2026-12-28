//! What a good draft becomes, and what the downloads must prove.

use std::fs;

use serde_json::{Value, json};

use crate::run_with;

use super::*;

type Outcome = (Result<String, String>, Vec<u8>, Vec<(String, String)>);

fn assert_file(entry: &Value, body: &[u8], sha: &str, kind: &str, address: &str) {
    assert_eq!(entry["size"], json!(body.len()), "size of {address}");
    assert_eq!(entry["sha256"], json!(sha), "sha256 of {address}");
    assert_eq!(entry["kind"], json!(kind), "kind of {address}");
    assert_eq!(
        entry["addresses"],
        json!([address]),
        "addresses of {address}"
    );
}

#[test]
fn one_draft_makes_the_list_from_downloaded_sizes_and_hashes() {
    let home = Scratch::new("making");
    let out = home.path().join("out");
    fs::create_dir_all(&out).unwrap();
    fs::write(out.join("sixstar.json"), before(4).to_string()).unwrap();

    let server = Server::new();
    serve(&server);
    let mut draft_value = draft();
    draft_value["launcher"]["files"][0]["file"]["size"] = json!(999);
    draft_value["launcher"]["files"][0]["file"]["sha256"] = json!("ff".repeat(32));
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let local = Local::new(&server);

    let report = run_with(&options(&draft_path, &out), &local).expect("a list is made");

    let list = read_json(&out.join("sixstar.json"));
    assert_eq!(list["serial"], 5);
    assert_eq!(list["date"], "2026-12-15");
    assert_eq!(list["stale_after"], "2027-03-15");
    assert_eq!(list["next_key"], "");
    assert_file(
        &list["launcher"]["files"][0]["file"],
        LAUNCHER_BYTES,
        LAUNCHER_SHA,
        "plain",
        &format!("https://files.example{LAUNCHER_PATH}"),
    );
    assert_file(
        &list["larp"][0]["file"],
        LARP_BYTES,
        LARP_SHA,
        "zip",
        &format!("https://files.example{LARP_PATH}"),
    );
    assert_file(
        &list["proton"]["files"][0],
        PROTON_BYTES,
        PROTON_SHA,
        "tar.gz",
        &format!("https://files.example{PROTON_PATH}"),
    );
    assert_file(
        &list["umu"]["files"][0],
        UMU_BYTES,
        UMU_SHA,
        "tar",
        &format!("https://files.example{UMU_PATH}"),
    );
    assert_file(
        &list["sdl3"]["files"][0],
        SDL3_BYTES,
        SDL3_SHA,
        "zip",
        &format!("https://files.example{SDL3_PATH}"),
    );
    assert_file(
        &list["d3dcompiler"]["files"][0],
        CAB_BYTES,
        CAB_SHA,
        "plain",
        &format!("https://files.example{CAB_PATH}"),
    );
    assert_eq!(list["presets"][0]["id"], "balanced");
    assert_eq!(list["fixes"][0]["id"], "frame-generation");
    assert!(report.contains("serial: 4 -> 5"), "{report}");
    assert_eq!(
        server
            .requests()
            .iter()
            .filter(|(_, path)| path == LARP_SUMS)
            .count(),
        1,
        "larp's own sums are read once"
    );
}

#[test]
fn the_first_list_raises_the_built_in_serial_and_makes_the_output_folder() {
    let home = Scratch::new("first");
    let out = home.path().join("new/out");
    let server = Server::new();
    serve(&server);
    let draft_path = write_json(home.path(), "draft.json", &draft());
    let local = Local::new(&server);

    let report = run_with(&options(&draft_path, &out), &local).expect("a first list");

    let list = read_json(&out.join("sixstar.json"));
    assert_eq!(list["serial"], 1);
    assert!(report.contains("built-in"), "{report}");
}

#[test]
fn larp_files_are_compared_with_larps_own_sums() {
    let home = Scratch::new("sums");

    let case = |label: &str, sums: Option<String>| -> Outcome {
        let server = Server::new();
        serve(&server);
        match sums {
            Some(text) => server.put(LARP_SUMS, text.as_bytes()),
            None => server.remove(LARP_SUMS),
        }
        let out = home.path().join(label);
        fs::create_dir_all(&out).unwrap();
        let old = before(4).to_string().into_bytes();
        fs::write(out.join("sixstar.json"), &old).unwrap();
        let draft_path = write_json(home.path(), &format!("{label}.json"), &draft());
        let local = Local::new(&server);
        let result =
            run_with(&options(&draft_path, &out), &local).map_err(|failure| failure.to_string());
        let kept = fs::read(out.join("sixstar.json")).unwrap();
        (
            result,
            if kept == old { Vec::new() } else { kept },
            server.requests(),
        )
    };

    let wrong = "0".repeat(64);
    let (result, kept, _) = case(
        "mismatch",
        Some(format!("{wrong}  larp-v1.3.2-linux-linux-FULL.zip\n")),
    );
    let failure = result.expect_err("a hash that differs from larp's sums");
    assert!(failure.contains("SHA256SUMS.txt"), "{failure}");
    assert!(failure.contains(&wrong), "{failure}");
    assert!(failure.contains(LARP_SHA), "{failure}");
    assert!(
        failure.contains("larp-v1.3.2-linux-linux-FULL.zip"),
        "{failure}"
    );
    assert!(kept.is_empty(), "the old list stays");

    let (result, kept, _) = case("no-row", Some(format!("{wrong}  other.zip\n")));
    let failure = result.expect_err("a file larp's sums do not name");
    assert!(failure.contains("SHA256SUMS.txt"), "{failure}");
    assert!(failure.contains("no row"), "{failure}");
    assert!(
        failure.contains("larp-v1.3.2-linux-linux-FULL.zip"),
        "{failure}"
    );
    assert!(kept.is_empty(), "the old list stays");

    let (result, kept, _) = case("no-sums", None);
    let failure = result.expect_err("no sums file at the release");
    assert!(failure.contains("SHA256SUMS.txt"), "{failure}");
    assert!(failure.contains(LARP_SUMS), "{failure}");
    assert!(failure.contains("404"), "{failure}");
    assert!(kept.is_empty(), "the old list stays");

    let (result, _, _) = case(
        "binary-row",
        Some(format!(
            "\n{LARP_SHA} *larp-v1.3.2-linux-linux-FULL.zip\r\n"
        )),
    );
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn every_larp_release_is_compared_with_its_own_sums() {
    let home = Scratch::new("sums-each");
    let windows_path = "/releases/larp/v1.3.2win/larp-v1.3.2-windows-FULL.zip";
    let windows_sums = "/releases/larp/v1.3.2win/SHA256SUMS.txt";
    let windows_bytes = b"handover-bytes";
    let windows_sha = "4e3995f5155105868164517e1f2cefb5acb6066fe806a36b24d440a816081c8f";

    let mut draft_value = draft();
    draft_value["larp"].as_array_mut().unwrap().push(json!({
        "system": "windows",
        "maker": "amd",
        "version": "v1.3.2",
        "file": entry(windows_path, "zip"),
        "shaders_compile_again": "full",
        "test_build": false,
    }));

    let run_case = |label: &str, windows_row_hash: &str| -> (Result<String, String>, Value) {
        let server = Server::new();
        serve(&server);
        server.put(windows_path, windows_bytes);
        server.put(
            windows_sums,
            format!("{windows_row_hash}  larp-v1.3.2-windows-FULL.zip\n").as_bytes(),
        );
        let out = home.path().join(label);
        let draft_path = write_json(home.path(), &format!("draft-{label}.json"), &draft_value);
        let local = Local::new(&server);
        let result =
            run_with(&options(&draft_path, &out), &local).map_err(|failure| failure.to_string());
        let written = if out.join("sixstar.json").exists() {
            read_json(&out.join("sixstar.json"))
        } else {
            Value::Null
        };
        (result, written)
    };

    let (result, written) = run_case("good", windows_sha);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(written["larp"][0]["file"]["sha256"], json!(LARP_SHA));
    assert_eq!(written["larp"][1]["file"]["sha256"], json!(windows_sha));

    let wrong = "f".repeat(64);
    let (result, _) = run_case("bad-windows", &wrong);
    let failure = result.expect_err("the windows release's own sums");
    assert!(
        failure.contains("larp-v1.3.2-windows-FULL.zip"),
        "{failure}"
    );
    assert!(failure.contains(&wrong), "{failure}");
    assert!(failure.contains(windows_sha), "{failure}");
}

#[test]
fn an_address_is_tried_in_order_and_a_failing_one_falls_through() {
    let home = Scratch::new("addresses");
    let out = home.path().join("out");
    let server = Server::new();
    serve(&server);
    let mut draft_value = draft();
    draft_value["launcher"]["files"][0]["file"]["addresses"] = json!([
        "https://files.example/missing/launcher.AppImage",
        format!("https://files.example{LAUNCHER_PATH}"),
    ]);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let local = Local::new(&server);
    let result = run_with(&options(&draft_path, &out), &local).expect("the second address answers");
    assert!(result.contains("serial"));
    let list = read_json(&out.join("sixstar.json"));
    assert_eq!(
        list["launcher"]["files"][0]["file"]["addresses"],
        json!([
            "https://files.example/missing/launcher.AppImage",
            format!("https://files.example{LAUNCHER_PATH}"),
        ])
    );
    assert_eq!(
        list["launcher"]["files"][0]["file"]["sha256"],
        json!(LAUNCHER_SHA)
    );
    let paths: Vec<_> = server
        .requests()
        .into_iter()
        .map(|(_, path)| path)
        .collect();
    assert!(
        paths.contains(&"/missing/launcher.AppImage".to_owned()),
        "{paths:?}"
    );
    assert!(paths.contains(&LAUNCHER_PATH.to_owned()), "{paths:?}");
}

#[test]
fn a_file_no_address_answers_for_refuses_the_list() {
    let home = Scratch::new("no-address");
    let out = home.path().join("out");
    fs::create_dir_all(&out).unwrap();
    let old = before(4).to_string().into_bytes();
    fs::write(out.join("sixstar.json"), &old).unwrap();
    let server = Server::new();
    serve(&server);
    let mut draft_value = draft();
    draft_value["proton"]["files"][0]["addresses"] = json!([
        "https://files.example/missing/one.tar.gz",
        "https://files.example/missing/two.tar.gz",
    ]);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let local = Local::new(&server);
    let failure = run_with(&options(&draft_path, &out), &local)
        .expect_err("no address answers")
        .to_string();
    assert!(failure.contains("missing/one.tar.gz"), "{failure}");
    assert!(failure.contains("missing/two.tar.gz"), "{failure}");
    assert!(failure.contains("404"), "{failure}");
    assert_eq!(fs::read(out.join("sixstar.json")).unwrap(), old);
}

#[test]
fn a_file_two_entries_share_is_downloaded_once() {
    let home = Scratch::new("shared");
    let out = home.path().join("out");
    let server = Server::new();
    serve(&server);
    let mut draft_value = draft();
    draft_value["larp"].as_array_mut().unwrap().push(json!({
        "system": "linux",
        "maker": "nvidia",
        "version": "v1.3.2",
        "file": entry(LARP_PATH, "zip"),
        "shaders_compile_again": "full",
        "test_build": false,
    }));
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let local = Local::new(&server);
    run_with(&options(&draft_path, &out), &local).expect("one file for two card makers");
    let list = read_json(&out.join("sixstar.json"));
    assert_eq!(list["larp"][0]["file"]["sha256"], json!(LARP_SHA));
    assert_eq!(list["larp"][1]["file"]["sha256"], json!(LARP_SHA));
    assert_eq!(
        server
            .requests()
            .iter()
            .filter(|(_, path)| path == LARP_PATH)
            .count(),
        1
    );
}

#[test]
fn a_zero_byte_file_is_refused_like_the_launcher_refuses_it() {
    let home = Scratch::new("empty");
    let out = home.path().join("out");
    let server = Server::new();
    serve(&server);
    server.put("/files/empty.zip", b"");
    let mut draft_value = draft();
    draft_value["sdl3"]["files"][0] = entry("/files/empty.zip", "zip");
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let local = Local::new(&server);
    let failure = run_with(&options(&draft_path, &out), &local)
        .expect_err("a zero-byte file")
        .to_string();
    assert!(failure.contains("would not accept this list"), "{failure}");
    assert!(failure.contains("0 bytes"), "{failure}");
    assert!(!out.join("sixstar.json").exists());
}

#[test]
fn larp_sums_are_read_from_the_address_that_served_the_file() {
    let home = Scratch::new("sums-serving-address");
    let out = home.path().join("out");
    let server = Server::new();
    serve(&server);
    let other = "/releases/other/larp-v1.3.2-linux-linux-FULL.zip";
    server.put(
        "/releases/other/SHA256SUMS.txt",
        format!("{}  other.zip\n", "1".repeat(64)).as_bytes(),
    );
    let mut draft_value = draft();
    draft_value["larp"][0]["file"]["addresses"] = json!([
        format!("https://files.example{other}"),
        format!("https://files.example{LARP_PATH}"),
    ]);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let local = Local::new(&server);

    run_with(&options(&draft_path, &out), &local).expect("the second address answers");

    let list = read_json(&out.join("sixstar.json"));
    assert_eq!(
        list["larp"][0]["file"]["addresses"],
        json!([
            format!("https://files.example{other}"),
            format!("https://files.example{LARP_PATH}"),
        ])
    );
    assert_eq!(list["larp"][0]["file"]["sha256"], json!(LARP_SHA));
    let paths: Vec<String> = server
        .requests()
        .into_iter()
        .map(|(_, path)| path)
        .collect();
    assert!(paths.contains(&LARP_SUMS.to_owned()), "{paths:?}");
    assert!(
        !paths.contains(&"/releases/other/SHA256SUMS.txt".to_owned()),
        "{paths:?}"
    );
}

#[test]
fn a_larp_whose_official_address_is_missing_is_checked_with_the_address_that_served_it() {
    let home = Scratch::new("larp-served-sums");
    let out = home.path().join("out");
    let server = Server::new();
    serve(&server);
    let missing = format!("{GITHUB_HOST}absent-larp.zip");
    let served = format!("https://files.example{LARP_PATH}");
    let mut draft_value = draft();
    draft_value["larp"][0]["file"]["addresses"] = json!([missing, served]);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let local = Local::new(&server);

    run_with(&options(&draft_path, &out), &local).expect("the second address serves the file");

    let list = read_json(&out.join("sixstar.json"));
    assert_eq!(
        list["larp"][0]["file"]["addresses"],
        json!([missing, served])
    );
    let paths: Vec<String> = server
        .requests()
        .into_iter()
        .map(|(_, path)| path)
        .collect();
    assert!(
        paths.contains(&"/github/absent-larp.zip".to_owned()),
        "{paths:?}"
    );
    assert!(paths.contains(&LARP_PATH.to_owned()), "{paths:?}");
    assert!(paths.contains(&LARP_SUMS.to_owned()), "{paths:?}");
    assert!(
        !paths.contains(&"/github/SHA256SUMS.txt".to_owned()),
        "{paths:?}"
    );
}

#[test]
fn a_larp_sums_file_missing_at_one_serving_address_is_found_at_the_other() {
    let home = Scratch::new("larp-sums-one-missing");
    let out = home.path().join("out");
    let server = Server::new();
    serve(&server);
    let one = "/releases/one/larp-v1.3.2-linux-linux-FULL.zip";
    let two = "/releases/two/larp-v1.3.2-linux-linux-FULL.zip";
    let two_sums = "/releases/two/SHA256SUMS.txt";
    server.put(one, LARP_BYTES);
    server.put(two, LARP_BYTES);
    server.put(
        two_sums,
        format!(
            "{}  larp-v1.3.2-linux-linux-FULL.zip\n",
            LARP_SHA.to_uppercase()
        )
        .as_bytes(),
    );
    let mut draft_value = draft();
    draft_value["larp"][0]["file"]["addresses"] = json!([
        format!("https://files.example{one}"),
        format!("https://files.example{two}"),
    ]);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let local = Local::new(&server);

    run_with(&options(&draft_path, &out), &local).expect("the second folder has the sums");

    let paths: Vec<String> = server
        .requests()
        .into_iter()
        .map(|(_, path)| path)
        .collect();
    assert!(
        paths.contains(&"/releases/one/SHA256SUMS.txt".to_owned()),
        "{paths:?}"
    );
    assert!(paths.contains(&two_sums.to_owned()), "{paths:?}");
}

#[test]
fn an_sdl_fallback_must_serve_the_same_file() {
    let home = Scratch::new("sdl-fallback");
    let server = Server::new();
    serve(&server);
    server.put("/files/SDL3-other.zip", b"sdl3-byteZ");
    assert_eq!(b"sdl3-byteZ".len(), SDL3_BYTES.len());
    let mut draft_value = draft();
    draft_value["sdl3"]["files"][0]["addresses"] = json!([
        format!("https://files.example{SDL3_PATH}"),
        "https://files.example/files/SDL3-other.zip".to_owned(),
    ]);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let out = home.path().join("out");
    let local = Local::new(&server);

    let failure = run_with(&options(&draft_path, &out), &local)
        .expect_err("the fallback serves other bytes")
        .to_string();
    assert_eq!(
        failure,
        format!(
            "https://files.example/files/SDL3-other.zip serves another file than https://files.example{SDL3_PATH}: a launcher that falls back to it would refuse the file"
        )
    );
    assert!(!out.join("sixstar.json").exists());

    server.put("/files/SDL3-other.zip", SDL3_BYTES);
    let out = home.path().join("out-same");
    run_with(&options(&draft_path, &out), &local).expect("the fallback matches");
    let list = read_json(&out.join("sixstar.json"));
    assert_eq!(
        list["sdl3"]["files"][0]["addresses"],
        json!([
            format!("https://files.example{SDL3_PATH}"),
            "https://files.example/files/SDL3-other.zip".to_owned(),
        ])
    );
    assert_eq!(list["sdl3"]["files"][0]["sha256"], json!(SDL3_SHA));
}

#[test]
fn addresses_that_serve_different_files_are_refused() {
    let home = Scratch::new("addresses-differ");
    let out = home.path().join("out");
    let server = Server::new();
    serve(&server);
    let other = b"launcher-BYTES";
    assert_eq!(
        other.len(),
        LAUNCHER_BYTES.len(),
        "only the SHA-256 tells them apart"
    );
    server.put("/files/second.zip", other);
    let mut draft_value = draft();
    draft_value["launcher"]["files"][0]["file"]["addresses"] = json!([
        format!("https://files.example{LAUNCHER_PATH}"),
        "https://files.example/files/second.zip".to_owned(),
    ]);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let local = Local::new(&server);

    let failure = run_with(&options(&draft_path, &out), &local)
        .expect_err("two addresses with two files")
        .to_string();

    assert_eq!(
        failure,
        format!(
            "https://files.example/files/second.zip serves another file than https://files.example{LAUNCHER_PATH}: a launcher that falls back to it would refuse the file"
        )
    );
    assert!(!out.join("sixstar.json").exists());
}

#[test]
fn every_address_that_answers_is_measured() {
    let home = Scratch::new("every-address");
    let out = home.path().join("out");
    let server = Server::new();
    serve(&server);
    server.put("/files/second.AppImage", LAUNCHER_BYTES);
    let mut draft_value = draft();
    draft_value["launcher"]["files"][0]["file"]["addresses"] = json!([
        format!("https://files.example{LAUNCHER_PATH}"),
        "https://files.example/files/second.AppImage".to_owned(),
    ]);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let local = Local::new(&server);

    run_with(&options(&draft_path, &out), &local).expect("two addresses with one file");

    let list = read_json(&out.join("sixstar.json"));
    assert_eq!(
        list["launcher"]["files"][0]["file"]["sha256"],
        json!(LAUNCHER_SHA)
    );
    let paths: Vec<String> = server
        .requests()
        .into_iter()
        .map(|(_, path)| path)
        .collect();
    assert!(paths.contains(&LAUNCHER_PATH.to_owned()), "{paths:?}");
    assert!(
        paths.contains(&"/files/second.AppImage".to_owned()),
        "{paths:?}"
    );
}

#[test]
fn a_huge_sums_file_is_refused() {
    let home = Scratch::new("huge-sums");
    let out = home.path().join("out");
    let server = Server::new();
    serve(&server);
    server.put(LARP_SUMS, &vec![b'a'; (1 << 20) + 1]);
    let draft_path = write_json(home.path(), "draft.json", &draft());
    let local = Local::new(&server);

    let failure = run_with(&options(&draft_path, &out), &local)
        .expect_err("a sums file over the text limit")
        .to_string();
    assert!(failure.contains("SHA256SUMS.txt"), "{failure}");
    assert!(failure.contains("larger than 1048576 bytes"), "{failure}");
    assert!(!out.join("sixstar.json").exists());
}

#[test]
fn a_sums_row_whose_hash_is_not_a_sha256_is_not_printed() {
    let home = Scratch::new("bad-sums-hash");
    let escape = char::from(27);
    let bell = char::from(7);
    let cases = [
        format!("{escape}[31mBADSHA{escape}[0m{bell}"),
        "abc".to_owned(),
        "g".repeat(64),
    ];
    let expected = format!(
        "larp's SHA256SUMS.txt at https://files.example{LARP_SUMS} has a row for larp-v1.3.2-linux-linux-FULL.zip that is not a SHA-256"
    );
    for (number, bad) in cases.into_iter().enumerate() {
        let server = Server::new();
        serve(&server);
        server.put(
            LARP_SUMS,
            format!("{bad}  larp-v1.3.2-linux-linux-FULL.zip\n").as_bytes(),
        );
        let out = home.path().join(format!("out-{number}"));
        let draft_path = write_json(home.path(), &format!("draft-{number}.json"), &draft());
        let local = Local::new(&server);

        let failure = run_with(&options(&draft_path, &out), &local)
            .expect_err("a hash that is not a SHA-256")
            .to_string();
        assert_eq!(failure, expected);
        assert!(!failure.contains(escape));
        assert!(!failure.contains(bell));
        assert!(!out.join("sixstar.json").exists());
    }
}

#[test]
fn a_sums_without_the_row_falls_through_to_the_next_address() {
    let home = Scratch::new("sums-fallthrough");
    let out = home.path().join("out");
    let server = Server::new();
    serve(&server);
    let one = "/releases/one/larp-v1.3.2-linux-linux-FULL.zip";
    let two = "/releases/two/larp-v1.3.2-linux-linux-FULL.zip";
    let one_sums = "/releases/one/SHA256SUMS.txt";
    let two_sums = "/releases/two/SHA256SUMS.txt";
    server.put(one, LARP_BYTES);
    server.put(two, LARP_BYTES);
    server.put(
        one_sums,
        format!("{}  other.zip\n", "1".repeat(64)).as_bytes(),
    );
    server.put(
        two_sums,
        format!(
            "{}  larp-v1.3.2-linux-linux-FULL.zip\n",
            LARP_SHA.to_uppercase()
        )
        .as_bytes(),
    );
    let mut draft_value = draft();
    draft_value["larp"][0]["file"]["addresses"] = json!([
        format!("https://files.example{one}"),
        format!("https://files.example{two}"),
    ]);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let local = Local::new(&server);

    run_with(&options(&draft_path, &out), &local).expect("the second sums has the row");

    let list = read_json(&out.join("sixstar.json"));
    assert_eq!(list["larp"][0]["file"]["sha256"], json!(LARP_SHA));
    let paths: Vec<String> = server
        .requests()
        .into_iter()
        .map(|(_, path)| path)
        .collect();
    assert!(paths.contains(&one_sums.to_owned()), "{paths:?}");
    assert!(paths.contains(&two_sums.to_owned()), "{paths:?}");
}

#[test]
fn a_redirect_is_followed_and_the_original_address_is_kept() {
    let home = Scratch::new("redirect");
    let out = home.path().join("out");
    let server = Server::new();
    serve(&server);
    server.put("/mirror/launcher.bin", LAUNCHER_BYTES);
    server.redirect(LAUNCHER_PATH, "/mirror/launcher.bin");
    server.put("/mirror/larp.bin", LARP_BYTES);
    server.redirect(LARP_PATH, "/mirror/larp.bin");
    let draft_path = write_json(home.path(), "draft.json", &draft());
    let local = Local::new(&server);

    run_with(&options(&draft_path, &out), &local).expect("a redirected list");

    let list = read_json(&out.join("sixstar.json"));
    assert_eq!(
        list["launcher"]["files"][0]["file"]["addresses"],
        json!([format!("https://files.example{LAUNCHER_PATH}")])
    );
    assert_eq!(
        list["launcher"]["files"][0]["file"]["sha256"],
        json!(LAUNCHER_SHA)
    );
    assert_eq!(
        list["larp"][0]["file"]["addresses"],
        json!([format!("https://files.example{LARP_PATH}")])
    );
    assert_eq!(list["larp"][0]["file"]["sha256"], json!(LARP_SHA));
    let paths: Vec<String> = server
        .requests()
        .into_iter()
        .map(|(_, path)| path)
        .collect();
    assert!(
        paths.contains(&"/mirror/launcher.bin".to_owned()),
        "{paths:?}"
    );
    assert!(paths.contains(&"/mirror/larp.bin".to_owned()), "{paths:?}");
}

#[test]
fn a_fetch_over_its_size_cap_is_refused() {
    let server = Server::new();
    server.put("/files/cap.bin", b"1234567890");
    let http = crate::remote::Http::new().expect("an HTTP client");
    let url = format!("http://{}/files/cap.bin", server.door());

    let failure = http.fetch_with_limit(&url, 4).expect_err("over the cap");
    assert_eq!(failure, format!("{url} is larger than 4 bytes"));

    let fetched = http.fetch_with_limit(&url, 10).expect("at the cap");
    assert_eq!(fetched.size, 10);
    assert_eq!(fetched.address, url);
}

#[test]
fn a_sums_file_at_the_exact_text_limit_is_accepted() {
    let home = Scratch::new("sums-boundary");
    let out = home.path().join("out");
    let server = Server::new();
    serve(&server);
    let limit = 1 << 20;
    let row = format!("{LARP_SHA}  larp-v1.3.2-linux-linux-FULL.zip\n");
    let padding = limit - row.len();
    let text = format!("#{}\n{row}", "a".repeat(padding - 2));
    assert_eq!(text.len(), limit);
    server.put(LARP_SUMS, text.as_bytes());
    let draft_path = write_json(home.path(), "draft.json", &draft());
    let local = Local::new(&server);

    run_with(&options(&draft_path, &out), &local).expect("sums exactly at the text limit");
    let list = read_json(&out.join("sixstar.json"));
    assert_eq!(list["larp"][0]["file"]["sha256"], json!(LARP_SHA));
}

#[test]
fn the_tool_keeps_the_launchers_file_size_limit() {
    let source = fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/engine/list/content.rs"),
    )
    .expect("the launcher's content rules");
    let marker = "const MAX_FILE: u64 = ";
    let start = source.find(marker).expect("MAX_FILE in content.rs") + marker.len();
    let end = source[start..].find(';').expect("MAX_FILE end");
    let launcher_limit: u64 = source[start..start + end]
        .replace('_', "")
        .parse()
        .expect("a whole number");
    assert_eq!(crate::remote::MAX_FILE, launcher_limit);
}

#[test]
fn draft_needs_and_measured_runs_reach_the_list() {
    let home = Scratch::new("needs");
    let out = home.path().join("out");
    fs::create_dir_all(&out).unwrap();
    let server = Server::new();
    serve(&server);
    let mut draft_value = draft();
    let preset = &mut draft_value["presets"][0];
    preset["ram_from"] = json!(24576);
    preset["cores_from"] = json!(10);
    preset["measured"] = json!([{
        "frames": 47.5, "lowest": 31.25, "video_memory": 14600, "ram": 20100,
        "processor_load": 38.5, "machine": "RX 7900 XTX, Ryzen 9 7900X",
        "card": "AMD Radeon RX 7900 XTX", "run": "balanced-night-1",
    }]);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let local = Local::new(&server);

    run_with(&options(&draft_path, &out), &local).expect("a list with needs and runs");
    let list = read_json(&out.join("sixstar.json"));
    assert_eq!(list["presets"][0], draft_value["presets"][0]);
}

const ZIP_PATH: &str = "/files/trainer.zip";
const DLL_PATH: &str = "/files/trainer.dll";
const DLL_BYTES: &[u8] = b"trainer-dll";
/// `sha256sum` of the bytes above.
const DLL_SHA: &str = "4f04e7d8808a841317ac77ace3b7a891bb42e6259a08c0635e1f19b27607bf6a";

/// The standard draft with one build and one mod of two files, served by `server`, and the mod's
/// zip bytes.
fn offering(server: &Server) -> (Value, Vec<u8>) {
    serve(server);
    let archive = zip_of(&[
        ("Trainer/trainer.asi", b"trainer-code"),
        ("Trainer/trainer.ini", b"trainer-prefs"),
    ]);
    server.put(ZIP_PATH, &archive);
    server.put(DLL_PATH, DLL_BYTES);
    let mut zip = entry(ZIP_PATH, "zip");
    zip["within"] = json!("Trainer/");
    zip["installed"] = json!(["trainer.asi", "trainer.ini"]);
    let mut dll = entry(DLL_PATH, "plain");
    dll["installed"] = json!(["trainer.dll"]);
    let mut draft_value = draft();
    // Local fetches no address of another host: a build measured here would end the test.
    draft_value["builds"] = json!([{
        "id": "fast",
        "name": "Fast build",
        "line": "A larp fork made for speed.",
        "repository": "https://github.com/maker/fast",
        "executable": "bin/fast.exe",
        "systems": ["linux", "windows"],
        "not_makers": ["amd"],
    }]);
    draft_value["mods"] = json!([{
        "id": "trainer",
        "name": "Trainer",
        "line": "Spawns cars and changes the weather.",
        "licence": "GPL-3.0-or-later",
        "credits": "Made by the trainer's makers.",
        "files": [zip, dll],
    }]);
    (draft_value, archive)
}

#[test]
fn draft_builds_pass_through_and_mod_files_are_measured() {
    let home = Scratch::new("offering");
    let out = home.path().join("out");
    let server = Server::new();
    let (draft_value, archive) = offering(&server);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let local = Local::new(&server);

    run_with(&options(&draft_path, &out), &local).expect("a list with builds and mods");

    let list = read_json(&out.join("sixstar.json"));
    assert_eq!(list["builds"], draft_value["builds"]);
    let mut measured = draft_value["mods"].clone();
    measured[0]["files"][0]["size"] = json!(archive.len());
    measured[0]["files"][0]["sha256"] = json!(sha256_hex(&archive));
    measured[0]["files"][1]["size"] = json!(DLL_BYTES.len());
    measured[0]["files"][1]["sha256"] = json!(DLL_SHA);
    assert_eq!(list["mods"], measured);
    let paths: Vec<String> = server
        .requests()
        .into_iter()
        .map(|(_, path)| path)
        .collect();
    assert!(paths.contains(&ZIP_PATH.to_owned()), "{paths:?}");
    assert!(paths.contains(&DLL_PATH.to_owned()), "{paths:?}");
    assert!(
        !paths.iter().any(|path| path.contains("maker/fast")),
        "{paths:?}"
    );
}

#[test]
fn mod_addresses_that_serve_different_files_are_refused() {
    let home = Scratch::new("mod-addresses-differ");
    let out = home.path().join("out");
    let server = Server::new();
    let (mut draft_value, archive) = offering(&server);
    let mut other = archive.clone();
    other[0] ^= 0xff;
    assert_eq!(
        other.len(),
        archive.len(),
        "only the SHA-256 tells them apart"
    );
    server.put("/files/mirror.zip", &other);
    draft_value["mods"][0]["files"][0]["addresses"] = json!([
        format!("https://files.example{ZIP_PATH}"),
        "https://files.example/files/mirror.zip".to_owned(),
    ]);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let local = Local::new(&server);

    let failure = run_with(&options(&draft_path, &out), &local)
        .expect_err("two addresses with two files")
        .to_string();

    assert_eq!(
        failure,
        format!(
            "https://files.example/files/mirror.zip serves another file than https://files.example{ZIP_PATH}: a launcher that falls back to it would refuse the file"
        )
    );
    assert!(!out.join("sixstar.json").exists());
}
