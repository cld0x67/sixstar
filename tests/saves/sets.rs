//! Named save sets, their archives and their folders.

use std::fs;
use std::io::{Cursor, Write};
use std::path::Path;

use sixstar::engine::saves::{
    ArchiveError, Destination, Error, FileSeen, Kind, NamedSet, NamedSource, SetError, Source,
    SourceProblem,
};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use super::{Drive, SLOT, TITLE, build, resolved, saves, seed, tree, write};

fn sha_hex(bytes: &[u8]) -> String {
    let sum = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, bytes);
    sum.as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn record(title: &str, name: &str, files: &[(&str, &[u8])]) -> Vec<u8> {
    let entries: Vec<_> = files
        .iter()
        .map(|(path, bytes)| {
            (
                (*path).to_owned(),
                serde_json::json!({"bytes": bytes.len(), "sha256": sha_hex(bytes)}),
            )
        })
        .collect();
    record_map(title, name, entries)
}

fn record_map(title: &str, name: &str, entries: Vec<(String, serde_json::Value)>) -> Vec<u8> {
    let files: serde_json::Map<String, serde_json::Value> = entries.into_iter().collect();
    serde_json::to_vec(&serde_json::json!({
        "format": 1,
        "title": title,
        "name": name,
        "seconds": 1,
        "files": files,
    }))
    .unwrap()
}

fn zip(build: impl FnOnce(&mut ZipWriter<Cursor<Vec<u8>>>)) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    build(&mut writer);
    writer.finish().unwrap().into_inner()
}

fn file(writer: &mut ZipWriter<Cursor<Vec<u8>>>, name: &str, bytes: &[u8]) {
    writer
        .start_file(name, SimpleFileOptions::default())
        .unwrap();
    writer.write_all(bytes).unwrap();
}

fn plain_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    zip(|writer| {
        for (name, bytes) in entries {
            file(writer, name, bytes);
        }
    })
}

#[test]
fn copy_rename_and_delete_named_sets_keep_every_source_and_other_item() {
    let drive = Drive::new();
    seed(&drive.shared());
    let mut state = drive.open();
    let store = saves(&mut state);
    let shared = tree(&drive.shared());
    let first = store.copy(Source::Shared, None).unwrap();
    assert_eq!(first.name, "Shared saves copy");
    assert_eq!(first.source, NamedSource::Copy);
    assert_eq!(tree(&first.contents()), shared);
    let second = store.copy(Source::Shared, None).unwrap();
    assert_eq!(second.name, "Shared saves copy 2");
    assert_ne!(first.identity(), second.identity());
    assert!(matches!(
        store.rename(&second, "SHARED SAVES COPY"),
        Err(SetError::NameTaken)
    ));
    let renamed = store.rename(&first, "My Run").unwrap();
    assert_eq!(renamed.name, "My Run");
    assert_ne!(renamed.identity(), first.identity());
    assert!(matches!(
        store.delete_named(&first),
        Err(SetError::Saves(Error::Changed))
    ));
    let backup = store.backup(&build(), Kind::Manual).unwrap().unwrap();
    let from_backup = store
        .copy(Source::Backup(&backup), Some("From backup"))
        .unwrap();
    assert_eq!(tree(&from_backup.contents()), shared);
    let own = store.separate().unwrap();
    own.select(state.settings_mut()).unwrap();
    state.save().unwrap();
    let from_own = own.copy(Source::Own(&build()), Some("From own")).unwrap();
    assert_eq!(tree(&from_own.contents()), tree(&own.title()));
    let from_named = own
        .copy(Source::Named(&renamed), Some("From named"))
        .unwrap();
    assert_eq!(tree(&from_named.contents()), shared);
    let inventory = own.inspect().unwrap();
    let numbers: Vec<_> = inventory.named.iter().map(NamedSet::number).collect();
    assert!(numbers.contains(&renamed.number()));
    assert!(numbers.contains(&second.number()));
    own.delete_named(&renamed).unwrap();
    assert!(
        own.inspect()
            .unwrap()
            .named
            .iter()
            .all(|set| set.number() != renamed.number())
    );
    own.delete_backup(&backup).unwrap();
    assert!(!own.inspect().unwrap().backups.contains(&backup));
    assert_eq!(tree(&drive.shared()), shared);
}

