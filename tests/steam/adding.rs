//! Adding and correcting SixStar's shortcut: the entry, the bytes around it and the backup.

use std::cell::Cell;
use std::fs;

use sixstar::engine::steam::{self, Failure, FlatpakGrant, Outcome};

use crate::fixture::{
    Home, ICON, LAUNCHER, LAUNCHER_APPID, LAUNCHER_MOVED, Value, big, entry, float, int, map,
    native, one_entry, parse_shortcuts, real_entry, shortcuts, text, tree, write,
};

#[test]
fn a_press_adds_one_entry_with_steams_fields_and_the_icon() {
    let home = Home::new();
    let root = home.native_root();
    home.user_config(&root, "12345");
    let places = home.places();

    let report = steam::add(&[native(&root)], &places, || Ok(false));

    assert!(report.found);
    assert_eq!(report.flatpak_grant, FlatpakGrant::NotInstalled);
    assert_eq!(report.users.len(), 1);
    let user = &report.users[0];
    assert_eq!(user.root, root);
    assert!(!user.flatpak);
    assert_eq!(user.id, "12345");
    assert_eq!(user.file, home.shortcuts_path(&root, "12345"));
    assert_eq!(user.outcome, Outcome::Added);

    let entry = one_entry(&user.file);
    assert_eq!(entry.key, "0");
    assert_eq!(entry.int("appid"), Some(LAUNCHER_APPID));
    assert_eq!(entry.text("AppName"), Some("SixStar"));
    assert_eq!(entry.text("Exe"), Some("\"/opt/SixStar.AppImage\""));
    assert_eq!(entry.text("StartDir"), Some("\"/opt\""));
    assert_eq!(entry.text("LaunchOptions"), Some("--play"));
    let icon = places.config.join("steam-icon.png");
    assert_eq!(entry.text("icon"), Some(icon.to_string_lossy().as_ref()));
    assert_eq!(entry.int("IsHidden"), Some(0));
    assert_eq!(entry.int("AllowDesktopConfig"), Some(1));
    assert_eq!(entry.int("AllowOverlay"), Some(1));
    assert_eq!(entry.int("OpenVR"), Some(0));
    assert_eq!(entry.int("Devkit"), Some(0));
    assert_eq!(entry.text("DevkitGameID"), Some(""));
    assert_eq!(entry.text("ShortcutPath"), Some(""));
    assert_eq!(entry.text("FlatpakAppID"), Some(""));
    assert_eq!(entry.tag_count(), Some(0));
    assert_eq!(fs::read(&icon).expect("icon written"), ICON);
    assert!(
        !home
            .shortcuts_path(&root, "12345")
            .with_file_name("shortcuts.vdf.sixstar-backup")
            .exists()
    );
}

#[test]
fn a_real_shaped_file_keeps_every_other_entry_and_takes_a_free_number() {
    let home = Home::new();
    let root = home.native_root();
    let config = home.user_config(&root, "12345");
    let other0 = entry(
        "0",
        &[
            int("appid", 0x9000_0001),
            text("AppName", "Játék"),
            text("Exe", "\"/games/Ünïcode/Games/Other.exe\""),
            text("StartDir", "\"/games/Ünïcode/Games\""),
            text("icon", ""),
            text("ShortcutPath", ""),
            text("LaunchOptions", ""),
            int("IsHidden", 0),
            int("AllowDesktopConfig", 1),
            int("AllowOverlay", 1),
            int("OpenVR", 0),
            int("Devkit", 0),
            text("DevkitGameID", ""),
            int("DevkitOverrideAppID", 0),
            int("LastPlayTime", 0),
            text("FlatpakAppID", ""),
            text("SteamAddedLastMonth", "kept"),
            big("Big", (1 << 40) + 7),
            float("Volume", 0.5),
            map("tags", &[text("0", "Favorites")]),
        ],
    );
    let other1 = real_entry("1", "Other", "/games/other.exe", "");
    let other3 = real_entry("3", "Harmadik", "/games/Ünïcode/Harmadik.exe", "--flag");
    let original = shortcuts(&[other0.clone(), other1.clone(), other3.clone()]);
    write(&config.join("shortcuts.vdf"), &original);
    let places = home.places();

    let report = steam::add(&[native(&root)], &places, || Ok(false));
    assert_eq!(report.users.len(), 1);
    assert_eq!(report.users[0].outcome, Outcome::Added);

    let after = fs::read(config.join("shortcuts.vdf")).expect("shortcuts written");
    let entries = parse_shortcuts(&after);
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.key.as_str())
            .collect::<Vec<_>>(),
        ["0", "1", "3", "2"]
    );
    assert_eq!(entries[0].raw, other0);
    assert_eq!(entries[1].raw, other1);
    assert_eq!(entries[2].raw, other3);
    assert_eq!(entries[0].value("Big"), Some(&Value::Big((1 << 40) + 7)));
    match entries[0].value("Volume") {
        Some(Value::Float(value)) => assert!((*value - 0.5).abs() < f32::EPSILON),
        other => panic!("volume field: {other:?}"),
    }
    assert_eq!(entries[3].text("AppName"), Some("SixStar"));
    assert_eq!(entries[3].int("appid"), Some(LAUNCHER_APPID));
    assert_eq!(
        fs::read(config.join("shortcuts.vdf.sixstar-backup")).expect("backup"),
        original
    );

    let second = steam::add(&[native(&root)], &places, || Ok(false));
    assert_eq!(second.users[0].outcome, Outcome::AlreadyThere);
    assert_eq!(
        fs::read(config.join("shortcuts.vdf")).expect("shortcuts"),
        after
    );
    assert_eq!(
        fs::read(config.join("shortcuts.vdf.sixstar-backup")).expect("backup"),
        original
    );
    assert_eq!(parse_shortcuts(&after).len(), 4);
}

