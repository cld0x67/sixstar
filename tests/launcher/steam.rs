//! Add to Steam beside the window: one press writes SixStar's shortcut into each Steam account,
//! names each account's own outcome, and leaves every file untouched while Steam runs.

use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use sixstar::engine::steam;
use sixstar::ui::{Event, Page, Screen, Section};

use crate::{FakeCheck, Home, Run};

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().expect("a file's folder")).expect("create a folder");
    fs::write(path, bytes).expect("write a file");
}

fn user_config(root: &Path, id: &str) -> PathBuf {
    let config = root.join("userdata").join(id).join("config");
    fs::create_dir_all(&config).expect("a Steam user's config folder");
    config
}

fn native_root(home: &Home) -> PathBuf {
    home.root.join(".local/share/Steam")
}

fn flatpak_dir(home: &Home) -> PathBuf {
    home.root.join(".var/app/com.valvesoftware.Steam")
}

fn flatpak_root(home: &Home) -> PathBuf {
    flatpak_dir(home).join(".local/share/Steam")
}

fn shortcuts(root: &Path, id: &str) -> PathBuf {
    root.join("userdata").join(id).join("config/shortcuts.vdf")
}

/// Waits for a stand-in `steam` another test binary may have on this computer's process list,
/// then presses once. A press that still met a running Steam is pressed again.
fn press(run: &mut Run) -> Screen {
    let mut last = None;
    for _ in 0..5 {
        let end = Instant::now() + Duration::from_secs(10);
        while steam::running().unwrap_or(false) && Instant::now() < end {
            thread::sleep(Duration::from_millis(10));
        }
        run.handle(Event::AddToSteam);
        run.until("the press started", |screen| {
            screen.page == Page::Settings(Section::AddToSteam) && screen.steam.working
        });
        let done = run.until("the press ended", |screen| {
            screen.page == Page::Settings(Section::AddToSteam) && !screen.steam.working
        });
        let transient =
            !done.steam.added && done.steam.lines.len() == 1 && done.steam.lines[0].error;
        last = Some(done);
        if !transient {
            break;
        }
    }
    last.expect("a press")
}

fn open_add_to_steam(run: &mut Run) {
    run.handle(Event::ShowSection(Section::AddToSteam));
    run.until("Add to Steam", |screen| {
        screen.page == Page::Settings(Section::AddToSteam)
    });
}

