//! Console saves: Save Garage's larp-shaped exports and slot folders, the Xbox downloader's
//! export, and every refusal the checks name.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use sixstar::engine::saves::{ArchiveError, Destination, Kind, NamedSet, SetError, Source};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use super::{Drive, TITLE, build, resolved, saves, seed, tree, write};

const USER: &str = "saves/0009000000000001/00000000-0000-0000-0000-00007952987a";
const PLAYER: &str = "Player~333dc56ddffd8ea0";
const SETTINGS: &str = "SettingsProfileSettings~0b4e25fca06268d0";
const CONTAINER_3: &str = "SARC0003~f3a9b3e1a0576ae3";
const CONTAINER_4: &str = "SARC0004~f3a9b8e1a0577362";
const CONTAINER_15: &str = "SARC0015~f3ad35e1a05a7da0";
const DATA: &str = "Save Game Data";
const HEADER: &str = "Save Game Header";
const README: &str = "README - Save Garage.txt";

#[derive(Clone, Copy)]
struct Fixture {
    slot: &'static str,
    index: u32,
    autosave: u32,
    title: &'static str,
    checksum: u32,
    data_hash: u32,
    chain: u32,
}

fn fixture(slot: &str) -> Fixture {
    match slot {
        "SARC0003" => Fixture {
            slot: "SARC0003",
            index: 3,
            autosave: 0,
            title: "(Test) Slam Dunk",
            checksum: 0x14c7_a6b1,
            data_hash: 0x5525_f10f,
            chain: 0x0fe4_baa1,
        },
        "SARC0004" => Fixture {
            slot: "SARC0004",
            index: 4,
            autosave: 0,
            title: "(Test) Slam Dunk",
            checksum: 0xf8fa_ce71,
            data_hash: 0xe246_7efe,
            chain: 0x58b9_ed7d,
        },
        "SARC0015" => Fixture {
            slot: "SARC0015",
            index: 15,
            autosave: 0x10000,
            title: "(Autosave) Test",
            checksum: 0xaa2a_ddbd,
            data_hash: 0x6d61_f2e1,
            chain: 0x5695_0bce,
        },
        other => panic!("no fixture for {other}"),
    }
}

fn put_u32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn utf16(text: &str, out: &mut [u8]) {
    let mut at = 0;
    for unit in text.encode_utf16() {
        out[at..at + 2].copy_from_slice(&unit.to_le_bytes());
        at += 2;
    }
}

fn story_data_with(slot: &str, checksum: u32, flags: u32) -> Vec<u8> {
    let fixture = fixture(slot);
    let mut data = vec![0_u8; 0x1a0];
    data[..4].copy_from_slice(b"ASAV");
    put_u32(&mut data, 4, 2);
    put_u32(&mut data, 8, 1);
    put_u32(&mut data, 0x0c, 3);
    put_u32(&mut data, 0x10, flags);
    put_u32(&mut data, 0x14, 0x170);
    put_u32(&mut data, 0x18, 0x180);
    put_u32(&mut data, 0x1c, 0x370);
    data[0x20..0x28].copy_from_slice(&1_795_098_284_u64.to_le_bytes());
    utf16(fixture.title, &mut data[0x28..0x128]);
    let name = fixture.slot.as_bytes();
    data[0x128..0x128 + name.len()].copy_from_slice(name);
    put_u32(&mut data, 0x150, fixture.autosave);
    put_u32(&mut data, 0x154, 0x001c_a430);
    data[0x158..0x15c].copy_from_slice(&32.67_f32.to_le_bytes());
    put_u32(&mut data, 0x15c, fixture.index);
    put_u32(&mut data, 0x160, checksum);
    put_u32(&mut data, 0x168, 0x1a0);
    for (at, byte) in data[0x170..0x180].iter_mut().enumerate() {
        *byte = at as u8;
    }
    data
}

fn story_data(slot: &str) -> Vec<u8> {
    let fixture = fixture(slot);
    story_data_with(slot, fixture.checksum, 0x180)
}

fn story_header_with(slot: &str, data_hash: u32, chain: u32) -> Vec<u8> {
    let fixture = fixture(slot);
    let mut header = vec![0_u8; 296];
    put_u32(&mut header, 0, 6);
    put_u32(&mut header, 4, 0x1a0);
    put_u32(&mut header, 8, data_hash);
    header[0x10..0x18].copy_from_slice(&1_795_098_284_u64.to_le_bytes());
    put_u32(&mut header, 0x18, 0x001c_a430);
    put_u32(&mut header, 0x1c, 0x180);
    put_u32(&mut header, 0x20, 0x370);
    utf16(fixture.title, &mut header[0x24..0x124]);
    put_u32(&mut header, 0x0c, chain);
    header
}