#[test]
fn move_puts_a_named_set_into_play_with_a_safety_backup_and_removes_it() {
    let drive = Drive::new();
    seed(&drive.shared());
    let mut state = drive.open();
    let store = saves(&mut state);
    let named = store.copy(Source::Shared, Some("To play")).unwrap();
    let wanted = tree(&named.contents());
    write(&drive.shared().join(SLOT).join("v1/0"), b"now");
    let current = tree(&drive.shared());
    let build = build();
    assert!(
        store
            .destination_has_progress(Destination::Shared, &build)
            .unwrap()
    );
    assert!(
        !store
            .destination_has_progress(Destination::Own, &build)
            .unwrap()
    );
    store
        .move_named(&named, Destination::Shared, &build)
        .unwrap();
    assert_eq!(tree(&drive.shared()), wanted);
    let inventory = store.inspect().unwrap();
    assert_eq!(inventory.named.len(), 0);
    let safety = inventory
        .backups
        .iter()
        .find(|row| row.kind == Kind::Safety)
        .expect("the safety backup");
    assert_eq!(tree(&safety.contents()), current);
    let other = store.copy(Source::Shared, Some("To own")).unwrap();
    let own_wanted = tree(&other.contents());
    store.move_named(&other, Destination::Own, &build).unwrap();
    let own = drive
        .folders
        .data
        .join("save-store")
        .join(TITLE)
        .join("sets/larp");
    assert_eq!(tree(&own.join(TITLE)), own_wanted);
    assert_eq!(store.inspect().unwrap().named.len(), 0);
    assert!(store.inspect().unwrap().stored.contains(&String::new()));
    assert_eq!(tree(&drive.shared()), wanted);
}

#[test]
fn export_and_import_round_trip_sets_and_backups_in_a_title_shaped_archive() {
    let drive = Drive::new();
    seed(&drive.shared());
    let scratch = tempfile::tempdir().unwrap();
    let scratch = fs::canonicalize(scratch.path()).unwrap();
    let mut state = drive.open();
    let store = saves(&mut state);
    let shared = tree(&drive.shared());
    let first = scratch.join("one.zip");
    write(&first, b"older");
    let Err(SetError::DestinationExists { file: older, .. }) =
        store.export(Source::Shared, &first, None)
    else {
        panic!("an export replaced a file nobody was asked about");
    };
    store.export(Source::Shared, &first, Some(&older)).unwrap();
    assert_ne!(fs::read(&first).unwrap(), b"older");

    let mut archive = ZipArchive::new(Cursor::new(fs::read(&first).unwrap())).unwrap();
    let mut names = Vec::new();
    for index in 0..archive.len() {
        let entry = archive.by_index(index).unwrap();
        names.push(entry.name().unwrap().into_owned());
    }
    assert!(names.iter().any(|name| name == "sixstar-saves.json"));
    assert!(names.iter().all(|name| {
        name == "sixstar-saves.json"
            || name.starts_with(&format!("{TITLE}/saves"))
            || name.starts_with(&format!("{TITLE}/storage"))
    }));
    assert!(!names.iter().any(|name| name.ends_with("settings.ini")));
    let record_file = archive.by_name("sixstar-saves.json").unwrap();
    let record: serde_json::Value = serde_json::from_reader(record_file).unwrap();
    assert_eq!(record["format"], 1);
    assert_eq!(record["title"], TITLE);
    assert_eq!(record["name"], "Shared saves");
    let files = record["files"].as_object().unwrap();
    assert!(files.contains_key(&format!("{SLOT}/v1/manifest")));
    assert!(files.contains_key("storage/extra"));
    assert!(!files.keys().any(|key| key.ends_with("settings.ini")));

    let imported = store.import(&first, None).unwrap();
    assert_eq!(imported.name, "Shared saves copy");
    assert_eq!(imported.source, NamedSource::Import);
    let mut wanted = shared;
    wanted.remove(Path::new("settings.ini"));
    assert_eq!(tree(&imported.contents()), wanted);
    let second = scratch.join("two.zip");
    store.export(Source::Shared, &second, None).unwrap();
    let again = store.import(&second, Some("Twice")).unwrap();
    assert_eq!(tree(&again.contents()), tree(&imported.contents()));

    let backup = store.backup(&build(), Kind::Manual).unwrap().unwrap();
    let backup_zip = scratch.join("backup.zip");
    store
        .export(Source::Backup(&backup), &backup_zip, None)
        .unwrap();
    let backup_set = store.import(&backup_zip, Some("Backup copy")).unwrap();
    let mut backup_wanted = tree(&backup.contents());
    backup_wanted.remove(Path::new("settings.ini"));
    assert_eq!(tree(&backup_set.contents()), backup_wanted);

    let named_zip = scratch.join("named.zip");
    store
        .export(Source::Named(&imported), &named_zip, None)
        .unwrap();
    let named_set = store.import(&named_zip, None).unwrap();
    assert_eq!(named_set.name, "Shared saves copy copy");
    assert_eq!(tree(&named_set.contents()), wanted);

    store
        .move_named(&named_set, Destination::Shared, &build())
        .unwrap();
    assert_eq!(tree(&drive.shared()), wanted);
}

