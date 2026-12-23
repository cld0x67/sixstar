//! Steam folder discovery on Linux, the Flatpak shortcut's wrapper, and Flathub Steam's grant.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

use sixstar::engine::steam::{self, FlatpakGrant, Outcome};

use crate::fixture::{
    FLATPAK_DIR, Home, ICON, LAUNCHER, LAUNCHER_MOVED, flatpak, native, one_entry, write,
};

#[test]
fn a_fixture_home_finds_its_native_and_flatpak_roots_and_users() {
    let home = Home::new();
    let native_root = home.native_root();
    home.user_config(&native_root, "12345");
    home.user_config(&native_root, "67890");
    let flatpak_root = home.flatpak_root();
    home.user_config(&flatpak_root, "11111");
    for name in ["0", "unknown"] {
        let config = native_root.join("userdata").join(name).join("config");
        write(&config.join("sentinel"), b"kept");
    }
    let places = home.places();

    let found = steam::roots(&places);

    assert_eq!(found.len(), 2);
    assert_eq!(found[0].path, native_root);
    assert!(!found[0].flatpak);
    assert_eq!(found[1].path, flatpak_root);
    assert!(found[1].flatpak);

    let report = steam::add(&found, &places, || Ok(false));

    assert!(report.found);
    assert_eq!(report.flatpak_grant, FlatpakGrant::Missing);
    let ids: Vec<&str> = report.users.iter().map(|user| user.id.as_str()).collect();
    assert_eq!(ids, ["12345", "67890", "11111"]);
    assert!(
        report
            .users
            .iter()
            .all(|user| user.outcome == Outcome::Added)
    );
    for id in ["12345", "67890"] {
        let file = home.shortcuts_path(&native_root, id);
        let entry = one_entry(&file);
        let quoted = format!("\"{LAUNCHER}\"");
        assert_eq!(entry.text("Exe"), Some(quoted.as_str()));
        assert_eq!(entry.text("LaunchOptions"), Some("--play"));
    }
    let flatpak_entry = one_entry(&home.shortcuts_path(&flatpak_root, "11111"));
    let wrapper = home.home.join(FLATPAK_DIR).join("sixstar-steam-wrapper.sh");
    let quoted_wrapper = format!("\"{}\"", wrapper.display());
    assert_eq!(flatpak_entry.text("Exe"), Some(quoted_wrapper.as_str()));
    for name in ["0", "unknown"] {
        let config = native_root.join("userdata").join(name).join("config");
        assert_eq!(
            fs::read(config.join("sentinel")).expect("sentinel"),
            b"kept"
        );
        assert!(!config.join("shortcuts.vdf").exists());
    }
    assert_eq!(
        fs::read(places.config.join("steam-icon.png")).expect("icon"),
        ICON
    );
}

#[test]
fn a_data_home_steam_folder_is_a_root() {
    let home = Home::new();
    let data_home = home.base.join("data-home");
    let root = data_home.join("Steam");
    home.user_config(&root, "12345");
    let mut places = home.places();
    places.data_home = Some(data_home);

    let found = steam::roots(&places);

    assert!(
        found
            .iter()
            .any(|candidate| candidate.path == root && !candidate.flatpak)
    );
    let report = steam::add(&found, &places, || Ok(false));
    assert_eq!(report.users.len(), 1);
    assert_eq!(report.users[0].outcome, Outcome::Added);
    assert!(home.shortcuts_path(&root, "12345").exists());

    let other = Home::new();
    other.user_config(&other.native_root(), "12345");
    let mut places = other.places();
    places.data_home = Some(other.home.join(".local/share"));
    assert_eq!(steam::roots(&places).len(), 1);
}

#[test]
fn roots_that_resolve_to_one_folder_are_written_once() {
    let home = Home::new();
    let native_root = home.native_root();
    home.user_config(&native_root, "12345");
    fs::create_dir_all(home.home.join(".steam")).expect(".steam");
    let link = home.home.join(".steam/steam");
    symlink(&native_root, &link).expect("steam link");
    let places = home.places();

    let found = steam::roots(&places);

    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path, link);
    let report = steam::add(&found, &places, || Ok(false));
    assert_eq!(report.users.len(), 1);
    assert_eq!(report.users[0].outcome, Outcome::Added);

    let twice = steam::add(
        &[native(&native_root), native(&native_root)],
        &places,
        || Ok(false),
    );
    assert_eq!(twice.users.len(), 1);
    assert_eq!(twice.users[0].outcome, Outcome::AlreadyThere);
}

#[test]
fn an_empty_fixture_home_has_no_steam_root() {
    let home = Home::new();
    assert_eq!(steam::roots(&home.places()).len(), 0);
}