fn story_header(slot: &str) -> Vec<u8> {
    let fixture = fixture(slot);
    story_header_with(slot, fixture.data_hash, fixture.chain)
}

fn manifest(names: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    for name in names {
        out.extend_from_slice(&(name.len() as u32).to_le_bytes());
        out.extend_from_slice(name.as_bytes());
    }
    out
}

fn container(slot: &str) -> &'static str {
    match slot {
        "SARC0003" => CONTAINER_3,
        "SARC0004" => CONTAINER_4,
        "SARC0015" => CONTAINER_15,
        other => panic!("no container for {other}"),
    }
}

fn full_story_files(slot: &str, data: &[u8], header: &[u8]) -> Vec<(String, Vec<u8>)> {
    let base = format!("{USER}/{}", container(slot));
    let list = manifest(&[slot, slot, DATA, HEADER]);
    vec![
        (format!("{base}/v1000/0"), data.to_vec()),
        (format!("{base}/v1000/1"), header.to_vec()),
        (format!("{base}/v1000/manifest"), list.clone()),
        (format!("{base}/v1000/blobs"), 2_u32.to_le_bytes().to_vec()),
        (format!("{base}/v2/0"), b"older data".to_vec()),
        (format!("{base}/v2/manifest"), list),
        (format!("{base}/v3/0"), b"no list".to_vec()),
    ]
}

fn profile_files() -> Vec<(String, Vec<u8>)> {
    let mut files = vec![
        (format!("{USER}/{PLAYER}/v41/0"), b"player profile".to_vec()),
        (
            format!("{USER}/{PLAYER}/v41/manifest"),
            manifest(&["Player", "Player", "Save Game Data"]),
        ),
        (
            format!("{USER}/{SETTINGS}/v2/0"),
            b"player settings".to_vec(),
        ),
        (
            format!("{USER}/{SETTINGS}/v2/manifest"),
            manifest(&[
                "SettingsProfileSettings",
                "SettingsProfileSettings",
                "Save Game Data",
            ]),
        ),
        ("storage/extra".into(), b"storage bytes".to_vec()),
        ("storage/nested/data".into(), vec![0, 255, 1]),
    ];
    files.extend(full_story_files(
        "SARC0003",
        &story_data("SARC0003"),
        &story_header("SARC0003"),
    ));
    files
}

fn slot_output(slot: &str, data: &[u8], header: &[u8]) -> Vec<(String, Vec<u8>)> {
    let base = format!("{USER}/{}/v1", container(slot));
    vec![
        (format!("{base}/0"), data.to_vec()),
        (format!("{base}/1"), header.to_vec()),
        (
            format!("{base}/manifest"),
            manifest(&[slot, slot, DATA, HEADER]),
        ),
    ]
}