#[test]
fn a_moved_launcher_corrects_its_entry_and_keeps_appid_and_the_persons_fields() {
    let home = Home::new();
    let root = home.native_root();
    let config = home.user_config(&root, "12345");
    let other = real_entry("0", "Other", "/games/other.exe", "");
    let ours = entry(
        "1",
        &[
            int("appid", 0x9000_0042),
            text("AppName", "My SixStar"),
            text("Exe", "\"/old/SixStar.AppImage\""),
            text("StartDir", "\"/old\""),
            text("icon", "/old/icon.png"),
            text("ShortcutPath", ""),
            text("LaunchOptions", "--play --console"),
            int("IsHidden", 0),
            int("AllowDesktopConfig", 1),
            int("AllowOverlay", 1),
            int("OpenVR", 0),
            int("Devkit", 0),
            text("DevkitGameID", ""),
            int("DevkitOverrideAppID", 0),
            int("LastPlayTime", 0),
            text("FlatpakAppID", ""),
            text("PersonAdded", "kept"),
            map("tags", &[text("0", "Mine")]),
        ],
    );
    let original = shortcuts(&[other.clone(), ours]);
    write(&config.join("shortcuts.vdf"), &original);
    let places = home.places_with_launcher(LAUNCHER_MOVED);

    let report = steam::add(&[native(&root)], &places, || Ok(false));
    assert_eq!(report.users[0].outcome, Outcome::Corrected);
    let after = fs::read(config.join("shortcuts.vdf")).expect("shortcuts");
    let entries = parse_shortcuts(&after);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].raw, other);
    let corrected = &entries[1];
    assert_eq!(corrected.key, "1");
    assert_eq!(corrected.int("appid"), Some(0x9000_0042));
    assert_eq!(corrected.text("AppName"), Some("My SixStar"));
    assert_eq!(corrected.text("LaunchOptions"), Some("--play --console"));
    assert_eq!(corrected.text("PersonAdded"), Some("kept"));
    assert_eq!(corrected.tag_count(), Some(1));
    assert_eq!(corrected.text("Exe"), Some("\"/games/SixStar.AppImage\""));
    assert_eq!(corrected.text("StartDir"), Some("\"/games\""));
    let icon = places.config.join("steam-icon.png");
    assert_eq!(
        corrected.text("icon"),
        Some(icon.to_string_lossy().as_ref())
    );
    assert_eq!(
        fs::read(config.join("shortcuts.vdf.sixstar-backup")).expect("backup"),
        original
    );

    let second = steam::add(&[native(&root)], &places, || Ok(false));
    assert_eq!(second.users[0].outcome, Outcome::AlreadyThere);
    assert_eq!(
        fs::read(config.join("shortcuts.vdf")).expect("shortcuts"),
        after
    );
}

