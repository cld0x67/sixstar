//! The Add to Steam page: what it says and its one button in each state, each account's own
//! outcome, the Flatpak command, and the entry macOS does not offer.

use std::fs;
use std::path::{Path, PathBuf};

use sixstar::ui::{Event, Platform, Screen, Section, SteamLine, SteamPage};
use slint::platform::Key;

use crate::common::screens::{self, SIZES};
use crate::common::tree::Edges;
use crate::opened::Opened;

const ERROR: [u8; 3] = [0xFE, 0xC4, 0xD7];
const WHITE: [u8; 3] = [0xF9, 0xF9, 0xF9];
const COMMAND: &str = "flatpak override --user --talk-name=org.freedesktop.Flatpak \
                       com.valvesoftware.Steam";

fn pictures() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    dir
}

fn with_steam(steam: SteamPage) -> Screen {
    let mut screen = screens::settings(Section::AddToSteam);
    screen.steam = Box::new(steam);
    screen
}

fn save(picture: &crate::common::Picture, name: &str, (width, height): (u16, u16)) {
    picture.write(&pictures().join(format!("{name}-{width}x{height}.ppm")));
}

fn assert_clean(opened: &Opened, picture: &crate::common::Picture, what: &str) {
    opened.assert_tidy_in_view(what);
    let texts = opened.texts();
    for (index, text) in texts.iter().enumerate() {
        if text.is_clipped {
            continue;
        }
        let contrast = crate::look::lowest_contrast(opened, picture, &texts, index);
        assert!(contrast >= 4.5, "{what}: {contrast:.2} for {text:?}");
    }
}

/// The page has two sentences on what it does and one button; a press asks for the add, the
/// working state dims the button, and an add dims it once every account has the entry.
#[test]
fn the_page_has_what_it_does_and_one_button_in_each_state() {
    let opened = Opened::new(&with_steam(screens::steam_ready()), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let picture = opened.headless.picture(width, height);
        save(&picture, "steam-ready", (width, height));
        opened.text("Add SixStar to your Steam library.");
        opened.text("Steam starts the game through SixStar, as a non-Steam shortcut.");
        let add = opened.control("Add SixStar to Steam");
        assert!(add.enabled, "{what}");
        assert!(
            opened
                .texts()
                .into_iter()
                .any(|text| text.text == "ADD TO STEAM" && add.edges.contains(text.edges)),
            "{what}: the button's word"
        );
        // A click, a screen-reader press and the keyboard all ask for the add.
        opened.headless.click(add.edges.centre());
        assert_eq!(opened.events(), [Event::AddToSteam], "{what}: click");
        opened.invoke("Add SixStar to Steam");
        assert_eq!(opened.events(), [Event::AddToSteam], "{what}: invoke");
        opened.clear_focus();
        opened.tab_to("Add SixStar to Steam");
        opened.headless.press(Key::Space);
        assert_eq!(opened.events(), [Event::AddToSteam], "{what}: Space");
        // The button changes under the pointer.
        opened.headless.point_at((1.0, 1.0));
        opened.display(&with_steam(screens::steam_ready()));
        opened.clear_focus();
        opened.settle();
        let resting = opened.headless.picture(width, height);
        opened.headless.point_at(add.edges.centre());
        opened.settle();
        let pointed = opened.headless.picture(width, height);
        assert!(
            pointed.difference(&resting).is_some(),
            "{what}: no hover look on the button"
        );
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        assert_clean(&opened, &picture, &what);
    }

    // Working: the button says so and does nothing.
    let working = SteamPage {
        working: true,
        ..SteamPage::default()
    };
    opened.display(&with_steam(working));
    let add = opened.control("Adding SixStar to Steam");
    assert!(!add.enabled);
    assert!(
        opened
            .texts()
            .into_iter()
            .any(|text| text.text == "ADDING…" && add.edges.contains(text.edges)),
        "the working button's word"
    );
    opened.headless.click(add.edges.centre());
    opened.invoke("Adding SixStar to Steam");
    assert_eq!(opened.events(), []);

    // Added: the sentence for one account, the button spent.
    let added = SteamPage {
        added: true,
        lines: vec![SteamLine {
            text: "Added to your Steam library! Steam shows it after its next start.".into(),
            error: false,
        }],
        ..SteamPage::default()
    };
    opened.display(&with_steam(added));
    let spent = opened.control("Added to Steam");
    assert!(!spent.enabled);
    assert!(
        opened
            .texts()
            .into_iter()
            .any(|text| text.text == "ADDED" && spent.edges.contains(text.edges)),
        "the added button's word"
    );
    opened.text("Added to your Steam library! Steam shows it after its next start.");
    opened.headless.click(spent.edges.centre());
    opened.invoke("Added to Steam");
    assert_eq!(opened.events(), []);

    // Already there: said in one sentence, the button spent.
    let there = SteamPage {
        added: true,
        lines: vec![SteamLine {
            text: "SixStar is already in your Steam library.".into(),
            error: false,
        }],
        ..SteamPage::default()
    };
    opened.display(&with_steam(there));
    assert!(!opened.control("Added to Steam").enabled);
    opened.text("SixStar is already in your Steam library.");
}