fn zip_bytes(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in entries {
        writer
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn expected_tree(files: &[(String, Vec<u8>)]) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut out = BTreeMap::new();
    for (path, data) in files {
        let parts: Vec<&str> = path.split('/').collect();
        let mut prefix = PathBuf::new();
        for part in &parts[..parts.len().saturating_sub(1)] {
            prefix.push(part);
            out.entry(prefix.clone()).or_insert(None);
        }
        prefix.push(parts[parts.len() - 1]);
        out.insert(prefix, Some(data.clone()));
    }
    out
}

fn assert_contents(set: &NamedSet, files: &[(String, Vec<u8>)], what: &str) {
    assert_eq!(tree(&set.contents()), expected_tree(files), "{what}");
}

fn assert_work_gone(drive: &Drive) {
    assert!(
        !drive
            .folders
            .data
            .join("save-store")
            .join(TITLE)
            .join("set-work")
            .exists(),
        "the work folder stayed"
    );
}

fn import_in(drive: &Drive, input: &Path, what: &str) -> NamedSet {
    let mut state = drive.open();
    let store = saves(&mut state);
    store
        .import(input, None)
        .unwrap_or_else(|error| panic!("{what}: {error:?}"))
}

fn imports_as_zip_and_folder(
    entries: &[(String, Vec<u8>)],
    expected: &[(String, Vec<u8>)],
    what: &str,
) {
    let dir = tempfile::tempdir().unwrap();
    let root = resolved(dir.path());
    let zip = root.join("input.zip");
    let zip_data = zip_bytes(entries);
    write(&zip, &zip_data);
    let drive = Drive::new();
    seed(&drive.shared());
    let set = import_in(&drive, &zip, &format!("{what} as a zip"));
    assert_contents(&set, expected, &format!("{what} as a zip"));
    assert_eq!(fs::read(&zip).unwrap(), zip_data, "{what}: zip changed");
    assert_work_gone(&drive);

    let folder = root.join("extracted");
    for (path, data) in entries {
        write(&folder.join(path), data);
    }
    let before = tree(&folder);
    let drive = Drive::new();
    seed(&drive.shared());
    let set = import_in(&drive, &folder, &format!("{what} as a folder"));
    assert_contents(&set, expected, &format!("{what} as a folder"));
    assert_eq!(tree(&folder), before, "{what}: folder changed");
    assert_work_gone(&drive);
}

#[test]
fn the_eight_save_garage_zip_rows_import_as_zip_and_as_folder() {
    let larp_rows = [
        ("victory profile", ""),
        ("victory alone", ""),
        ("victory folder", TITLE),
        ("whiplash backup", TITLE),
        ("whiplash folder", TITLE),
        ("pcport backup", TITLE),
        ("pcport folder", TITLE),
    ];
    for (row, title) in larp_rows {
        let prefix = if title.is_empty() {
            String::new()
        } else {
            format!("{TITLE}/")
        };
        let mut entries: Vec<(String, Vec<u8>)> = profile_files()
            .into_iter()
            .map(|(path, data)| (format!("{prefix}{path}"), data))
            .collect();
        entries.push((README.into(), b"Save Garage readme".to_vec()));
        if row.contains("backup") {
            entries.push((format!("{TITLE}/crashes.log"), b"private".to_vec()));
        }
        imports_as_zip_and_folder(&entries, &profile_files(), row);
    }
    let mut xbox = vec![
        (format!("SARC0003/{DATA}"), story_data("SARC0003")),
        (format!("SARC0003/{HEADER}"), story_header("SARC0003")),
        (README.into(), b"Save Garage readme".to_vec()),
    ];
    xbox.sort_unstable_by(|one, other| one.0.cmp(&other.0));
    imports_as_zip_and_folder(
        &xbox,
        &slot_output(
            "SARC0003",
            &story_data("SARC0003"),
            &story_header("SARC0003"),
        ),
        "xbox zip",
    );
}

fn downloader_entries(prefix: &str) -> Vec<(String, Vec<u8>)> {
    vec![
        (format!("{prefix}title_metadata.json"), b"{}".to_vec()),
        (format!("{prefix}blobs.json"), b"[]".to_vec()),
        (format!("{prefix}export_manifest.json"), b"{}".to_vec()),
        (format!("{prefix}inspection_report.json"), b"{}".to_vec()),
        (format!("{prefix}manifests/0.json"), b"{}".to_vec()),
        (
            format!("{prefix}raw_atoms/00000000-0000-0000-0000-000000000000.bin"),
            story_data("SARC0003"),
        ),
        (format!("{prefix}wgs/containers.index"), b"index".to_vec()),
        (format!("{prefix}wgs/0"), b"atom".to_vec()),
        (
            format!("{prefix}reconstructed/SARC0003/{DATA}"),
            story_data("SARC0003"),
        ),
        (
            format!("{prefix}reconstructed/SARC0003/{HEADER}"),
            story_header("SARC0003"),
        ),
    ]
}

#[test]
fn the_downloader_export_imports_with_and_without_its_wrapper_folder() {
    let expected = slot_output(
        "SARC0003",
        &story_data("SARC0003"),
        &story_header("SARC0003"),
    );
    let wrapped = downloader_entries("Console Save__0000000001/");
    imports_as_zip_and_folder(&wrapped, &expected, "downloader wrapped");
    imports_as_zip_and_folder(&downloader_entries(""), &expected, "downloader bare");

    let dir = tempfile::tempdir().unwrap();
    let root = resolved(dir.path());
    let export = root.join("export");
    for (path, data) in downloader_entries("") {
        write(&export.join(path), &data);
    }
    let drive = Drive::new();
    seed(&drive.shared());
    let set = import_in(&drive, &export, "downloader export folder");
    assert_contents(&set, &expected, "downloader export folder");

    let holder = root.join("holder");
    for (path, data) in &wrapped {
        write(&holder.join(path), data);
    }
    let drive = Drive::new();
    seed(&drive.shared());
    let set = import_in(&drive, &holder, "downloader wrapper folder");
    assert_contents(&set, &expected, "downloader wrapper folder");
}

#[test]
fn bare_slot_folders_import_to_exactly_the_slot_paths() {
    let dir = tempfile::tempdir().unwrap();
    let root = resolved(dir.path());
    let three = root.join("three");
    for slot in ["SARC0003", "SARC0004", "SARC0015"] {
        write(&three.join(slot).join(DATA), &story_data(slot));
        write(&three.join(slot).join(HEADER), &story_header(slot));
    }
    let mut expected = Vec::new();
    for slot in ["SARC0003", "SARC0004", "SARC0015"] {
        expected.extend(slot_output(slot, &story_data(slot), &story_header(slot)));
    }
    let drive = Drive::new();
    seed(&drive.shared());
    let set = import_in(&drive, &three, "three slot folders");
    assert_contents(&set, &expected, "three slot folders");

    let single = root.join("one").join("SARC0003");
    write(&single.join(DATA), &story_data("SARC0003"));
    write(&single.join(HEADER), &story_header("SARC0003"));
    let drive = Drive::new();
    seed(&drive.shared());
    let set = import_in(&drive, &single, "one bare slot folder");
    assert_contents(
        &set,
        &slot_output(
            "SARC0003",
            &story_data("SARC0003"),
            &story_header("SARC0003"),
        ),
        "one bare slot folder",
    );
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "each case passes an error literal"
)]
fn expect_refusal(input: &Path, expected: ArchiveError) {
    let drive = Drive::new();
    seed(&drive.shared());
    let mut state = drive.open();
    let store = saves(&mut state);
    store.check().unwrap();
    let before = tree(&drive.folders.data);
    let result = store.import(input, None);
    match result {
        Err(SetError::Archive(error)) => assert_eq!(error, expected),
        other => panic!("expected {expected:?}, got {other:?}"),
    }
    assert_eq!(
        tree(&drive.folders.data),
        before,
        "a refusal left files behind"
    );
    assert_work_gone(&drive);
    assert_eq!(store.inspect().unwrap().named.len(), 0);
}

