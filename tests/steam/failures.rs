//! What a press leaves alone and still names: no Steam, damaged files, read-only files or folders
//! and links out of a Steam folder.

use std::fs;

use sixstar::engine::steam::{self, Failure, FlatpakGrant, Outcome};

use crate::fixture::{
    Home, ICON, entry, native, real_entry, set_read_only, shortcuts, text, tree, write,
};

#[test]
fn no_steam_folder_writes_nothing() {
    let home = Home::new();
    let places = home.places();
    let before = tree(&home.base);

    let report = steam::add(&[], &places, || Ok(false));

    assert!(!report.found);
    assert_eq!(report.flatpak_grant, FlatpakGrant::NotInstalled);
    assert_eq!(report.users.len(), 0);
    assert_eq!(tree(&home.base), before);
}

#[test]
fn a_damaged_shortcut_file_is_left_as_it_was_and_named() {
    let valid = shortcuts(&[real_entry("0", "Other", "/games/other.exe", "")]);
    let mut trailing = valid.clone();
    trailing.push(0x08);
    let mut unknown_type = Vec::from(b"\x00shortcuts\x00".as_slice());
    unknown_type.extend_from_slice(&entry("0", &[vec![0x55, b'X', 0, 1, 2, 3, 4]]));
    unknown_type.extend_from_slice(&[0x08, 0x08]);
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("empty", Vec::new()),
        ("truncated", valid[..valid.len() / 2].to_vec()),
        ("random", (0..=255_u8).cycle().take(64).collect()),
        ("trailing", trailing),
        ("wrong root", b"\x00other\x00\x08".to_vec()),
        ("unknown type", unknown_type),
    ];

    for (name, damaged) in cases {
        let home = Home::new();
        let root = home.native_root();
        let config = home.user_config(&root, "12345");
        let file = config.join("shortcuts.vdf");
        write(&file, &damaged);
        let before = tree(&home.base);

        let report = steam::add(&[native(&root)], &home.places(), || Ok(false));

        assert_eq!(report.users.len(), 1, "{name}");
        assert_eq!(report.users[0].file, file, "{name}");
        assert_eq!(
            report.users[0].outcome,
            Outcome::Failed(Failure::NotShortcuts(file.clone())),
            "{name}"
        );
        assert_eq!(fs::read(&file).expect("shortcuts"), damaged, "{name}");
        assert_eq!(tree(&home.base), before, "{name}");
    }
}

#[test]
fn one_damaged_user_does_not_stop_another() {
    let home = Home::new();
    let root = home.native_root();
    let damaged_config = home.user_config(&root, "100");
    let damaged_file = damaged_config.join("shortcuts.vdf");
    write(&damaged_file, b"not a shortcuts file");
    home.user_config(&root, "200");
    let good_file = home.shortcuts_path(&root, "200");
    let places = home.places();

    let report = steam::add(&[native(&root)], &places, || Ok(false));

    assert_eq!(report.users.len(), 2);
    assert_eq!(report.users[0].id, "100");
    assert_eq!(
        report.users[0].outcome,
        Outcome::Failed(Failure::NotShortcuts(damaged_file.clone()))
    );
    assert_eq!(report.users[1].id, "200");
    assert_eq!(report.users[1].outcome, Outcome::Added);
    assert_eq!(
        fs::read(&damaged_file).expect("damaged"),
        b"not a shortcuts file"
    );
    assert!(good_file.exists());
    assert!(!damaged_config.join("shortcuts.vdf.sixstar-backup").exists());
    assert_eq!(
        fs::read(places.config.join("steam-icon.png")).expect("icon"),
        ICON
    );
}

#[test]
fn a_read_only_shortcut_file_stays_as_it_was_and_is_named() {
    let home = Home::new();
    let root = home.native_root();
    let config = home.user_config(&root, "12345");
    let file = config.join("shortcuts.vdf");
    let original = shortcuts(&[real_entry("0", "Other", "/games/other.exe", "")]);
    write(&file, &original);
    set_read_only(&file, true);
    let before = tree(&home.base);

    let report = steam::add(&[native(&root)], &home.places(), || Ok(false));

    set_read_only(&file, false);
    assert_eq!(report.users.len(), 1);
    match &report.users[0].outcome {
        Outcome::Failed(Failure::Write { path, .. }) => assert_eq!(path, &file),
        other => panic!("expected a write failure, got {other:?}"),
    }
    assert_eq!(fs::read(&file).expect("shortcuts"), original);
    assert_eq!(tree(&home.base), before);
}