/// One press adds SixStar's entry to every Steam account of every Steam root, reports each
/// account, and names the Flatpak permission it lacks; a second press does nothing.
#[test]
fn a_press_adds_the_shortcut_to_each_account_and_reports_each_outcome() {
    let home = Home::new("steam-two-roots");
    fs::create_dir_all(home.folders().config).expect("the config folder");
    let native = native_root(&home);
    let flatpak = flatpak_root(&home);
    user_config(&native, "100");
    user_config(&native, "200");
    user_config(&flatpak, "300");
    // Folders that are not Steam accounts are left alone.
    user_config(&native, "0");
    user_config(&native, "unknown");

    let mut run = Run::start(&home, &FakeCheck::default());
    open_add_to_steam(&mut run);
    let done = press(&mut run);

    for id in ["100", "200"] {
        assert!(
            shortcuts(&native, id).is_file(),
            "no shortcut for native account {id}"
        );
    }
    assert!(
        shortcuts(&flatpak, "300").is_file(),
        "no shortcut for the Flatpak account"
    );
    assert!(!shortcuts(&native, "0").exists(), "account 0 was written");
    assert!(
        !shortcuts(&native, "unknown").exists(),
        "a non-numeric user folder was written"
    );
    // The icons, the Flatpak wrapper, and no override file created.
    assert!(home.folders().config.join("steam-icon.png").is_file());
    assert!(
        flatpak_dir(&home).join("sixstar-steam-icon.png").is_file(),
        "no icon under Flatpak Steam's own folder"
    );
    assert!(
        flatpak_dir(&home)
            .join("sixstar-steam-wrapper.sh")
            .is_file(),
        "no Flatpak wrapper"
    );
    assert!(
        !home
            .root
            .join(".local/share/flatpak/overrides/com.valvesoftware.Steam")
            .exists(),
        "a press wrote a Flatpak override"
    );

    // Each account has its own line; Flatpak Steam's missing permission is named with the
    // command, and the button is spent only once every account was handled.
    assert!(
        done.steam.added,
        "the press did not settle: {:?}",
        done.steam
    );
    let texts: Vec<&str> = done
        .steam
        .lines
        .iter()
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(
        done.steam.lines.len(),
        5,
        "one line per account, that Steam shows it, and the Flatpak permission: {texts:?}"
    );
    for id in ["100", "200", "300"] {
        let named = texts
            .iter()
            .filter(|text| text.contains(&format!("account {id}")))
            .count();
        assert_eq!(named, 1, "lines for account {id}: {texts:?}");
    }
    assert!(
        texts
            .iter()
            .any(|text| text.contains("300") && text.contains("Flatpak")),
        "the Flatpak account is not named: {texts:?}"
    );
    assert!(
        texts.iter().any(|text| text.contains("Steam shows it")),
        "no line that Steam shows it after its next start: {texts:?}"
    );
    assert_eq!(
        done.steam.command,
        "flatpak override --user --talk-name=org.freedesktop.Flatpak com.valvesoftware.Steam"
    );
    assert!(
        done.steam.lines.iter().any(|line| line.error),
        "the missing Flatpak permission is not marked as a problem"
    );

    // The button is spent: another press changes nothing.
    let bytes = [
        fs::read(shortcuts(&native, "100")).unwrap(),
        fs::read(shortcuts(&flatpak, "300")).unwrap(),
    ];
    run.handle(Event::AddToSteam);
    let screens = run.during(Duration::from_millis(200));
    assert!(
        screens.is_empty(),
        "a spent button answered another press: {screens:?}"
    );
    assert_eq!(fs::read(shortcuts(&native, "100")).unwrap(), bytes[0]);
    assert_eq!(fs::read(shortcuts(&flatpak, "300")).unwrap(), bytes[1]);
}

/// With the Flatpak permission granted, the page shows no command.
#[test]
fn a_granted_flatpak_permission_needs_no_command() {
    let home = Home::new("steam-granted");
    fs::create_dir_all(home.root.join(".local/share/flatpak/overrides")).expect("override folder");
    write(
        &home
            .root
            .join(".local/share/flatpak/overrides/com.valvesoftware.Steam"),
        b"[Session Bus Policy]\norg.freedesktop.Flatpak=talk\n",
    );
    let flatpak = flatpak_root(&home);
    user_config(&flatpak, "300");

    let mut run = Run::start(&home, &FakeCheck::default());
    open_add_to_steam(&mut run);
    let done = press(&mut run);
    assert!(done.steam.added);
    assert_eq!(done.steam.lines.len(), 1, "{:?}", done.steam.lines);
    assert!(!done.steam.lines[0].error);
    assert!(
        done.steam.command.is_empty(),
        "the command stood with the permission granted"
    );
    assert!(shortcuts(&flatpak, "300").is_file());
}

/// No Steam installation: a sentence, nothing written and the button ready.
#[test]
fn no_steam_found_writes_nothing_and_says_so() {
    let home = Home::new("steam-none");
    fs::create_dir_all(home.folders().config).expect("the config folder");
    let mut run = Run::start(&home, &FakeCheck::default());
    open_add_to_steam(&mut run);
    let done = press(&mut run);
    assert!(!done.steam.added);
    assert!(!done.steam.lines[0].error);
    assert_eq!(done.steam.lines.len(), 1);
    assert!(done.steam.lines[0].text.to_lowercase().contains("steam"));
    assert_eq!(done.steam.command, "");
    assert!(
        !home.folders().config.join("steam-icon.png").exists(),
        "an icon was written with no Steam found"
    );
}