fn larp_slot_folder(
    base: &Path,
    name: &str,
    slot_folder: &str,
    files: &[(String, Vec<u8>)],
) -> PathBuf {
    let root = base.join(name);
    let slot = root.join(TITLE).join(USER).join(slot_folder);
    fs::create_dir_all(&slot).unwrap();
    for (relative, data) in files {
        write(&slot.join(relative), data);
    }
    root
}

fn xbox_slot_folder(
    base: &Path,
    name: &str,
    slot: &str,
    data: Option<&[u8]>,
    header: Option<&[u8]>,
) -> PathBuf {
    let root = base.join(name);
    let slot_dir = root.join(slot);
    fs::create_dir_all(&slot_dir).unwrap();
    if let Some(data) = data {
        write(&slot_dir.join(DATA), data);
    }
    if let Some(header) = header {
        write(&slot_dir.join(HEADER), header);
    }
    root
}

fn version_files(slot: &str, data: &[u8], header: &[u8]) -> Vec<(String, Vec<u8>)> {
    vec![
        ("v1/0".into(), data.to_vec()),
        ("v1/1".into(), header.to_vec()),
        ("v1/manifest".into(), manifest(&[slot, slot, DATA, HEADER])),
    ]
}

fn damaged(slot: &str) -> ArchiveError {
    ArchiveError::DamagedSlot {
        slot: slot.to_owned(),
    }
}