#[test]
fn the_flatpak_shortcut_starts_a_wrapper_under_steams_own_folder() {
    let home = Home::new();
    let root = home.flatpak_root();
    home.user_config(&root, "11111");
    let places = home.places();
    let file = home.shortcuts_path(&root, "11111");

    let report = steam::add(&[flatpak(&root)], &places, || Ok(false));

    assert_eq!(report.users[0].outcome, Outcome::Added);
    assert!(report.users[0].flatpak);
    let entry = one_entry(&file);
    let dir = home.home.join(FLATPAK_DIR);
    let wrapper = dir.join("sixstar-steam-wrapper.sh");
    let icon = dir.join("sixstar-steam-icon.png");
    let quoted_wrapper = format!("\"{}\"", wrapper.display());
    let quoted_dir = format!("\"{}\"", dir.display());
    assert_eq!(entry.text("Exe"), Some(quoted_wrapper.as_str()));
    assert_eq!(entry.text("StartDir"), Some(quoted_dir.as_str()));
    assert_eq!(entry.text("icon"), Some(icon.to_string_lossy().as_ref()));
    assert_eq!(entry.text("LaunchOptions"), Some("--play"));
    let quoted_launcher = format!("\"{LAUNCHER}\"");
    assert_ne!(entry.text("Exe"), Some(quoted_launcher.as_str()));
    assert_eq!(fs::read(&icon).expect("flatpak icon"), ICON);
    let script = fs::read_to_string(&wrapper).expect("wrapper");
    assert!(script.contains("flatpak-spawn --host --watch-bus"));
    assert!(script.contains(LAUNCHER));
    assert!(script.contains(" --play\n"));
    assert_ne!(
        fs::metadata(&wrapper)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o111,
        0
    );
    let first = fs::read(&file).expect("shortcuts");

    let again = steam::add(&[flatpak(&root)], &places, || Ok(false));
    assert_eq!(again.users[0].outcome, Outcome::AlreadyThere);
    assert_eq!(fs::read(&file).expect("shortcuts"), first);

    let moved = home.places_with_launcher(LAUNCHER_MOVED);
    let corrected = steam::add(&[flatpak(&root)], &moved, || Ok(false));
    assert_eq!(corrected.users[0].outcome, Outcome::Corrected);
    assert_eq!(fs::read(&file).expect("shortcuts"), first);
    let script = fs::read_to_string(&wrapper).expect("wrapper");
    assert!(script.contains(LAUNCHER_MOVED));
    assert!(!script.contains(LAUNCHER));
    assert!(!file.with_file_name("shortcuts.vdf.sixstar-backup").exists());
}

#[test]
fn flatpak_grant_in_override_files_is_reported_and_never_changed() {
    let home = Home::new();
    let root = home.flatpak_root();
    home.user_config(&root, "11111");
    let places = home.places();
    let user_override = home
        .home
        .join(".local/share/flatpak/overrides/com.valvesoftware.Steam");
    let system_override = home
        .root
        .join("var/lib/flatpak/overrides/com.valvesoftware.Steam");

    let report = steam::add(&[flatpak(&root)], &places, || Ok(false));
    assert_eq!(report.flatpak_grant, FlatpakGrant::Missing);
    assert_eq!(report.users[0].outcome, Outcome::Added);
    assert!(!user_override.exists());
    assert!(!system_override.exists());

    write(&user_override, b"[Context]\nfilesystems=host;\n");
    write(
        &system_override,
        b"[Session Bus Policy]\norg.freedesktop.Other=talk\n",
    );
    let user_before = fs::read(&user_override).expect("user override");
    let system_before = fs::read(&system_override).expect("system override");
    let report = steam::add(&[flatpak(&root)], &places, || Ok(false));
    assert_eq!(report.flatpak_grant, FlatpakGrant::Missing);
    assert_eq!(report.users[0].outcome, Outcome::AlreadyThere);
    assert_eq!(
        fs::read(&user_override).expect("user override"),
        user_before
    );
    assert_eq!(
        fs::read(&system_override).expect("system override"),
        system_before
    );

    write(
        &user_override,
        b"[Session Bus Policy]\norg.freedesktop.Flatpak=talk\n",
    );
    let user_grant = fs::read(&user_override).expect("user override");
    let report = steam::add(&[flatpak(&root)], &places, || Ok(false));
    assert_eq!(report.flatpak_grant, FlatpakGrant::Granted);
    assert_eq!(fs::read(&user_override).expect("user override"), user_grant);

    fs::remove_file(&user_override).expect("remove user override");
    write(
        &system_override,
        b"[Context]\ntalk-name=org.freedesktop.Flatpak;\n",
    );
    let report = steam::add(&[flatpak(&root)], &places, || Ok(false));
    assert_eq!(report.flatpak_grant, FlatpakGrant::Granted);
    assert!(!user_override.exists());
    assert_eq!(
        fs::read(&system_override).expect("system override"),
        b"[Context]\ntalk-name=org.freedesktop.Flatpak;\n"
    );
}

#[test]
fn a_flatpak_permission_granted_for_all_programs_counts() {
    let home = Home::new();
    let root = home.flatpak_root();
    home.user_config(&root, "11111");
    let places = home.places();
    let system_dir = home.root.join("var/lib/flatpak/overrides");
    let user_dir = home.home.join(".local/share/flatpak/overrides");
    write(
        &system_dir.join("global"),
        b"[Session Bus Policy]\norg.freedesktop.Flatpak=talk\n",
    );
    let report = steam::add(&[flatpak(&root)], &places, || Ok(false));
    assert_eq!(report.flatpak_grant, FlatpakGrant::Granted);

    write(
        &user_dir.join("com.valvesoftware.Steam"),
        b"[Session Bus Policy]\norg.freedesktop.Flatpak=none\n",
    );
    let report = steam::add(&[flatpak(&root)], &places, || Ok(false));
    assert_eq!(report.flatpak_grant, FlatpakGrant::Missing);

    fs::remove_file(user_dir.join("com.valvesoftware.Steam")).expect("remove the per-app override");
    write(
        &user_dir.join("global"),
        b"[Context]\ntalk-name=org.freedesktop.Flatpak;\n",
    );
    let report = steam::add(&[flatpak(&root)], &places, || Ok(false));
    assert_eq!(report.flatpak_grant, FlatpakGrant::Granted);

    write(
        &user_dir.join("global"),
        b"[Context]\nno-talk-name=org.freedesktop.Flatpak;\n",
    );
    let report = steam::add(&[flatpak(&root)], &places, || Ok(false));
    assert_eq!(report.flatpak_grant, FlatpakGrant::Missing);
}