#[test]
fn import_reads_title_folders_parent_folders_and_drops_metadata() {
    let drive = Drive::new();
    seed(&drive.shared());
    let scratch = tempfile::tempdir().unwrap();
    let outer = fs::canonicalize(scratch.path()).unwrap().join("outer");
    let title = outer.join(TITLE);
    write(&title.join("saves/slot"), b"one");
    write(&title.join("storage/extra"), b"two");
    write(&title.join("settings.ini"), b"size=9");
    write(&title.join("menu_style.ini"), b"style=new");
    write(&title.join("controls.ini"), b"sensitivity=1.5");
    write(&title.join("saves/._slot"), b"meta");
    write(&title.join("saves/.DS_Store"), b"meta");
    write(
        &outer.join("__MACOSX").join(TITLE).join("saves/ghost"),
        b"meta",
    );
    let clean = outer.parent().unwrap().join("clean");
    write(&clean.join("saves/slot"), b"one");
    write(&clean.join("storage/extra"), b"two");
    let clean = fs::canonicalize(&clean).unwrap();
    let expected = tree(&clean);

    let mut state = drive.open();
    let store = saves(&mut state);
    let held = store.import(&outer, Some("Held")).unwrap();
    assert_eq!(tree(&held.contents()), expected);
    assert!(!held.contents().join("settings.ini").exists());
    assert!(!held.contents().join("menu_style.ini").exists());
    assert!(!held.contents().join("controls.ini").exists());
    assert!(!held.contents().join("saves/._slot").exists());
    assert!(!held.contents().join("saves/.DS_Store").exists());
    let itself = store.import(&title, None).unwrap();
    assert_eq!(tree(&itself.contents()), expected);
    assert_eq!(itself.name, "0000A1B2 copy");

    let wrong = outer.parent().unwrap().join("other");
    write(&wrong.join("0000BEEF/saves/slot"), b"theirs");
    let before = store.inspect().unwrap().named.len();
    match store.import(&wrong, None) {
        Err(SetError::Archive(ArchiveError::WrongTitle { archive, ours })) => {
            assert_eq!(archive, "0000BEEF");
            assert_eq!(ours, TITLE);
        }
        other => panic!("expected another title's refusal: {other:?}"),
    }
    assert_eq!(store.inspect().unwrap().named.len(), before);

    #[cfg(unix)]
    {
        use std::os::unix::net::UnixListener;
        let linked = outer.parent().unwrap().join("linked");
        write(&linked.join(TITLE).join("saves/slot"), b"real");
        std::os::unix::fs::symlink(
            linked.join(TITLE).join("saves/slot"),
            linked.join(TITLE).join("saves/link"),
        )
        .unwrap();
        assert!(matches!(
            store.import(&linked, None),
            Err(SetError::Archive(ArchiveError::Link))
        ));
        let socket = outer.parent().unwrap().join("socket");
        write(&socket.join(TITLE).join("saves/slot"), b"real");
        drop(UnixListener::bind(socket.join(TITLE).join("saves/sock")).unwrap());
        assert!(matches!(
            store.import(&socket, None),
            Err(SetError::Archive(ArchiveError::Special))
        ));
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "each case passes an error literal"
)]
fn refuse(
    drive: &Drive,
    store: &sixstar::engine::saves::Saves,
    zip_bytes: &[u8],
    expected: ArchiveError,
) {
    let scratch = drive.folders.data.parent().unwrap().join("hostile");
    fs::create_dir_all(&scratch).unwrap();
    let path = scratch.join("case.zip");
    write(&path, zip_bytes);
    let before = tree(&drive.folders.data);
    let result = store.import(&path, None);
    assert_eq!(
        tree(&drive.folders.data),
        before,
        "{expected}: wrote outside"
    );
    match result {
        Err(SetError::Archive(error)) => assert_eq!(error, expected),
        other => panic!("expected {expected:?}, got {other:?}"),
    }
    assert_eq!(store.inspect().unwrap().named.len(), 0);
}