#[test]
fn refusals_name_their_slot_in_both_shapes_and_leave_nothing_behind() {
    let dir = tempfile::tempdir().unwrap();
    let base = resolved(dir.path());
    let data = story_data("SARC0003");
    let header = story_header("SARC0003");

    // Wrong checksum, with its Save Game Header made for the bad bytes.
    let bad_data = story_data_with("SARC0003", 0x14c7_a6b0, 0x180);
    let bad_header = story_header_with("SARC0003", 0x8795_fdc2, 0xf9d5_9091);
    expect_refusal(
        &larp_slot_folder(
            &base,
            "larp-checksum",
            CONTAINER_3,
            &version_files("SARC0003", &bad_data, &bad_header),
        ),
        damaged("SARC0003"),
    );
    expect_refusal(
        &xbox_slot_folder(
            &base,
            "xbox-checksum",
            "SARC0003",
            Some(&bad_data),
            Some(&bad_header),
        ),
        damaged("SARC0003"),
    );

    // Wrong flags, with its checksum and Save Game Header still in agreement.
    let flags_data = story_data_with("SARC0003", 0xf45c_01dc, 0x100);
    let flags_header = story_header_with("SARC0003", 0x9536_26a0, 0xd1f8_e99f);
    expect_refusal(
        &larp_slot_folder(
            &base,
            "larp-flags",
            CONTAINER_3,
            &version_files("SARC0003", &flags_data, &flags_header),
        ),
        damaged("SARC0003"),
    );
    expect_refusal(
        &xbox_slot_folder(
            &base,
            "xbox-flags",
            "SARC0003",
            Some(&flags_data),
            Some(&flags_header),
        ),
        damaged("SARC0003"),
    );

    // A wrong hash in the slot folder's name.
    expect_refusal(
        &larp_slot_folder(
            &base,
            "larp-hash",
            "SARC0003~0000000000000000",
            &version_files("SARC0003", &data, &header),
        ),
        damaged("SARC0003"),
    );

    // The list and folder name SARC0004 while the data is SARC0003.
    expect_refusal(
        &larp_slot_folder(
            &base,
            "larp-list",
            CONTAINER_4,
            &version_files("SARC0004", &data, &header),
        ),
        damaged("SARC0004"),
    );
    expect_refusal(
        &xbox_slot_folder(&base, "xbox-folder", "SARC0004", Some(&data), Some(&header)),
        damaged("SARC0004"),
    );

    // A header of another save.
    let other_header = story_header("SARC0004");
    expect_refusal(
        &larp_slot_folder(
            &base,
            "larp-header",
            CONTAINER_3,
            &version_files("SARC0003", &data, &other_header),
        ),
        damaged("SARC0003"),
    );
    expect_refusal(
        &xbox_slot_folder(
            &base,
            "xbox-header",
            "SARC0003",
            Some(&data),
            Some(&other_header),
        ),
        damaged("SARC0003"),
    );

    // An unreadable list leaves no complete version.
    expect_refusal(
        &larp_slot_folder(
            &base,
            "larp-list-broken",
            CONTAINER_3,
            &[
                ("v1/0".into(), data.clone()),
                ("v1/1".into(), header.clone()),
                ("v1/manifest".into(), b"\x08\0\0\0SARC".to_vec()),
            ],
        ),
        damaged("SARC0003"),
    );

    // Data of 0 bytes.
    expect_refusal(
        &larp_slot_folder(
            &base,
            "larp-empty-data",
            CONTAINER_3,
            &version_files("SARC0003", &[], &header),
        ),
        damaged("SARC0003"),
    );
    expect_refusal(
        &xbox_slot_folder(
            &base,
            "xbox-empty-data",
            "SARC0003",
            Some(&[]),
            Some(&header),
        ),
        damaged("SARC0003"),
    );

    // No header: the list names it but the file is absent, and Xbox has only data.
    expect_refusal(
        &larp_slot_folder(
            &base,
            "larp-no-header",
            CONTAINER_3,
            &[
                ("v1/0".into(), data.clone()),
                (
                    "v1/manifest".into(),
                    manifest(&["SARC0003", "SARC0003", DATA, HEADER]),
                ),
            ],
        ),
        damaged("SARC0003"),
    );
    expect_refusal(
        &xbox_slot_folder(&base, "xbox-no-header", "SARC0003", Some(&data), None),
        damaged("SARC0003"),
    );

    // No version folder.
    expect_refusal(
        &larp_slot_folder(&base, "larp-no-version", CONTAINER_3, &[]),
        damaged("SARC0003"),
    );
    expect_refusal(
        &xbox_slot_folder(&base, "xbox-no-version", "SARC0003", None, None),
        damaged("SARC0003"),
    );

    // No story slot in slot folders.
    let empty_downloader = base.join("no-slots");
    write(&empty_downloader.join("reconstructed/notes.txt"), b"notes");
    expect_refusal(&empty_downloader, ArchiveError::NoSaves);
    let zip = base.join("no-slots.zip");
    write(
        &zip,
        &zip_bytes(&[("reconstructed/notes.txt".into(), b"notes".to_vec())]),
    );
    expect_refusal(&zip, ArchiveError::NoSaves);
}

#[test]
fn names_of_saves_or_storage_in_another_case_beside_them_refuse_the_whole_set() {
    let dir = tempfile::tempdir().unwrap();
    let root = resolved(dir.path());
    let saves_only: Vec<(String, Vec<u8>)> = profile_files()
        .into_iter()
        .filter(|(path, _)| path.starts_with("saves/"))
        .collect();
    let mut storage = saves_only.clone();
    storage.push(("Storage/extra".into(), b"other".to_vec()));
    let mut storage_file = saves_only;
    storage_file.push(("Storage".into(), b"a file".to_vec()));
    let mut second = profile_files();
    for (path, data) in slot_output(
        "SARC0004",
        &story_data("SARC0004"),
        &story_header("SARC0004"),
    ) {
        let rest = path.strip_prefix("saves/").expect("under saves");
        second.push((format!("Saves/{rest}"), data));
    }
    // `saves` and `Saves` cannot be told apart on Windows, so the folder there holds only one.
    let cases = [
        ("storage-folder", storage, true),
        ("storage-file", storage_file, true),
        ("saves-folder", second, cfg!(not(windows))),
    ];
    for (name, entries, folder) in cases {
        let zip = root.join(format!("{name}.zip"));
        write(&zip, &zip_bytes(&entries));
        expect_refusal(&zip, ArchiveError::Unexpected);
        if folder {
            let extracted = root.join(name);
            for (path, data) in &entries {
                write(&extracted.join(path), data);
            }
            expect_refusal(&extracted, ArchiveError::Unexpected);
        }
    }
}

