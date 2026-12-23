//! What a press leaves alone and still names: no Steam, damaged files, read-only files or folders
//! and links out of a Steam folder.

use std::cell::Cell;
use std::fs;
use std::path::Path;

use sixstar::engine::steam::{self, Failure, FlatpakGrant, Outcome};

use crate::fixture::{
    Home, ICON, entry, native, one_entry, parse_shortcuts, real_entry, set_read_only, shortcuts,
    text, tree, write,
};

fn link_dir(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).expect("make the link");
    #[cfg(windows)]
    junction::create(target, link).expect("make the junction");
}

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

/// Another program saves the file at the last moment a press still looks: right before the new one
/// takes its place. The next press adds SixStar beside what that program saved.
#[test]
fn a_shortcut_another_program_saves_during_a_press_is_kept() {
    let before = shortcuts(&[real_entry("0", "Other", "/games/other.exe", "")]);
    let added = real_entry("1", "Second", "/games/second.exe", "");
    let theirs = shortcuts(&[
        real_entry("0", "Other", "/games/other.exe", ""),
        added.clone(),
    ]);
    // Steam is asked at the start, before the icon, before the backup of a file that is there, and
    // before the new file takes its place.
    for (there, last) in [(Some(&before), 4), (None, 3)] {
        let home = Home::new();
        let root = home.native_root();
        let config = home.user_config(&root, "12345");
        let file = config.join("shortcuts.vdf");
        if let Some(bytes) = there {
            write(&file, bytes);
        }
        let asked = Cell::new(0);

        let report = steam::add(&[native(&root)], &home.places(), || {
            asked.set(asked.get() + 1);
            if asked.get() == last {
                write(&file, &theirs);
            }
            Ok(false)
        });

        assert_eq!(asked.get(), last, "the last check is the one that saved");
        assert_eq!(report.users.len(), 1);
        assert_eq!(
            report.users[0].outcome,
            Outcome::Failed(Failure::Changed(file.clone()))
        );
        assert_eq!(fs::read(&file).expect("shortcuts"), theirs);
        assert!(!config.join("shortcuts.vdf.sixstar-tmp").exists());

        let report = steam::add(&[native(&root)], &home.places(), || Ok(false));

        assert_eq!(report.users[0].outcome, Outcome::Added);
        let entries = parse_shortcuts(&fs::read(&file).expect("shortcuts"));
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[1].raw, added);
        assert_eq!(entries[2].text("AppName"), Some("SixStar"));
    }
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

#[test]
fn a_deeply_nested_shortcuts_file_is_refused_whole() {
    const DEPTH: usize = 400_000;
    let home = Home::new();
    let root = home.native_root();
    let config = home.user_config(&root, "12345");
    let file = config.join("shortcuts.vdf");
    let mut deep = Vec::with_capacity(DEPTH * 4 + 32);
    deep.extend_from_slice(b"\x00shortcuts\x00");
    deep.extend_from_slice(&[0x00, b'0', 0x00]);
    for _ in 0..DEPTH {
        deep.extend_from_slice(&[0x00, b'k', 0x00]);
    }
    deep.extend(std::iter::repeat_n(0x08, DEPTH + 3));
    write(&file, &deep);
    let before = tree(&home.base);

    let report = steam::add(&[native(&root)], &home.places(), || Ok(false));

    assert_eq!(report.users.len(), 1);
    assert_eq!(
        report.users[0].outcome,
        Outcome::Failed(Failure::NotShortcuts(file.clone()))
    );
    assert_eq!(fs::read(&file).expect("shortcuts"), deep);
    assert_eq!(tree(&home.base), before);
}

#[test]
fn a_config_folder_link_is_followed_for_the_icon() {
    let home = Home::new();
    let root = home.native_root();
    home.user_config(&root, "12345");
    let real = home.base.join("dotfiles/sixstar");
    fs::create_dir_all(&real).expect("make the real config folder");
    fs::create_dir_all(home.home.join(".config")).expect("make the config parent");
    link_dir(&real, &home.config);
    let places = home.places();

    let report = steam::add(&[native(&root)], &places, || Ok(false));

    assert_eq!(report.users.len(), 1);
    assert_eq!(report.users[0].outcome, Outcome::Added);
    assert_eq!(
        fs::read(real.join("steam-icon.png")).expect("the icon in the real folder"),
        ICON
    );
    let entry = one_entry(&home.shortcuts_path(&root, "12345"));
    // Through the link, so that the entry stays right when what the link leads to is moved.
    let icon = places.config.join("steam-icon.png");
    assert_eq!(entry.text("icon"), Some(icon.to_string_lossy().as_ref()));
    assert_eq!(fs::read(&icon).expect("the icon the entry names"), ICON);
    assert!(
        fs::symlink_metadata(&home.config).is_ok(),
        "the config link stays"
    );
}