/// Added for two accounts: one line per account, then that Steam shows it after its next start;
/// and when one account failed, the button stays ready and each account keeps its own outcome.
#[test]
fn each_steam_account_keeps_its_own_outcome() {
    let opened = Opened::new(&with_steam(screens::steam_added_two()), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let picture = opened.headless.picture(width, height);
        save(&picture, "steam-added", (width, height));
        let words = opened.words();
        for line in [
            "Steam account 100: added.",
            "Steam account 200 (Flatpak): added.",
            "Steam shows it after its next start.",
        ] {
            assert!(words.iter().any(|word| word == line), "{what}: {words:?}");
        }
        assert!(!opened.control("Added to Steam").enabled, "{what}");
        assert_clean(&opened, &picture, &what);
    }

    // One of two accounts failed: the button is not spent and names the add again.
    opened.display(&with_steam(screens::steam_one_failed()));
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let picture = opened.headless.picture(width, height);
        save(&picture, "steam-one-failed", (width, height));
        let add = opened.control("Add SixStar to Steam");
        assert!(add.enabled, "{what}: the button stays ready");
        assert!(
            !opened
                .controls()
                .iter()
                .any(|node| node.name == "Added to Steam"),
            "{what}: the button says Added after an error"
        );
        assert!(
            opened
                .texts()
                .into_iter()
                .any(|text| text.text == "ADD TO STEAM" && add.edges.contains(text.edges)),
            "{what}: the button's word"
        );
        opened.text("Steam account 100: added.");
        let path_line = opened
            .texts()
            .into_iter()
            .find(|text| text.text.contains("shortcuts.vdf"))
            .expect("the failed account names its file");
        assert_eq!(path_line.color, ERROR, "{what}: the failed account's line");
        assert!(
            path_line
                .text
                .contains("/home/you/.local/share/Steam/userdata/200/config/shortcuts.vdf"),
            "{what}: {}",
            path_line.text
        );
        opened.text("Steam shows it after its next start.");
        opened.headless.click(add.edges.centre());
        assert_eq!(opened.events(), [Event::AddToSteam], "{what}: try again");
        assert_clean(&opened, &picture, &what);
    }
}

/// Steam running keeps the same button to try again; Steam's unknown state, no Steam found and a
/// file that is not Steam's each have their sentence.
#[test]
fn steam_running_none_found_and_an_unknown_state_say_so() {
    let opened = Opened::new(&with_steam(screens::steam_running()), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let picture = opened.headless.picture(width, height);
        save(&picture, "steam-running", (width, height));
        let line = opened.text("Steam is running. Close it, then try again.");
        assert_eq!(line.color, ERROR, "{what}");
        let add = opened.control("Add SixStar to Steam");
        assert!(add.enabled, "{what}: the same button tries again");
        opened.headless.click(add.edges.centre());
        assert_eq!(opened.events(), [Event::AddToSteam], "{what}");
        assert_clean(&opened, &picture, &what);
    }

    // Steam runs, close it first; the sentence holds the error colour and the button is ready.
    let unknown = SteamPage {
        lines: vec![SteamLine {
            text: "SixStar couldn't tell whether Steam is running. Nothing was changed.".into(),
            error: true,
        }],
        ..SteamPage::default()
    };
    opened.display(&with_steam(unknown));
    assert_eq!(
        opened
            .text("SixStar couldn't tell whether Steam is running. Nothing was changed.")
            .color,
        ERROR
    );
    assert!(opened.control("Add SixStar to Steam").enabled);

    // No Steam installation: said, and nothing was written.
    opened.display(&with_steam(screens::steam_none()));
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let picture = opened.headless.picture(width, height);
        save(&picture, "steam-none", (width, height));
        let line = opened.text("SixStar found no Steam installation.");
        assert_eq!(line.color, WHITE, "{what}");
        assert!(opened.control("Add SixStar to Steam").enabled, "{what}");
        assert_clean(&opened, &picture, &what);
    }

    // A file that is not Steam's is named so that a person finds it.
    let bad = SteamPage {
        lines: vec![SteamLine {
            text: "Can't add SixStar: /home/you/.local/share/Steam/userdata/100/config/\
                   shortcuts.vdf isn't a Steam shortcuts file, so it was left as it was."
                .into(),
            error: true,
        }],
        ..SteamPage::default()
    };
    opened.display(&with_steam(bad));
    let text = opened
        .texts()
        .into_iter()
        .find(|text| text.text.contains("shortcuts.vdf"))
        .expect("the file named");
    assert_eq!(text.color, ERROR);
    assert!(
        text.text
            .contains("/home/you/.local/share/Steam/userdata/100/config/shortcuts.vdf")
    );
    assert!(opened.control("Add SixStar to Steam").enabled);
    opened.assert_tidy_in_view("a file that is not Steam's");
}