#[test]
fn the_highest_complete_version_is_the_one_judged() {
    let dir = tempfile::tempdir().unwrap();
    let base = resolved(dir.path());
    let data = story_data("SARC0003");
    let header = story_header("SARC0003");
    let list = manifest(&["SARC0003", "SARC0003", DATA, HEADER]);

    // A newer version without a readable list is carried, and v2 is judged and imported.
    let files = vec![
        ("v5/0".into(), data.clone()),
        ("v5/1".into(), header.clone()),
        ("v5/manifest".into(), b"\x08\0\0\0SARC".to_vec()),
        ("v2/0".into(), data.clone()),
        ("v2/1".into(), header.clone()),
        ("v2/manifest".into(), list.clone()),
    ];
    let folder = larp_slot_folder(&base, "fallback", CONTAINER_3, &files);
    let mut expected: Vec<(String, Vec<u8>)> = files
        .iter()
        .map(|(rel, bytes)| (format!("{USER}/{CONTAINER_3}/{rel}"), bytes.clone()))
        .collect();
    expected.sort_unstable_by(|one, other| one.0.cmp(&other.0));
    let drive = Drive::new();
    seed(&drive.shared());
    let set = import_in(&drive, &folder, "fallback");
    assert_contents(&set, &expected, "fallback");

    // v6 has a list and its blobs, but its blobs count does not fit: v1 is judged instead and is
    // damaged, so the slot is refused; without the count check v6 would be taken instead.
    let mut with_v6 = version_files("SARC0003", &data, &header);
    with_v6.extend([
        ("v6/0".into(), data.clone()),
        ("v6/1".into(), header.clone()),
        ("v6/manifest".into(), list.clone()),
        ("v6/blobs".into(), 3_u32.to_le_bytes().to_vec()),
    ]);
    with_v6.push((
        "v1/0".into(),
        story_data_with("SARC0003", 0x14c7_a6b0, 0x180),
    ));
    with_v6.push((
        "v1/1".into(),
        story_header_with("SARC0003", 0x8795_fdc2, 0xf9d5_9091),
    ));
    expect_refusal(
        &larp_slot_folder(&base, "blobs-count", CONTAINER_3, &with_v6),
        damaged("SARC0003"),
    );

    // The highest complete version is the one checked: a bad v2 is refused while v1 is good.
    let files = vec![
        (
            "v2/0".into(),
            story_data_with("SARC0003", 0x14c7_a6b0, 0x180),
        ),
        (
            "v2/1".into(),
            story_header_with("SARC0003", 0x8795_fdc2, 0xf9d5_9091),
        ),
        ("v2/manifest".into(), list.clone()),
        ("v1/0".into(), data),
        ("v1/1".into(), header),
        ("v1/manifest".into(), list),
    ];
    expect_refusal(
        &larp_slot_folder(&base, "highest-bad", CONTAINER_3, &files),
        damaged("SARC0003"),
    );
}

#[test]
fn ps5_saves_are_refused_with_their_own_sentence() {
    let dir = tempfile::tempdir().unwrap();
    let base = resolved(dir.path());
    let mut ps5_container = story_data("SARC0003");
    ps5_container[4] = 1;
    let single_jsav = b"JSAV\0\0\0\0\0\0\0\0".to_vec();
    let single_slayer = b"SLAYER1\0\0\0\0\0\0\0\0".to_vec();
    for (name, data) in [
        ("ps5-container", ps5_container.clone()),
        ("ps5-jsav", single_jsav.clone()),
        ("ps5-slayer", single_slayer),
    ] {
        let path = base.join(name);
        write(&path, &data);
        expect_refusal(&path, ArchiveError::Ps5);
    }
    let console = base.join("console");
    write(&console.join("dec/image/sce_sys/param.sfo"), b"PARAMS");
    write(&console.join("dec/image/SARC0003"), &single_jsav);
    expect_refusal(&console, ArchiveError::Ps5);
    let zip = base.join("console.zip");
    write(
        &zip,
        &zip_bytes(&[
            ("dec/image/sce_sys/param.sfo".into(), b"PARAMS".to_vec()),
            ("dec/image/SARC0003".into(), single_jsav),
        ]),
    );
    expect_refusal(&zip, ArchiveError::Ps5);

    let larp = larp_slot_folder(
        &base,
        "larp-ps5",
        CONTAINER_3,
        &version_files("SARC0003", &ps5_container, &story_header("SARC0003")),
    );
    expect_refusal(&larp, ArchiveError::Ps5);
    let xbox = xbox_slot_folder(&base, "xbox-ps5", "SARC0003", Some(&ps5_container), None);
    expect_refusal(&xbox, ArchiveError::Ps5);
}