#[test]
fn sixstars_entry_is_recognised_whatever_the_letter_case_or_appimage_name() {
    for exe in [
        "/opt/sixstar",
        "/opt/SIXSTAR",
        "/x/SixStar-x86_64.AppImage",
        "/x/sixstar-0.1.0-x86_64.AppImage",
    ] {
        let home = Home::new();
        let root = home.native_root();
        let config = home.user_config(&root, "12345");
        let existing = real_entry("0", "Old", exe, "--play");
        write(
            &config.join("shortcuts.vdf"),
            &shortcuts(std::slice::from_ref(&existing)),
        );
        let report = steam::add(&[native(&root)], &home.places(), || Ok(false));
        assert_eq!(
            report.users[0].outcome,
            Outcome::Corrected,
            "exe {exe} should be SixStar's"
        );
        let after = fs::read(config.join("shortcuts.vdf")).expect("shortcuts");
        let entries = parse_shortcuts(&after);
        assert_eq!(entries.len(), 1, "exe {exe} added a second entry");
        let quoted = format!("\"{LAUNCHER}\"");
        assert_eq!(entries[0].text("Exe"), Some(quoted.as_str()));
    }
}

#[test]
fn a_shortcut_without_play_is_not_sixstars() {
    for (exe, launch) in [
        ("/opt/sixstar", "--play-later"),
        ("/opt/sixstar", "--other"),
        ("/opt/other-game", "--play"),
        ("/opt/sixstar2", "--play"),
    ] {
        let home = Home::new();
        let root = home.native_root();
        let config = home.user_config(&root, "12345");
        let existing = real_entry("0", "Not ours", exe, launch);
        write(
            &config.join("shortcuts.vdf"),
            &shortcuts(std::slice::from_ref(&existing)),
        );
        let report = steam::add(&[native(&root)], &home.places(), || Ok(false));
        assert_eq!(
            report.users[0].outcome,
            Outcome::Added,
            "exe {exe} launch {launch} was taken for SixStar"
        );
        let after = fs::read(config.join("shortcuts.vdf")).expect("shortcuts");
        let entries = parse_shortcuts(&after);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].raw, existing);
    }
}

#[test]
fn the_icon_is_refreshed_at_each_press_without_touching_the_file() {
    let home = Home::new();
    let root = home.native_root();
    home.user_config(&root, "12345");
    let places = home.places();
    let file = home.shortcuts_path(&root, "12345");

    let first = steam::add(&[native(&root)], &places, || Ok(false));
    assert_eq!(first.users[0].outcome, Outcome::Added);
    let before = fs::read(&file).expect("shortcuts");
    let icon = places.config.join("steam-icon.png");
    fs::write(&icon, b"stale icon").expect("stale icon");

    let second = steam::add(&[native(&root)], &places, || Ok(false));
    assert_eq!(second.users[0].outcome, Outcome::AlreadyThere);
    assert_eq!(fs::read(&file).expect("shortcuts"), before);
    assert_eq!(fs::read(&icon).expect("icon"), ICON);
}

#[test]
fn steam_is_asked_again_before_each_file_is_written() {
    let home = Home::new();
    let root = home.native_root();
    home.user_config(&root, "100");
    home.user_config(&root, "200");
    let places = home.places();
    let calls = Cell::new(0_u32);
    let running = || {
        calls.set(calls.get() + 1);
        // First the start check, then the icon write, then the first user's file; before the
        // second user's file Steam is running.
        Ok(calls.get() > 3)
    };

    let report = steam::add(&[native(&root)], &places, running);

    assert_eq!(report.users[0].id, "100");
    assert_eq!(report.users[0].outcome, Outcome::Added);
    assert_eq!(report.users[1].id, "200");
    assert_eq!(
        report.users[1].outcome,
        Outcome::Failed(Failure::SteamRunning)
    );
    assert!(home.shortcuts_path(&root, "100").exists());
    assert!(!home.shortcuts_path(&root, "200").exists());
}

#[test]
fn with_steam_running_at_the_start_nothing_is_written() {
    let home = Home::new();
    let root = home.native_root();
    home.user_config(&root, "100");
    let config = home.user_config(&root, "200");
    let existing = shortcuts(&[real_entry("0", "Other", "/games/other.exe", "")]);
    write(&config.join("shortcuts.vdf"), &existing);
    let places = home.places();
    let before = tree(&home.base);

    let report = steam::add(&[native(&root)], &places, || Ok(true));

    assert!(report.found);
    assert_eq!(report.users.len(), 2);
    for user in &report.users {
        assert_eq!(user.outcome, Outcome::Failed(Failure::SteamRunning));
    }
    assert_eq!(tree(&home.base), before);
}
