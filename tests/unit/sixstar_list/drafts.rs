//! What `sixstar-list` accepts and refuses in the mod and helper parts of a draft.

use std::fs;

use serde_json::{Value, json};

use crate::run_with;

use super::*;

const MOD_ZIP: &str = "/files/mod.zip";
const HELPER_ZIP: &str = "/files/helper.zip";

fn mod_entry(id: &str, files: &[Value]) -> Value {
    json!({
        "id": id,
        "name": "Trainer",
        "line": "Spawns cars.",
        "licence": "MIT",
        "credits": "Made by the trainer's makers.",
        "files": files,
    })
}

fn helper_entry(id: &str, files: &[Value]) -> Value {
    json!({
        "id": id,
        "name": "ViceHook",
        "licence": "MIT",
        "credits": "Made by ViceHook's makers.",
        "files": files,
    })
}

fn archive_file(path: &str, kind: &str, installed: &[&str]) -> Value {
    let mut file = entry(path, kind);
    file["installed"] = json!(installed);
    file
}

fn zip_with_symlink() -> Vec<u8> {
    use std::io::Write as _;

    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    writer
        .start_file("trainer.asi", zip::write::SimpleFileOptions::default())
        .unwrap();
    writer.write_all(b"code").unwrap();
    writer
        .add_symlink(
            "link.asi",
            "trainer.asi",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
    writer.finish().unwrap().into_inner()
}

fn tar_with(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = tar::Builder::new(Vec::new());
    for (name, bytes) in files {
        let mut header = tar::Header::new_ustar();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_mode(0o644);
        header.set_size(bytes.len() as u64);
        let fields = header.as_ustar_mut().expect("a ustar header");
        fields.name[..name.len()].copy_from_slice(name.as_bytes());
        header.set_cksum();
        archive.append(&header, *bytes).unwrap();
    }
    archive.into_inner().unwrap()
}

#[test]
fn a_backslash_zip_a_plain_asi_and_an_installed_folder_are_accepted() {
    let home = Scratch::new("draft-accepted");
    let out = home.path().join("out");
    let server = Server::new();
    serve(&server);
    let backslash = zip_of(&[("mods\\Kerosene.asi", b"below"), ("Kerosene.asi", b"top")]);
    server.put("/files/backslash.zip", &backslash);
    let folder_zip = zip_of(&[
        ("trainer.asi", b"code"),
        ("assets/x.txt", b"x"),
        ("assets/sub/y.txt", b"y"),
    ]);
    server.put("/files/folder.zip", &folder_zip);
    let within_folder = zip_of(&[
        ("mods/Kerosene.asi", b"code"),
        ("mods/assets/a.txt", b"a"),
        ("other/assets/ignored.txt", b"ignored"),
    ]);
    server.put("/files/within-folder.zip", &within_folder);
    server.put("/files/plain.asi", b"plain-code");
    let helper_archive = zip_of(&[("bin/ViceHook.dll", b"hook")]);
    server.put(HELPER_ZIP, &helper_archive);

    let mut draft_value = draft();
    draft_value["helpers"] = json!([helper_entry(
        "vicehook",
        &[json!({
            "addresses": ["https://files.example/files/helper.zip"],
            "kind": "zip",
            "within": "bin/",
            "installed": ["ViceHook.dll"],
        })]
    )]);
    let mut shared = mod_entry(
        "kerosene",
        &[json!({
            "addresses": ["https://files.example/files/backslash.zip"],
            "kind": "zip",
            "within": "mods/",
            "installed": ["Kerosene.asi"],
        })],
    );
    shared["needs"] = json!(["vicehook"]);
    draft_value["mods"] = json!([
        shared,
        mod_entry(
            "folder",
            &[
                json!({
                    "addresses": ["https://files.example/files/folder.zip"],
                    "kind": "zip",
                    "installed": ["trainer.asi", "assets/"],
                }),
                json!({
                    "addresses": ["https://files.example/files/plain.asi"],
                    "kind": "plain",
                    "installed": ["other.asi"],
                }),
            ],
        ),
        mod_entry(
            "within-folder",
            &[json!({
                "addresses": ["https://files.example/files/within-folder.zip"],
                "kind": "zip",
                "within": "mods/",
                "installed": ["Kerosene.asi", "assets/"],
            })],
        ),
    ]);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let local = Local::new(&server);

    run_with(&options(&draft_path, &out), &local).expect("the accepted draft");

    let list = read_json(&out.join("sixstar.json"));
    assert_eq!(list["helpers"][0]["files"][0]["within"], json!("bin/"));
    assert_eq!(
        list["helpers"][0]["files"][0]["installed"],
        json!(["ViceHook.dll"])
    );
    assert_eq!(
        list["helpers"][0]["files"][0]["sha256"],
        json!(sha256_hex(&helper_archive))
    );
    assert_eq!(list["mods"][0]["needs"], json!(["vicehook"]));
    assert_eq!(list["mods"][0]["files"][0]["within"], json!("mods/"));
    assert_eq!(
        list["mods"][0]["files"][0]["installed"],
        json!(["Kerosene.asi"])
    );
    assert_eq!(list["mods"][0]["files"][0]["size"], json!(backslash.len()));
    assert_eq!(
        list["mods"][0]["files"][0]["sha256"],
        json!(sha256_hex(&backslash))
    );
    assert_eq!(
        list["mods"][1]["files"][0]["installed"],
        json!(["assets/sub/y.txt", "assets/x.txt", "trainer.asi"])
    );
    assert_eq!(
        list["mods"][1]["files"][1]["installed"],
        json!(["other.asi"])
    );
    assert_eq!(
        list["mods"][2]["files"][0]["installed"],
        json!(["Kerosene.asi", "assets/a.txt"])
    );
}

/// Runs a draft with one mod file, served with `archive`, and returns the failure text.
fn refused_mod(file: &Value, archive: &[u8], server: &Server) -> (String, Vec<(String, String)>) {
    serve(server);
    server.put(MOD_ZIP, archive);
    let mut draft_value = draft();
    draft_value["mods"] = json!([mod_entry("trainer", std::slice::from_ref(file))]);
    let home = Scratch::new("draft-refused");
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let out = home.path().join("out");
    let local = Local::new(server);
    let failure = run_with(&options(&draft_path, &out), &local)
        .expect_err("a draft the tool refuses")
        .to_string();
    (failure, server.requests())
}

#[test]
fn a_draft_without_a_loadable_file_or_with_a_missing_path_is_refused_with_entry_and_path() {
    let zip = zip_of(&[("trainer.asi", b"code")]);
    let server = Server::new();
    let mut file = archive_file(MOD_ZIP, "zip", &["missing.asi"]);
    file["within"] = json!("mods/");
    let (failure, _) = refused_mod(&file, &zip, &server);
    assert_eq!(
        failure,
        "the mod 1 (trainer) names the installed path \"missing.asi\", which is not in its archive at \"mods/missing.asi\""
    );
    let file = archive_file(MOD_ZIP, "zip", &["assets/"]);
    let (failure, _) = refused_mod(&file, &zip, &server);
    assert_eq!(
        failure,
        "the mod 1 (trainer) names the folder \"assets/\", which holds no files in its archive"
    );
    let sub = zip_of(&[("Trainer/trainer.asi", b"code")]);
    let file = archive_file(MOD_ZIP, "zip", &["Trainer/trainer.asi"]);
    let (failure, _) = refused_mod(&file, &sub, &server);
    assert_eq!(
        failure,
        "the mod 1 (trainer) leaves no .dll or .asi at the top of the loading folder (installed [\"Trainer/trainer.asi\"])"
    );
    let file = archive_file(MOD_ZIP, "plain", &["readme.txt"]);
    let (failure, _) = refused_mod(&file, b"code", &server);
    assert_eq!(
        failure,
        "the mod 1 (trainer) leaves no .dll or .asi at the top of the loading folder (installed [\"readme.txt\"])"
    );
    let fresh = Server::new();
    let file = archive_file(MOD_ZIP, "plain", &["assets/"]);
    let (failure, requests) = refused_mod(&file, b"code", &fresh);
    assert_eq!(
        failure,
        "the mod 1 (trainer) names the folder \"assets/\" for a plain file, which is installed under one name"
    );
    assert!(requests.is_empty(), "{requests:?}");
}

#[test]
fn a_helper_without_a_loadable_file_is_refused_by_its_own_name() {
    let home = Scratch::new("draft-helper-refused");
    let out = home.path().join("out");
    let server = Server::new();
    serve(&server);
    server.put(HELPER_ZIP, &zip_of(&[("bin/ViceHook.dll", b"hook")]));
    let mut draft_value = draft();
    draft_value["helpers"] = json!([helper_entry(
        "vicehook",
        &[archive_file(HELPER_ZIP, "zip", &["bin/ViceHook.dll"])]
    )]);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let local = Local::new(&server);

    let failure = run_with(&options(&draft_path, &out), &local)
        .expect_err("a helper without a loadable file")
        .to_string();
    assert_eq!(
        failure,
        "the helper 1 (vicehook) leaves no .dll or .asi at the top of the loading folder (installed [\"bin/ViceHook.dll\"])"
    );
}

#[test]
fn an_archive_the_installer_would_refuse_is_refused_by_entry_and_member() {
    let good = zip_of(&[("trainer.asi", b"code")]);
    let unsafe_member = zip_of(&[("trainer.asi", b"code"), ("../evil.asi", b"evil")]);
    let unsafe_tar = tar_with(&[("trainer.asi", b"code"), ("../evil.asi", b"evil")]);
    let duplicate = zip_of(&[("trainer.asi", b"code"), ("TRAINER.ASI", b"other")]);
    let symlink = zip_with_symlink();
    let server = Server::new();
    let cases: Vec<(&[u8], &str, &str)> = vec![
        (
            &unsafe_member,
            "zip",
            "the mod 1 (trainer) cannot be used: \"../evil.asi\" is not a safe path inside the loading folder",
        ),
        (
            &unsafe_tar,
            "tar",
            "the mod 1 (trainer) cannot be used: \"../evil.asi\" is not a safe path inside the loading folder",
        ),
        (
            &duplicate,
            "zip",
            "the mod 1 (trainer) cannot be used: \"TRAINER.ASI\" appears twice in the archive",
        ),
        (
            &symlink,
            "zip",
            "the mod 1 (trainer) cannot be used: \"link.asi\" is a link or a special file",
        ),
        (
            b"not a zip",
            "zip",
            "the mod 1 (trainer) cannot be used: its archive cannot be read",
        ),
    ];
    for (archive, kind, expected) in cases {
        let mut file = archive_file(MOD_ZIP, "zip", &["trainer.asi"]);
        file["kind"] = json!(kind);
        let (failure, _) = refused_mod(&file, archive, &server);
        assert_eq!(failure, expected);
    }
    let mut file = archive_file(MOD_ZIP, "zip", &["trainer.asi"]);
    file["within"] = json!("../mods/");
    let fresh = Server::new();
    let (failure, requests) = refused_mod(&file, &good, &fresh);
    assert_eq!(
        failure,
        "the launcher of today would leave entries out:\nmod 1 (trainer) is left out: \"../mods/\" is not a plain folder inside its file, ending in /"
    );
    assert!(requests.is_empty(), "{requests:?}");
}

#[test]
fn a_mod_that_needs_a_missing_or_bad_helper_is_refused_before_download() {
    let server = Server::new();
    serve(&server);
    let home = Scratch::new("draft-needs-refused");
    let mut draft_value = draft();
    draft_value["mods"] = json!([mod_entry(
        "trainer",
        &[archive_file(MOD_ZIP, "zip", &["trainer.asi"])]
    )]);
    draft_value["mods"][0]["needs"] = json!(["vicehook"]);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let local = Local::new(&server);
    let out = home.path().join("out");
    let failure = run_with(&options(&draft_path, &out), &local)
        .expect_err("a mod needing a helper the list has not")
        .to_string();
    assert_eq!(
        failure,
        "the launcher of today would leave entries out:\nmod 1 (trainer) is left out: it needs the helper \"vicehook\", which no usable helper of the list has"
    );
    assert_eq!(server.requests(), Vec::<(String, String)>::new());
    assert!(!out.join("sixstar.json").exists());

    let mut draft_value = draft();
    draft_value["helpers"] = json!([helper_entry(
        "vicehook",
        &[archive_file(HELPER_ZIP, "zip", &["ViceHook.dll"])]
    )]);
    draft_value["helpers"][0]["files"][0]["within"] = json!("bin/");
    draft_value["helpers"][0]["files"][0]["invalid"] = json!(1);
    let draft_path = write_json(home.path(), "draft-bad-helper.json", &draft_value);
    let failure = run_with(&options(&draft_path, &out), &local)
        .expect_err("a helper with a field from the future")
        .to_string();
    assert!(
        failure.starts_with(
            "the launcher of today would leave entries out:\nhelper 1 (vicehook) is left out: it does not have the form this launcher reads: unknown field `invalid`"
        ),
        "{failure}"
    );
    assert_eq!(server.requests(), Vec::<(String, String)>::new());
}

#[test]
fn a_helper_archive_the_installer_refuses_names_the_helper() {
    let home = Scratch::new("draft-helper-archive");
    let out = home.path().join("out");
    let server = Server::new();
    serve(&server);
    server.put(HELPER_ZIP, &zip_of(&[("bin/ViceHook.dll", b"hook")]));
    let mut draft_value = draft();
    draft_value["helpers"] = json!([helper_entry(
        "vicehook",
        &[json!({
            "addresses": ["https://files.example/files/helper.zip"],
            "kind": "zip",
            "installed": ["ViceHook.dll"],
        })]
    )]);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let local = Local::new(&server);

    let failure = run_with(&options(&draft_path, &out), &local)
        .expect_err("a helper whose installed file is not in its archive")
        .to_string();
    assert_eq!(
        failure,
        "the helper 1 (vicehook) names the installed path \"ViceHook.dll\", which is not in its archive at \"ViceHook.dll\""
    );
}

#[test]
fn a_helper_and_new_fields_show_in_the_change_report() {
    let home = Scratch::new("draft-report");
    let out = home.path().join("out");
    fs::create_dir_all(&out).unwrap();
    let mut old = before(4);
    old["mods"] = json!([mod_entry(
        "trainer",
        &[json!({
            "addresses": ["https://files.example/files/old.zip"],
            "size": 10,
            "sha256": "aa".repeat(32),
            "kind": "zip",
            "installed": ["trainer.asi"],
        })]
    )]);
    old["mods"][0]["credits"] = json!("Old credits.");
    fs::write(out.join("sixstar.json"), old.to_string()).unwrap();

    let server = Server::new();
    serve(&server);
    let archive = zip_of(&[("mods/trainer.asi", b"code")]);
    server.put(MOD_ZIP, &archive);
    let helper_archive = zip_of(&[("bin/ViceHook.dll", b"hook")]);
    server.put(HELPER_ZIP, &helper_archive);
    let mut draft_value = draft();
    draft_value["helpers"] = json!([helper_entry(
        "vicehook",
        &[json!({
            "addresses": ["https://files.example/files/helper.zip"],
            "kind": "zip",
            "within": "bin/",
            "installed": ["ViceHook.dll"],
        })]
    )]);
    let mut trainer = mod_entry(
        "trainer",
        &[json!({
            "addresses": ["https://files.example/files/mod.zip"],
            "kind": "zip",
            "within": "mods/",
            "installed": ["trainer.asi"],
        })],
    );
    trainer["credits"] = json!("New credits.");
    trainer["group"] = json!("Better driving");
    trainer["maker"] = json!("Trainer Makers");
    trainer["needs"] = json!(["vicehook"]);
    draft_value["mods"] = json!([trainer]);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let local = Local::new(&server);

    let report = run_with(&options(&draft_path, &out), &local).expect("a list with a helper");
    let mod_text = format!(
        "size {} sha256 {} kind zip addresses [https://files.example/files/mod.zip]",
        archive.len(),
        sha256_hex(&archive)
    );
    let helper_text = format!(
        "size {} sha256 {} kind zip addresses [https://files.example/files/helper.zip]",
        helper_archive.len(),
        sha256_hex(&helper_archive)
    );
    let old_text = "size 10 sha256 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa kind zip addresses [https://files.example/files/old.zip]";
    for line in [
        format!(
            "helper vicehook: added (name \"ViceHook\", licence \"MIT\", credits \"Made by ViceHook's makers.\", files [{helper_text} installed [\"ViceHook.dll\"] within \"bin/\"])"
        ),
        "mod trainer credits: \"Old credits.\" -> \"New credits.\"".to_owned(),
        "mod trainer group:  -> \"Better driving\"".to_owned(),
        "mod trainer maker:  -> \"Trainer Makers\"".to_owned(),
        "mod trainer needs:  -> [vicehook]".to_owned(),
        format!(
            "mod trainer files: [{old_text} installed [\"trainer.asi\"]] -> [{mod_text} installed [\"trainer.asi\"] within \"mods/\"]"
        ),
    ] {
        assert!(report.contains(&line), "missing {line:?} in:\n{report}");
    }
}