fn read_zip(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut archive = ZipArchive::new(Cursor::new(bytes.to_vec())).unwrap();
    let mut entries = Vec::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).unwrap();
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().unwrap().into_owned();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        entries.push((name, data));
    }
    entries
}

#[test]
fn zips_beside_the_title_folder_import_only_when_clean() {
    let title_entries = |extra: Vec<(String, Vec<u8>)>| -> Vec<(String, Vec<u8>)> {
        let mut entries: Vec<(String, Vec<u8>)> = profile_files()
            .into_iter()
            .map(|(path, data)| (format!("{TITLE}/{path}"), data))
            .collect();
        entries.extend(extra);
        entries
    };
    let dir = tempfile::tempdir().unwrap();
    let root = resolved(dir.path());

    // A file and a folder beside the title folder are left out.
    let beside = root.join("beside.zip");
    write(
        &beside,
        &zip_bytes(&title_entries(vec![
            ("notes.txt".into(), b"mine".to_vec()),
            ("extra/other.bin".into(), vec![1, 2, 3]),
        ])),
    );
    let drive = Drive::new();
    seed(&drive.shared());
    let set = import_in(&drive, &beside, "file beside the title folder");
    assert_contents(&set, &profile_files(), "file beside the title folder");

    // A second title folder, beside and inside the title folder.
    for (name, path) in [
        ("second-beside", "0000BEEF/saves/slot"),
        ("second-inside", "0000A1B2/0000BEEF/saves/slot"),
    ] {
        let zip = root.join(format!("{name}.zip"));
        write(
            &zip,
            &zip_bytes(&title_entries(vec![(path.into(), b"x".to_vec())])),
        );
        expect_refusal(
            &zip,
            ArchiveError::WrongTitle {
                archive: "0000BEEF".into(),
                ours: TITLE.into(),
            },
        );
    }

    // A link, a device name and a path that leads out, inside and beside.
    let with_link = |name: &str| -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (path, data) in title_entries(Vec::new()) {
            writer
                .start_file(path, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(&data).unwrap();
        }
        writer
            .add_symlink(name, "/etc/passwd", SimpleFileOptions::default())
            .unwrap();
        writer.finish().unwrap().into_inner()
    };
    for (name, link) in [
        ("link-beside", "link"),
        ("link-inside", "0000A1B2/saves/link"),
    ] {
        let zip = root.join(format!("{name}.zip"));
        write(&zip, &with_link(link));
        expect_refusal(&zip, ArchiveError::Link);
    }
    for (name, path) in [
        ("device-beside", "CON"),
        ("device-inside", "0000A1B2/saves/CON"),
    ] {
        let zip = root.join(format!("{name}.zip"));
        write(
            &zip,
            &zip_bytes(&title_entries(vec![(path.into(), b"x".to_vec())])),
        );
        expect_refusal(&zip, ArchiveError::DeviceName);
    }
    for (name, path, expected) in [
        ("traversal-beside", "../evil", ArchiveError::Traversal),
        (
            "traversal-inside",
            "0000A1B2/saves/../evil",
            ArchiveError::Traversal,
        ),
        ("absolute", "/evil", ArchiveError::Absolute),
    ] {
        let zip = root.join(format!("{name}.zip"));
        write(
            &zip,
            &zip_bytes(&title_entries(vec![(path.into(), b"x".to_vec())])),
        );
        expect_refusal(&zip, expected);
    }

    // A wrong title folder.
    let wrong = root.join("wrong-title.zip");
    write(
        &wrong,
        &zip_bytes(&[("0000BEEF/saves/slot".into(), b"x".to_vec())]),
    );
    expect_refusal(
        &wrong,
        ArchiveError::WrongTitle {
            archive: "0000BEEF".into(),
            ours: TITLE.into(),
        },
    );

    // A wrong folder under saves/0009000000000001/ names another title.
    let wrong_scid = root.join("wrong-scid");
    let slot = wrong_scid
        .join(TITLE)
        .join("saves/0009000000000001/99999999-9999-9999-9999-999999999999")
        .join(CONTAINER_3)
        .join("v1");
    for (relative, data) in version_files(
        "SARC0003",
        &story_data("SARC0003"),
        &story_header("SARC0003"),
    ) {
        write(&slot.join(relative), &data);
    }
    expect_refusal(
        &wrong_scid,
        ArchiveError::WrongTitle {
            archive: "99999999-9999-9999-9999-999999999999".into(),
            ours: "00000000-0000-0000-0000-00007952987a".into(),
        },
    );
}