/// Flatpak Steam without the permission: one sentence and the one command to copy, its two
/// hyphens spaced so they stay two.
#[test]
fn flatpak_without_its_permission_shows_the_command_to_copy() {
    let opened = Opened::new(&with_steam(screens::steam_flatpak()), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let picture = opened.headless.picture(width, height);
        save(&picture, "steam-flatpak", (width, height));
        opened.text(
            "Flatpak Steam needs permission to start SixStar on your computer. Run this command, \
             then restart Steam:",
        );
        let command = opened.text(COMMAND);
        assert!(
            command.letter_spacing > 0.0,
            "{what}: the two hyphens may join into one glyph"
        );
        assert_eq!(
            command.text.matches("--").count(),
            2,
            "{what}: two commands' hyphens: {}",
            command.text
        );
        opened.control("Copy command");
        assert_clean(&opened, &picture, &what);
    }

    // Copying puts the command on the clipboard and says so.
    opened
        .headless
        .click(opened.control("Copy command").edges.centre());
    opened.settle();
    assert_eq!(opened.headless.copied().as_deref(), Some(COMMAND));
    opened.text("Copied to the clipboard.");
    // Another command clears the mark.
    opened.display(&with_steam(screens::steam_ready()));
    opened.settle();
    opened.display(&with_steam(screens::steam_flatpak()));
    opened.settle();
    assert!(
        !opened
            .words()
            .iter()
            .any(|word| word == "Copied to the clipboard.")
    );
}

/// On macOS neither the Storage page nor the Add to Steam page is offered; Linux and Windows
/// offer both.
#[test]
fn macos_offers_no_storage_and_no_add_to_steam_entry() {
    let opened = Opened::new(&screens::settings(Section::Folders), SIZES[0]);
    for (platform, offered) in [
        (Platform::Linux, true),
        (Platform::Windows, true),
        (Platform::MacOs, false),
    ] {
        let mut screen = screens::settings(Section::Folders);
        screen.platform = platform;
        opened.display(&screen);
        let names: Vec<String> = opened
            .controls()
            .into_iter()
            .filter(|node| node.role == i_slint_core::items::AccessibleRole::RadioButton)
            .map(|node| node.name)
            .collect();
        assert_eq!(
            names.iter().any(|name| name == "Storage"),
            offered,
            "{platform:?}: {names:?}"
        );
        assert_eq!(
            names.iter().any(|name| name == "Add to Steam"),
            offered,
            "{platform:?}: {names:?}"
        );
    }
}

/// The page's texts keep clear of each other at a narrow window and its button is the only
/// control beside the settings list.
#[test]
fn the_button_is_the_only_control_on_the_page() {
    let opened = Opened::new(&with_steam(screens::steam_ready()), SIZES[1]);
    let controls: Vec<String> = opened
        .controls()
        .into_iter()
        .map(|node| node.name)
        .filter(|name| {
            name != "Add SixStar to Steam"
                && !matches!(
                    name.as_str(),
                    "Graphics"
                        | "Proton"
                        | "Folders"
                        | "Updates"
                        | "Sources"
                        | "Advanced"
                        | "Storage"
                        | "Add to Steam"
                        | "Interface size"
                        | "Start maximized"
                        | "Logs"
                )
        })
        .collect();
    assert!(controls.is_empty(), "{controls:?}");
    let add = opened.control("Add SixStar to Steam").edges;
    let heading: Edges = opened
        .texts()
        .into_iter()
        .filter(|text| text.text == "ADD TO STEAM")
        .min_by(|one, other| one.edges.top.total_cmp(&other.edges.top))
        .expect("the page heading")
        .edges;
    assert!(add.top >= heading.bottom, "{add:?} over {heading:?}");
}