fn bomb_zip(name: &str) -> Vec<u8> {
    let name = name.as_bytes();
    let size: u64 = 10 * (1 << 30);
    let mut out = Vec::new();
    out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
    out.extend_from_slice(&45u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0xffff_ffffu32.to_le_bytes());
    out.extend_from_slice(&0xffff_ffffu32.to_le_bytes());
    out.extend_from_slice(&(name.len() as u16).to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes());
    out.extend_from_slice(name);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&size.to_le_bytes());
    let central = out.len() as u32;
    out.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
    out.extend_from_slice(&45u16.to_le_bytes());
    out.extend_from_slice(&45u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0xffff_ffffu32.to_le_bytes());
    out.extend_from_slice(&0xffff_ffffu32.to_le_bytes());
    out.extend_from_slice(&(name.len() as u16).to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(name);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&size.to_le_bytes());
    let central_size = out.len() as u32 - central;
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&central_size.to_le_bytes());
    out.extend_from_slice(&central.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn encrypted(mut bytes: Vec<u8>) -> Vec<u8> {
    if let Some(at) = bytes.windows(4).position(|part| part == b"PK\x03\x04") {
        bytes[at + 6] |= 1;
    }
    if let Some(at) = bytes.windows(4).position(|part| part == b"PK\x01\x02") {
        bytes[at + 8] |= 1;
    }
    bytes
}

#[test]
fn hostile_archives_are_refused_by_their_own_kind_and_write_nothing_outside_the_temporary() {
    let drive = Drive::new();
    seed(&drive.shared());
    let mut state = drive.open();
    let store = saves(&mut state);
    store.check().unwrap();

    let slot = format!("{TITLE}/saves/slot");
    refuse(
        &drive,
        &store,
        &plain_zip(&[(format!("{TITLE}/saves/../evil").as_str(), b"x")]),
        ArchiveError::Traversal,
    );
    refuse(
        &drive,
        &store,
        &plain_zip(&[("/evil", b"x")]),
        ArchiveError::Absolute,
    );
    let drive2 = Drive::new();
    seed(&drive2.shared());
    let mut state2 = drive2.open();
    let store2 = saves(&mut state2);
    store2.check().unwrap();
    let symmetric = zip(|writer| {
        writer
            .add_symlink(&slot, "/etc/passwd", SimpleFileOptions::default())
            .unwrap();
    });
    refuse(&drive2, &store2, &symmetric, ArchiveError::Link);

    let drive3 = Drive::new();
    let mut state3 = drive3.open();
    let store3 = saves(&mut state3);
    store3.check().unwrap();
    let duplicate = plain_zip(&[
        (format!("{TITLE}/saves/a").as_str(), b"one"),
        (format!("{TITLE}/saves/A").as_str(), b"two"),
    ]);
    refuse(
        &drive3,
        &store3,
        &duplicate,
        ArchiveError::Duplicate {
            first: "saves/a".into(),
            second: "saves/A".into(),
        },
    );
    refuse(
        &drive3,
        &store3,
        &plain_zip(&[(format!("{TITLE}/saves/CON").as_str(), b"x")]),
        ArchiveError::DeviceName,
    );
    refuse(
        &drive3,
        &store3,
        &plain_zip(&[(format!("{TITLE}/saves/COM².txt").as_str(), b"x")]),
        ArchiveError::DeviceName,
    );
    let folded = plain_zip(&[
        (format!("{TITLE}/saves/Σ").as_str(), b"one"),
        (format!("{TITLE}/saves/ς").as_str(), b"two"),
    ]);
    refuse(
        &drive3,
        &store3,
        &folded,
        ArchiveError::Duplicate {
            first: "saves/Σ".into(),
            second: "saves/ς".into(),
        },
    );
    refuse(
        &drive3,
        &store3,
        &plain_zip(&[(format!("{TITLE}/saves/name.").as_str(), b"x")]),
        ArchiveError::Trailing,
    );
    refuse(
        &drive3,
        &store3,
        &encrypted(plain_zip(&[(&slot, b"one")])),
        ArchiveError::Encrypted,
    );
    let many = zip(|writer| {
        for number in 0..5000 {
            file(writer, &format!("{TITLE}/saves/f{number:04}"), b"x");
        }
    });
    refuse(&drive3, &store3, &many, ArchiveError::TooManyEntries);
    refuse(&drive3, &store3, &bomb_zip(&slot), ArchiveError::TooLarge);
    let conflict = zip(|writer| {
        writer
            .add_directory(
                format!("{TITLE}/saves/folder/"),
                SimpleFileOptions::default(),
            )
            .unwrap();
        file(writer, &format!("{TITLE}/saves/folder"), b"x");
    });
    refuse(&drive3, &store3, &conflict, ArchiveError::FolderAsFile);
    let file_conflict = plain_zip(&[
        (format!("{TITLE}/saves/file").as_str(), b"x"),
        (format!("{TITLE}/saves/file/inside").as_str(), b"y"),
    ]);
    refuse(&drive3, &store3, &file_conflict, ArchiveError::FileAsFolder);
    let lying_record = record_map(
        TITLE,
        "Lying",
        vec![(
            "saves/slot".to_owned(),
            serde_json::json!({"bytes": 3, "sha256": "0".repeat(64)}),
        )],
    );
    let lying = plain_zip(&[
        ("sixstar-saves.json", lying_record.as_slice()),
        (&slot, b"one"),
    ]);
    refuse(&drive3, &store3, &lying, ArchiveError::HashMismatch);
    let missing_record = record(
        TITLE,
        "Missing",
        &[("saves/slot", b"one"), ("saves/missing", b"too")],
    );
    let missing = plain_zip(&[
        ("sixstar-saves.json", missing_record.as_slice()),
        (&slot, b"one"),
    ]);
    refuse(&drive3, &store3, &missing, ArchiveError::MissingMember);
    let extra_record = record(TITLE, "Extra", &[("saves/slot", b"one")]);
    let extra = plain_zip(&[
        ("sixstar-saves.json", extra_record.as_slice()),
        (&slot, b"one"),
        (format!("{TITLE}/saves/extra").as_str(), b"two"),
    ]);
    refuse(&drive3, &store3, &extra, ArchiveError::ExtraMember);
    let other_record = record("0000BEEF", "Other", &[("saves/slot", b"one")]);
    let other = plain_zip(&[
        ("sixstar-saves.json", other_record.as_slice()),
        ("0000BEEF/saves/slot", b"one"),
    ]);
    refuse(
        &drive3,
        &store3,
        &other,
        ArchiveError::WrongTitle {
            archive: "0000BEEF".into(),
            ours: TITLE.into(),
        },
    );
    let deep = plain_zip(&[(
        format!("{TITLE}/saves/1/2/3/4/5/6/7/8/9/10/f").as_str(),
        b"x",
    )]);
    refuse(&drive3, &store3, &deep, ArchiveError::TooDeep);
    // Two files under one name, which no writer makes: the second is renamed in the finished bytes.
    let mut twice = plain_zip(&[
        (&slot, b"first"),
        (format!("{TITLE}/saves/slox").as_str(), b"second"),
    ]);
    while let Some(at) = twice.windows(5).position(|part| part == b"/slox") {
        twice[at + 4] = b't';
    }
    refuse(&drive3, &store3, &twice, ArchiveError::Repeated);
    // 500 files, each below eight folders of its own that no entry names: 4,501 folders and files.
    let folders = zip(|writer| {
        for number in 0..500 {
            file(
                writer,
                &format!("{TITLE}/saves/{number}/2/3/4/5/6/7/8/f"),
                b"x",
            );
        }
    });
    refuse(&drive3, &store3, &folders, ArchiveError::TooManyEntries);
    refuse(&drive3, &store3, b"not a zip file", ArchiveError::Corrupt);
}

#[test]
fn zip_without_record_imports_and_drops_mac_metadata() {
    let drive = Drive::new();
    seed(&drive.shared());
    let scratch = tempfile::tempdir().unwrap();
    let path = fs::canonicalize(scratch.path()).unwrap().join("mac.zip");
    let bytes = plain_zip(&[
        (format!("__MACOSX/{TITLE}/saves/ghost").as_str(), b"meta"),
        (format!("{TITLE}/saves/._slot").as_str(), b"meta"),
        (format!("{TITLE}/.DS_Store").as_str(), b"meta"),
        (format!("{TITLE}/settings.ini").as_str(), b"size=9"),
        (format!("{TITLE}/menu_style.ini").as_str(), b"style=new"),
        (format!("{TITLE}/controls.ini").as_str(), b"sensitivity=1.5"),
        (format!("{TITLE}/storage/__MACOSX/ghost").as_str(), b"meta"),
        (format!("{TITLE}/saves/slot").as_str(), b"one"),
        (format!("{TITLE}/storage/extra").as_str(), b"two"),
    ]);
    write(&path, &bytes);
    let mut state = drive.open();
    let store = saves(&mut state);
    let set = store.import(&path, None).unwrap();
    assert_eq!(set.name, "mac copy");
    let contents = tree(&set.contents());
    assert_eq!(
        contents.get(Path::new("saves/slot")),
        Some(&Some(b"one".to_vec()))
    );
    assert_eq!(
        contents.get(Path::new("storage/extra")),
        Some(&Some(b"two".to_vec()))
    );
    assert!(!contents.keys().any(|key| {
        key.to_string_lossy().contains("__MACOSX")
            || key.to_string_lossy().contains("._")
            || key.to_string_lossy().contains(".DS_Store")
    }));
    assert!(!contents.contains_key(Path::new("settings.ini")));
    assert!(!contents.contains_key(Path::new("menu_style.ini")));
    assert!(!contents.contains_key(Path::new("controls.ini")));
}

#[test]
fn export_leaves_out_mac_metadata_at_any_depth_and_imports_byte_for_byte() {
    let drive = Drive::new();
    seed(&drive.shared());
    write(&drive.shared().join("saves/._slot"), b"meta");
    write(&drive.shared().join("saves/.DS_Store"), b"meta");
    write(&drive.shared().join("storage/__MACOSX/ghost"), b"meta");
    let scratch = tempfile::tempdir().unwrap();
    let dest = fs::canonicalize(scratch.path()).unwrap().join("clean.zip");
    let mut state = drive.open();
    let store = saves(&mut state);
    store.export(Source::Shared, &dest, None).unwrap();
    let mut archive = ZipArchive::new(Cursor::new(fs::read(&dest).unwrap())).unwrap();
    let mut names = Vec::new();
    for index in 0..archive.len() {
        let entry = archive.by_index(index).unwrap();
        names.push(entry.name().unwrap().into_owned());
    }
    assert!(!names.iter().any(|name| {
        name.contains("__MACOSX") || name.contains("._") || name.contains(".DS_Store")
    }));
    let record: serde_json::Value = {
        let file = archive.by_name("sixstar-saves.json").unwrap();
        serde_json::from_reader(file).unwrap()
    };
    let keys: Vec<&str> = record["files"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert!(!keys.iter().any(|key| {
        key.contains("__MACOSX") || key.contains("._") || key.contains(".DS_Store")
    }));
    let imported = store.import(&dest, Some("Clean")).unwrap();
    let mut wanted = tree(&drive.shared());
    wanted.remove(Path::new("settings.ini"));
    wanted.retain(|path, _| {
        let text = path.to_string_lossy();
        !text.contains("__MACOSX") && !text.contains("._") && !text.contains(".DS_Store")
    });
    assert_eq!(tree(&imported.contents()), wanted);
}

#[cfg(unix)]
#[test]
fn export_refuses_two_names_that_differ_only_by_case_before_writing() {
    let drive = Drive::new();
    seed(&drive.shared());
    write(&drive.shared().join("saves/Case"), b"one");
    write(&drive.shared().join("saves/case"), b"two");
    let scratch = tempfile::tempdir().unwrap();
    let dir = fs::canonicalize(scratch.path()).unwrap();
    let dest = dir.join("out.zip");
    write(&dest, b"older");
    let before = tree(&drive.shared());
    let mut state = drive.open();
    let store = saves(&mut state);
    match store.export(Source::Shared, &dest, None) {
        Err(SetError::Archive(ArchiveError::Duplicate { first, second })) => {
            assert!(
                (first == "saves/Case" && second == "saves/case")
                    || (first == "saves/case" && second == "saves/Case"),
                "{first} and {second}"
            );
        }
        other => panic!("expected a duplicate refusal with both names: {other:?}"),
    }
    assert_eq!(fs::read(&dest).unwrap(), b"older");
    let leftovers: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| name != "out.zip")
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    assert_eq!(tree(&drive.shared()), before);
    assert!(
        !drive
            .folders
            .data
            .join("save-store")
            .join(TITLE)
            .join("set-work")
            .exists()
    );
}

#[test]
fn a_look_reports_sizes_origins_own_receipts_and_the_move_check() {
    let drive = Drive::new();
    seed(&drive.shared());
    let mut state = drive.open();
    let store = saves(&mut state);
    let shared = tree(&drive.shared());
    let shared_bytes: u64 = shared.values().flatten().map(|b| b.len() as u64).sum();
    let inventory = store.inspect().unwrap();
    assert!(inventory.shared_progress);
    assert_eq!(inventory.shared_bytes, shared_bytes);

    let copied = store.copy(Source::Shared, None).unwrap();
    assert_eq!(copied.origin.as_deref(), Some("Shared saves"));
    let renamed = store.rename(&copied, "Mine").unwrap();
    assert_eq!(renamed.origin.as_deref(), Some("Shared saves"));

    let scratch = tempfile::tempdir().unwrap();
    let outer = fs::canonicalize(scratch.path()).unwrap().join("outer");
    let title = outer.join(TITLE);
    write(&title.join("saves/slot"), b"one");
    let imported = store.import(&outer, None).unwrap();
    assert_eq!(imported.source, NamedSource::Import);
    assert!(imported.origin.is_none());

    let own = store.separate().unwrap();
    own.select(state.settings_mut()).unwrap();
    state.save().unwrap();
    let first = own.inspect().unwrap();
    let set = first.own.first().expect("the own set").clone();
    assert!(set.progress);
    assert!(set.bytes > 0);
    assert_ne!(set.identity, "");
    write(&own.title().join("saves/extra"), b"more");
    assert!(matches!(
        own.delete_own_set_at(&build(), &set.identity, state.settings_mut()),
        Err(SetError::Saves(Error::Changed))
    ));
    assert!(
        own.inspect()
            .unwrap()
            .own
            .iter()
            .any(|row| row.build.is_empty())
    );
    let second = own.inspect().unwrap();
    let fresh = second.own.first().expect("the own set").clone();
    assert_ne!(fresh.identity, set.identity);
    own.delete_own_set_at(&build(), &fresh.identity, state.settings_mut())
        .unwrap();
    assert_eq!(own.inspect().unwrap().own.len(), 0);
    assert_eq!(tree(&drive.shared()), shared);

    let named = store.copy(Source::Shared, Some("To play")).unwrap();
    let wanted = tree(&named.contents());
    write(&drive.shared().join(SLOT).join("v1/0"), b"changed");
    let kept = tree(&drive.shared());
    assert!(
        !store
            .move_named_when(&named, Destination::Shared, &build(), false)
            .unwrap()
    );
    assert_eq!(tree(&drive.shared()), kept);
    assert!(
        store
            .move_named_when(&named, Destination::Shared, &build(), true)
            .unwrap()
    );
    assert_eq!(tree(&drive.shared()), wanted);
    let left: Vec<String> = store
        .inspect()
        .unwrap()
        .named
        .into_iter()
        .map(|set| set.name)
        .collect();
    assert_eq!(left, ["outer copy", "Mine"]);
}

#[test]
fn export_refuses_a_destination_by_its_place_and_replaces_only_when_told() {
    let drive = Drive::new();
    seed(&drive.shared());
    let mut state = drive.open();
    let store = saves(&mut state);
    let scratch = tempfile::tempdir().unwrap();
    let dir = resolved(scratch.path());

    let folder = dir.join("folder");
    fs::create_dir_all(&folder).unwrap();
    match store.export(Source::Shared, &folder, None) {
        Err(SetError::DestinationFolder { path }) => assert_eq!(path, folder),
        other => panic!("expected a folder refusal, got {other:?}"),
    }
    let absent = dir.join("absent/out.zip");
    match store.export(Source::Shared, &absent, None) {
        Err(SetError::DestinationMissing { path }) => assert_eq!(path, dir.join("absent")),
        other => panic!("expected a missing folder refusal, got {other:?}"),
    }
    let existing = dir.join("existing.zip");
    write(&existing, b"older");
    let taken = |agreed: Option<&FileSeen>| {
        let kept = fs::read(&existing).unwrap();
        let file = match store.export(Source::Shared, &existing, agreed) {
            Err(SetError::DestinationExists { path, file }) => {
                assert_eq!(path, existing);
                file
            }
            other => panic!("expected an existing-file refusal, got {other:?}"),
        };
        assert_eq!(fs::read(&existing).unwrap(), kept);
        file
    };
    let agreed = taken(None);
    // What another program put there since is not the file the person agreed to lose.
    write(&existing, b"another program's");
    let agreed = taken(Some(&agreed));
    let leftovers: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| name.to_string_lossy().starts_with(".sixstar-export-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    store
        .export(Source::Shared, &existing, Some(&agreed))
        .unwrap();
    ZipArchive::new(Cursor::new(fs::read(&existing).unwrap())).expect("a complete zip");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let linked = dir.join("linked.zip");
        std::os::unix::fs::symlink(dir.join("target.zip"), &linked).unwrap();
        match store.export(Source::Shared, &linked, Some(&agreed)) {
            Err(SetError::DestinationLink { path }) => assert_eq!(path, linked),
            other => panic!("expected a link refusal, got {other:?}"),
        }
        let locked = dir.join("locked");
        fs::create_dir_all(&locked).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
        let refused = store.export(Source::Shared, &locked.join("out.zip"), None);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        match refused {
            Err(SetError::DestinationUnwritable { path }) => assert_eq!(path, locked),
            other => panic!("expected an unwritable-folder refusal, got {other:?}"),
        }
    }
}

/// The root of a drive, or a folder of downloads: the title's folder is found by its name among
/// whatever lies beside it, and nothing beside it is judged, followed or copied.
#[test]
fn an_import_takes_the_title_folder_from_among_other_things() {
    let drive = Drive::new();
    seed(&drive.shared());
    let mut state = drive.open();
    let store = saves(&mut state);
    let scratch = tempfile::tempdir().unwrap();
    let holder = resolved(scratch.path()).join("holder");
    let title = holder.join(TITLE);
    write(&title.join("saves/slot"), b"one");
    let expected = tree(&title);
    write(&holder.join("notes.txt"), b"mine");
    write(&holder.join("System Volume Information/id"), b"drive");
    write(&holder.join("saves/other-program"), b"theirs");
    write(&holder.join("0000BEEF/notes"), b"a folder that is no title");
    let recorded = holder.join("sixstar-saves.json");
    let imports = |beside: &str| {
        let set = store
            .import(&holder, None)
            .unwrap_or_else(|error| panic!("beside {beside}: {error:?}"));
        assert_eq!(tree(&set.contents()), expected, "beside {beside}");
    };
    imports("other files and folders");
    write(&holder.join("0000BEEF/saves/slot"), b"another title's");
    assert!(matches!(
        store.import(&holder, None),
        Err(SetError::Archive(ArchiveError::WrongTitle { archive, ours }))
            if archive == "0000BEEF" && ours == TITLE
    ));
    fs::remove_dir_all(holder.join("0000BEEF")).unwrap();
    write(&holder.join("0000BEEF/notes"), b"a folder that is no title");
    write(&recorded, &record("0000BEEF", "Theirs", &[]));
    assert!(matches!(
        store.import(&holder, None),
        Err(SetError::Archive(ArchiveError::WrongTitle { archive, ours }))
            if archive == "0000BEEF" && ours == TITLE
    ));
    write(&recorded, &record(TITLE, "Mine", &[("saves/slot", b"one")]));
    imports("its own record");
    write(&recorded, &record(TITLE, "Mine", &[("saves/slot", b"two")]));
    assert!(matches!(
        store.import(&holder, None),
        Err(SetError::Archive(ArchiveError::HashMismatch))
    ));
    fs::remove_file(&recorded).unwrap();

    // The title's own folder was chosen: a copy in it is taken only where it holds no saves and no
    // storage of its own, whatever is wrong with those.
    for (at, (name, own)) in [
        (TITLE, None),
        (TITLE, Some("saves/slot")),
        (TITLE, Some("storage/extra")),
        ("0000a1b2", Some("SAVES/slot")),
        (TITLE, Some("saves")),
    ]
    .into_iter()
    .enumerate()
    {
        let chosen = resolved(scratch.path()).join(format!("{at}/{name}"));
        write(&chosen.join(TITLE).join("saves/slot"), b"one");
        if let Some(own) = own {
            write(&chosen.join(own), b"newer");
        }
        match (store.import(&chosen, None), own) {
            (Ok(set), None) => assert_eq!(tree(&set.contents()), expected),
            (Err(SetError::Archive(_)), Some(_)) => {}
            (other, _) => panic!("{name} with {own:?}: {other:?}"),
        }
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        write(&holder.join("a:b/file"), b"no name Windows allows");
        symlink(&holder, holder.join("around")).unwrap();
        symlink("/nowhere", &recorded).unwrap();
        assert!(matches!(
            store.import(&holder, None),
            Err(SetError::Archive(ArchiveError::Link))
        ));
        fs::remove_file(&recorded).unwrap();
        imports("links and names of other systems");

        // The title's own folder and what it holds stay judged.
        symlink("/nowhere", title.join("saves/link")).unwrap();
        assert!(matches!(
            store.import(&holder, None),
            Err(SetError::Archive(ArchiveError::Link))
        ));
        let real = holder.join("elsewhere");
        fs::remove_file(title.join("saves/link")).unwrap();
        fs::rename(&title, &real).unwrap();
        symlink(&real, &title).unwrap();
        assert!(matches!(
            store.import(&holder, None),
            Err(SetError::Archive(ArchiveError::Link))
        ));
    }
}

#[test]
fn import_names_the_source_that_cannot_be_read() {
    let drive = Drive::new();
    seed(&drive.shared());
    let mut state = drive.open();
    let store = saves(&mut state);
    let scratch = tempfile::tempdir().unwrap();
    let dir = resolved(scratch.path());

    let missing = dir.join("no.zip");
    match store.import(&missing, None) {
        Err(SetError::Source { path, problem }) => {
            assert_eq!(path, missing);
            assert_eq!(problem, SourceProblem::Missing);
        }
        other => panic!("expected a missing source, got {other:?}"),
    }
    let missing_parent = dir.join("absent/out.zip");
    match store.import(&missing_parent, None) {
        Err(SetError::Source { path, problem }) => {
            assert_eq!(path, missing_parent);
            assert_eq!(problem, SourceProblem::Missing);
        }
        other => panic!("expected a missing parent, got {other:?}"),
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let linked = dir.join("linked");
        symlink(drive.shared(), &linked).unwrap();
        match store.import(&linked, None) {
            Err(SetError::Source { path, problem }) => {
                assert_eq!(path, linked);
                assert_eq!(problem, SourceProblem::Link);
            }
            other => panic!("expected a link source, got {other:?}"),
        }
        let folder = dir.join("outer");
        let title = folder.join(TITLE);
        write(&title.join("saves/slot"), b"one");
        let locked = title.join("saves/locked");
        write(&locked, b"locked");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let refused = store.import(&folder, None);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o600)).unwrap();
        match refused {
            Err(SetError::Source { path, problem }) => {
                assert_eq!(path, locked);
                assert_eq!(problem, SourceProblem::Unreadable);
            }
            other => panic!("expected an unreadable source file, got {other:?}"),
        }
        let unreadable = dir.join("unreadable");
        write(&unreadable.join("saves/slot"), b"one");
        fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).unwrap();
        let refused = store.import(&unreadable, None);
        fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o700)).unwrap();
        match refused {
            Err(SetError::Source { path, problem }) => {
                assert_eq!(path, unreadable);
                assert_eq!(problem, SourceProblem::Unreadable);
            }
            other => panic!("expected an unreadable source folder, got {other:?}"),
        }
    }
    assert_eq!(store.inspect().unwrap().named.len(), 0);
}