#[test]
fn sixstars_own_export_checks_its_record_even_with_a_stranger_beside_it() {
    let drive = Drive::new();
    seed(&drive.shared());
    for (path, data) in profile_files() {
        write(&drive.shared().join(path), &data);
    }
    let dir = tempfile::tempdir().unwrap();
    let root = resolved(dir.path());
    let exported = root.join("export.zip");
    let mut state = drive.open();
    let store = saves(&mut state);
    store.export(Source::Shared, &exported, None).unwrap();
    let good = fs::read(&exported).unwrap();

    let mut entries = read_zip(&good);
    entries.push(("stranger.txt".into(), b"theirs".to_vec()));
    let with_stranger = root.join("with-stranger.zip");
    write(&with_stranger, &zip_bytes(&entries));
    let drive = Drive::new();
    seed(&drive.shared());
    let set = import_in(&drive, &with_stranger, "stranger beside export");
    assert!(
        !set.contents().join("stranger.txt").exists(),
        "the stranger file came in"
    );

    let mut changed = read_zip(&good);
    let victim = changed
        .iter_mut()
        .find(|(name, data)| name.contains("/saves/") && !data.is_empty())
        .expect("a save file in the export");
    victim.1[0] ^= 1;
    changed.push(("stranger.txt".into(), b"theirs".to_vec()));
    let zip = root.join("changed.zip");
    let bytes = zip_bytes(&changed);
    write(&zip, &bytes);
    expect_refusal(&zip, ArchiveError::HashMismatch);
    assert_eq!(fs::read(&zip).unwrap(), bytes, "the zip changed");
}

#[test]
fn a_console_import_leaves_progress_backups_and_other_sets_alone_and_use_backs_up_first() {
    let drive = Drive::new();
    seed(&drive.shared());
    let mut state = drive.open();
    let store = saves(&mut state);
    let backup = store.backup(&build(), Kind::Manual).unwrap().unwrap();
    let other = store.copy(Source::Shared, Some("Other")).unwrap();
    let shared_before = tree(&drive.shared());
    let backup_before = tree(&backup.contents());
    let other_before = tree(&other.contents());

    let dir = tempfile::tempdir().unwrap();
    let root = resolved(dir.path());
    let folder = root.join("console");
    for (path, data) in profile_files() {
        write(&folder.join(TITLE).join(path), &data);
    }
    write(&folder.join(README), b"readme");
    let imported = store.import(&folder, Some("Console")).unwrap();
    assert_eq!(tree(&drive.shared()), shared_before);
    assert_eq!(tree(&backup.contents()), backup_before);
    assert_eq!(tree(&other.contents()), other_before);
    let imported_tree = tree(&imported.contents());

    store
        .move_named(&imported, Destination::Shared, &build())
        .unwrap();
    let inventory = store.inspect().unwrap();
    let safety = inventory
        .backups
        .iter()
        .find(|row| row.kind == Kind::Safety)
        .expect("the safety backup");
    assert_eq!(tree(&safety.contents()), shared_before);
    assert_eq!(
        tree(&drive.shared()),
        imported_tree,
        "the imported set is in use"
    );
}

#[test]
fn a_refused_console_import_keeps_the_sets_and_reopens_absent() {
    let drive = Drive::new();
    seed(&drive.shared());
    let mut state = drive.open();
    let store = saves(&mut state);
    let backup = store.backup(&build(), Kind::Manual).unwrap().unwrap();
    let other = store.copy(Source::Shared, Some("Other")).unwrap();
    let shared_before = tree(&drive.shared());
    let backup_before = tree(&backup.contents());
    let other_before = tree(&other.contents());

    let dir = tempfile::tempdir().unwrap();
    let root = resolved(dir.path());
    let folder = larp_slot_folder(
        &root,
        "refused",
        CONTAINER_3,
        &version_files(
            "SARC0003",
            &story_data_with("SARC0003", 0x14c7_a6b0, 0x180),
            &story_header_with("SARC0003", 0x8795_fdc2, 0xf9d5_9091),
        ),
    );
    let folder_before = tree(&folder);
    assert!(matches!(
        store.import(&folder, None),
        Err(SetError::Archive(ArchiveError::DamagedSlot { .. }))
    ));
    assert_eq!(tree(&drive.shared()), shared_before);
    assert_eq!(tree(&backup.contents()), backup_before);
    assert_eq!(tree(&other.contents()), other_before);
    assert_eq!(tree(&folder), folder_before);
    drop(store);
    drop(state);

    let mut state = drive.open();
    let store = saves(&mut state);
    let inventory = store.inspect().unwrap();
    assert_work_gone(&drive);
    assert_eq!(inventory.named.len(), 1);
    assert_eq!(inventory.named[0].name, "Other");
    assert_eq!(tree(&inventory.named[0].contents()), other_before);
    assert_eq!(tree(&drive.shared()), shared_before);
    let kept = inventory
        .backups
        .iter()
        .find(|row| row.kind == Kind::Manual)
        .expect("the backup");
    assert_eq!(tree(&kept.contents()), backup_before);
}