#[test]
fn a_userdata_link_is_named_for_its_steam_folder() {
    let home = Home::new();
    let root = home.native_root();
    fs::create_dir_all(&root).expect("make the Steam folder");
    let real = home.base.join("elsewhere-userdata");
    fs::create_dir_all(real.join("12345/config")).expect("make the real userdata");
    link_dir(&real, &root.join("userdata"));
    let before = tree(&home.base);

    let report = steam::add(&[native(&root)], &home.places(), || Ok(false));

    assert!(report.found);
    assert_eq!(report.users.len(), 0);
    assert_eq!(report.folder_failures.len(), 1);
    let failure = &report.folder_failures[0];
    assert_eq!(failure.root, root);
    assert!(!failure.flatpak);
    assert!(
        matches!(&failure.failure, Failure::Unsafe(path) if path.ends_with("userdata")),
        "{:?}",
        failure.failure
    );
    assert_eq!(tree(&home.base), before);
}

#[cfg(unix)]
#[test]
fn an_unreadable_userdata_folder_is_named_for_its_steam_folder() {
    use std::os::unix::fs::PermissionsExt;

    let home = Home::new();
    let root = home.native_root();
    home.user_config(&root, "12345");
    let userdata = root.join("userdata");
    let before = tree(&home.base);
    fs::set_permissions(&userdata, fs::Permissions::from_mode(0o000))
        .expect("make userdata unreadable");

    let report = steam::add(&[native(&root)], &home.places(), || Ok(false));

    fs::set_permissions(&userdata, fs::Permissions::from_mode(0o755))
        .expect("let userdata be read again");
    assert!(report.found);
    assert_eq!(report.users.len(), 0);
    assert_eq!(report.folder_failures.len(), 1);
    let failure = &report.folder_failures[0];
    assert_eq!(failure.root, root);
    assert!(
        matches!(&failure.failure, Failure::Read { path, .. } if path.ends_with("userdata")),
        "{:?}",
        failure.failure
    );
    assert_eq!(tree(&home.base), before);
}

#[test]
fn a_numeric_plain_file_is_no_steam_account() {
    let home = Home::new();
    let root = home.native_root();
    home.user_config(&root, "200");
    write(&root.join("userdata/12345"), b"not a folder");
    let file = home.shortcuts_path(&root, "200");

    let report = steam::add(&[native(&root)], &home.places(), || Ok(false));

    assert!(
        report.folder_failures.is_empty(),
        "{:?}",
        report.folder_failures
    );
    assert_eq!(report.users.len(), 1);
    assert_eq!(report.users[0].id, "200");
    assert_eq!(report.users[0].outcome, Outcome::Added);
    assert!(file.is_file());
    assert_eq!(
        fs::read(root.join("userdata/12345")).expect("the plain file stays"),
        b"not a folder"
    );
}

#[test]
fn an_account_folder_without_config_is_named() {
    let home = Home::new();
    let root = home.native_root();
    fs::create_dir_all(root.join("userdata/100")).expect("make the account folder");
    home.user_config(&root, "200");

    let report = steam::add(&[native(&root)], &home.places(), || Ok(false));

    assert_eq!(report.users.len(), 2);
    assert_eq!(report.users[0].id, "100");
    match &report.users[0].outcome {
        Outcome::Failed(Failure::Read { path, .. }) => {
            assert_eq!(path, &root.join("userdata/100/config"));
        }
        other => panic!("expected the missing config to be named, got {other:?}"),
    }
    assert_eq!(report.users[1].id, "200");
    assert_eq!(report.users[1].outcome, Outcome::Added);
}

#[test]
fn a_shortcuts_file_at_or_over_the_size_bound_is_written_whole_or_named_too_large() {
    const BOUND: usize = 16 << 20;
    // The exact bound is 16 MiB, so the test writes, reads and parses that much.
    let base = shortcuts(&[entry("0", &[text("AppName", "Other"), text("Pad", "")])]);
    let at_bound = shortcuts(&[entry(
        "0",
        &[
            text("AppName", "Other"),
            text("Pad", &"x".repeat(BOUND - base.len())),
        ],
    )]);
    assert_eq!(at_bound.len(), BOUND);
    let home = Home::new();
    let root = home.native_root();
    let config = home.user_config(&root, "12345");
    let file = config.join("shortcuts.vdf");
    write(&file, &at_bound);

    let report = steam::add(&[native(&root)], &home.places(), || Ok(false));

    assert_eq!(report.users.len(), 1);
    assert_eq!(
        report.users[0].outcome,
        Outcome::Added,
        "{:?}",
        report.users[0].outcome
    );
    let written = fs::read(&file).expect("shortcuts written");
    assert!(written.len() > BOUND);
    assert_eq!(parse_shortcuts(&written).len(), 2);

    let over = shortcuts(&[entry(
        "0",
        &[
            text("AppName", "Other"),
            text("Pad", &"x".repeat(BOUND + 1 - base.len())),
        ],
    )]);
    assert_eq!(over.len(), BOUND + 1);
    let home = Home::new();
    let root = home.native_root();
    let config = home.user_config(&root, "12345");
    let file = config.join("shortcuts.vdf");
    write(&file, &over);
    let before = tree(&home.base);

    let report = steam::add(&[native(&root)], &home.places(), || Ok(false));

    assert_eq!(report.users.len(), 1);
    assert_eq!(
        report.users[0].outcome,
        Outcome::Failed(Failure::TooLarge(file.clone()))
    );
    assert_eq!(fs::read(&file).expect("left as it was"), over);
    assert_eq!(tree(&home.base), before);
}