/// One damaged shortcuts file leaves that account with its own failure, adds the other account's
/// entry, and keeps the button ready to try again.
#[test]
fn one_account_that_is_not_steams_keeps_its_own_outcome() {
    let home = Home::new("steam-damaged");
    fs::create_dir_all(home.folders().config).expect("the config folder");
    let native = native_root(&home);
    user_config(&native, "100");
    let damaged_config = user_config(&native, "200");
    let damaged = damaged_config.join("shortcuts.vdf");
    let original = b"\x00this is not a shortcuts file\xff";
    fs::write(&damaged, original).expect("write the damaged file");

    let mut run = Run::start(&home, &FakeCheck::default());
    open_add_to_steam(&mut run);
    let done = press(&mut run);

    assert!(
        !done.steam.added,
        "the button is spent though an account failed: {:?}",
        done.steam
    );
    assert_eq!(done.steam.lines.len(), 3, "{:?}", done.steam.lines);
    assert!(
        done.steam
            .lines
            .iter()
            .any(|line| !line.error && line.text.contains("100")),
        "the added account has no line: {:?}",
        done.steam.lines
    );
    let failed = done
        .steam
        .lines
        .iter()
        .find(|line| line.error)
        .expect("the failed account's line");
    assert!(
        failed.text.contains("200") && failed.text.contains("shortcuts.vdf"),
        "the failed line names neither the account nor its file: {}",
        failed.text
    );
    assert_eq!(fs::read(&damaged).unwrap(), original);
    assert!(shortcuts(&native, "100").is_file());
    // The button tries again for the account that failed.
    run.handle(Event::AddToSteam);
    run.until("trying again", |screen| {
        screen.page == Page::Settings(Section::AddToSteam) && screen.steam.working
    });
    let again = run.until("tried again", |screen| {
        screen.page == Page::Settings(Section::AddToSteam) && !screen.steam.working
    });
    assert!(again.steam.lines.iter().any(|line| line.error));
    assert_eq!(fs::read(&damaged).unwrap(), original);
}

/// A leftover Flatpak Steam folder with no account gets no permission sentence, because no
/// Flatpak shortcut was written.
#[test]
fn a_leftover_flatpak_folder_without_an_account_shows_no_permission_sentence() {
    let home = Home::new("steam-flatpak-empty");
    fs::create_dir_all(home.folders().config).expect("the config folder");
    let native = native_root(&home);
    user_config(&native, "100");
    let flatpak = flatpak_root(&home);
    fs::create_dir_all(flatpak.join("userdata/0")).expect("a Flatpak Steam folder with no account");

    let mut run = Run::start(&home, &FakeCheck::default());
    open_add_to_steam(&mut run);
    let done = press(&mut run);

    assert!(done.steam.added, "{:?}", done.steam);
    assert_eq!(done.steam.command, "");
    assert!(
        done.steam
            .lines
            .iter()
            .all(|line| !line.text.contains("Flatpak")),
        "{:?}",
        done.steam.lines
    );
    assert_eq!(done.steam.lines.len(), 1);
    assert!(shortcuts(&native, "100").is_file());
}

/// After the person runs the command, coming back to the page looks at Flatpak Steam's
/// permission again and drops the sentence and command.
#[test]
fn coming_back_to_the_page_looks_again_at_the_flatpak_permission() {
    let home = Home::new("steam-flatpak-again");
    fs::create_dir_all(home.folders().config).expect("the config folder");
    let flatpak = flatpak_root(&home);
    user_config(&flatpak, "300");

    let mut run = Run::start(&home, &FakeCheck::default());
    open_add_to_steam(&mut run);
    let done = press(&mut run);
    assert!(done.steam.added, "{:?}", done.steam);
    assert_eq!(
        done.steam.command,
        "flatpak override --user --talk-name=org.freedesktop.Flatpak com.valvesoftware.Steam"
    );
    assert!(done.steam.lines.iter().any(|line| line.error));

    run.handle(Event::ShowSection(Section::Folders));
    run.until("Settings", |screen| {
        screen.page == Page::Settings(Section::Folders)
    });
    write(
        &home
            .root
            .join(".local/share/flatpak/overrides/com.valvesoftware.Steam"),
        b"[Session Bus Policy]\norg.freedesktop.Flatpak=talk\n",
    );
    run.handle(Event::ShowSection(Section::AddToSteam));
    let again = run.until("the page looked again", |screen| {
        screen.page == Page::Settings(Section::AddToSteam)
            && screen.steam.command.is_empty()
            && screen.steam.lines.iter().all(|line| !line.error)
    });
    assert!(again.steam.added, "{:?}", again.steam);
    assert!(shortcuts(&flatpak, "300").is_file());
}