#[cfg(unix)]
#[test]
fn an_unreadable_shortcut_file_is_named_and_left_as_it_was() {
    use std::os::unix::fs::PermissionsExt;

    let home = Home::new();
    let root = home.native_root();
    let config = home.user_config(&root, "12345");
    let file = config.join("shortcuts.vdf");
    let original = shortcuts(&[real_entry("0", "Other", "/games/other.exe", "")]);
    write(&file, &original);
    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).expect("mode");

    let report = steam::add(&[native(&root)], &home.places(), || Ok(false));

    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).expect("mode");
    assert_eq!(report.users.len(), 1);
    assert!(
        matches!(&report.users[0].outcome, Outcome::Failed(Failure::Read { path, .. }) if path == &file),
        "{:?}",
        report.users[0].outcome
    );
    assert_eq!(fs::read(&file).expect("shortcuts"), original);
}

#[cfg(unix)]
#[test]
fn a_read_only_folder_leaves_every_file_as_it_was() {
    use std::os::unix::fs::PermissionsExt;

    let home = Home::new();
    let root = home.native_root();
    let config = home.user_config(&root, "12345");
    let file = config.join("shortcuts.vdf");
    let original = shortcuts(&[real_entry("0", "Other", "/games/other.exe", "")]);
    write(&file, &original);
    let places = home.places();
    fs::create_dir_all(&places.config).expect("config folder");
    write(&places.config.join("steam-icon.png"), ICON);
    let before = tree(&home.base);
    fs::set_permissions(&config, fs::Permissions::from_mode(0o555)).expect("read-only folder");

    let report = steam::add(&[native(&root)], &places, || Ok(false));

    fs::set_permissions(&config, fs::Permissions::from_mode(0o755)).expect("writable folder");
    assert_eq!(report.users.len(), 1);
    match &report.users[0].outcome {
        Outcome::Failed(Failure::Write { path, .. }) => assert_eq!(path, &file),
        other => panic!("expected a write failure, got {other:?}"),
    }
    assert_eq!(fs::read(&file).expect("shortcuts"), original);
    assert!(!config.join("shortcuts.vdf.sixstar-backup").exists());
    assert_eq!(tree(&home.base), before);
}

#[cfg(unix)]
#[test]
fn a_link_inside_a_steam_folder_cannot_lead_a_write_outside() {
    use std::os::unix::fs::symlink;

    // A shortcuts.vdf that is a link to a file outside the Steam folder.
    let home = Home::new();
    let root = home.native_root();
    let config = home.user_config(&root, "12345");
    let outside = home.base.join("outside.vdf");
    let original = shortcuts(&[real_entry("0", "Other", "/games/other.exe", "")]);
    write(&outside, &original);
    let file = config.join("shortcuts.vdf");
    symlink(&outside, &file).expect("link shortcuts.vdf");
    let before = tree(&home.base);

    let report = steam::add(&[native(&root)], &home.places(), || Ok(false));

    assert_eq!(report.users.len(), 1);
    assert!(
        matches!(&report.users[0].outcome, Outcome::Failed(Failure::Unsafe(path)) if path == &file),
        "{:?}",
        report.users[0].outcome
    );
    assert!(
        fs::symlink_metadata(&file)
            .expect("metadata")
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read(&outside).expect("outside"), original);
    assert!(!config.join("shortcuts.vdf.sixstar-backup").exists());
    assert_eq!(tree(&home.base), before);

    // A config folder that is a link to a folder outside the Steam folder.
    let home = Home::new();
    let root = home.native_root();
    let userdir = root.join("userdata/12345");
    fs::create_dir_all(&userdir).expect("user folder");
    let outside_dir = home.base.join("outside-config");
    write(&outside_dir.join("shortcuts.vdf"), &original);
    let file = userdir.join("config/shortcuts.vdf");
    symlink(&outside_dir, userdir.join("config")).expect("link config");
    let before = tree(&home.base);

    let report = steam::add(&[native(&root)], &home.places(), || Ok(false));

    assert_eq!(report.users.len(), 1);
    assert!(
        matches!(
            &report.users[0].outcome,
            Outcome::Failed(Failure::Unsafe(_))
        ),
        "{:?}",
        report.users[0].outcome
    );
    assert_eq!(report.users[0].file, file);
    assert_eq!(
        fs::read(outside_dir.join("shortcuts.vdf")).expect("outside"),
        original
    );
    assert!(!outside_dir.join("shortcuts.vdf.sixstar-backup").exists());
    assert_eq!(tree(&home.base), before);
}

#[test]
fn a_shortcut_entry_without_its_exe_field_is_left_alone() {
    let home = Home::new();
    let root = home.native_root();
    let config = home.user_config(&root, "12345");
    let odd = entry(
        "0",
        &[text("AppName", "SixStar"), text("LaunchOptions", "--play")],
    );
    write(
        &config.join("shortcuts.vdf"),
        &shortcuts(std::slice::from_ref(&odd)),
    );
    let places = home.places();

    let report = steam::add(&[native(&root)], &places, || Ok(false));

    assert_eq!(report.users[0].outcome, Outcome::Added);
    let after = fs::read(config.join("shortcuts.vdf")).expect("shortcuts");
    let entries = crate::fixture::parse_shortcuts(&after);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].raw, odd);
}