#[cfg(unix)]
#[test]
fn a_link_in_the_destination_set_is_named_by_a_use_not_the_named_set() {
    let drive = Drive::new();
    seed(&drive.shared());
    let mut state = drive.open();
    let store = saves(&mut state);
    let named = store.copy(Source::Shared, Some("To play")).unwrap();
    std::os::unix::fs::symlink(drive.shared().join(SLOT), drive.shared().join("saves/link"))
        .unwrap();
    match store.move_named(&named, Destination::Shared, &build()) {
        Err(SetError::InSet { folder, error }) => {
            assert_eq!(folder, drive.shared());
            assert!(matches!(error, Error::Unsafe));
        }
        other => panic!("expected the destination set's refusal, got {other:?}"),
    }
    assert!(named.contents().join(SLOT).exists());
}

#[cfg(target_os = "linux")]
#[test]
fn a_mount_roots_chosen_folder_imports_and_a_mount_inside_it_is_refused() {
    let scratch = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(scratch.path()).unwrap();
    let holder = base.join("holder");
    write(&holder.join(TITLE).join("saves/slot"), b"mounted");
    let mounted = base.join("mounted");
    fs::create_dir_all(&mounted).unwrap();
    let exe = std::env::current_exe().unwrap();
    let output = std::process::Command::new("unshare")
        .args([
            "--user",
            "--map-root-user",
            "--mount",
            "--",
            "sh",
            "-c",
            r#"mount --bind "$SIXSTAR_TEST_HOLDER" "$SIXSTAR_TEST_MOUNTED" && exec "$SIXSTAR_TEST_EXE" --exact mount_root_child --ignored --nocapture"#,
        ])
        .env("SIXSTAR_TEST_HOLDER", &holder)
        .env("SIXSTAR_TEST_MOUNTED", &mounted)
        .env("SIXSTAR_TEST_EXE", &exe)
        .env("SIXSTAR_TEST_MOUNT_CHILD", "1")
        .output()
        .expect("run the child in a mount namespace");
    assert!(
        output.status.success(),
        "child failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
