//! The window's own presets, larp's settings file export and import, the question about settings
//! changed in the game, and the sentence of a start refused by larp's settings files.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use sixstar::engine::builds;
use sixstar::engine::hardware::Maker;
use sixstar::engine::list::export;
use sixstar::engine::list::{Accepted, Build, Lists};
use sixstar::engine::state::{OwnPreset, Profile, Settings};
use sixstar::engine::update::Updates;
use sixstar::ui::{
    BuildRef, Event, GraphicsForm, Page, Portal, Reason, Section, Source, Spot, Stage,
};

use crate::chooser::{Answer, Bus, portal};
use crate::play::{keep, parts, picked, ready, say, signed};
use crate::{FakeCheck, Home, Run, Setup};

fn check() -> FakeCheck {
    FakeCheck::four_k(Maker::Amd, 24 << 10)
}

fn title_folder(home: &Home) -> PathBuf {
    home.folders().data.join("game/data/00000000")
}

fn record_folder(home: &Home) -> PathBuf {
    home.folders().data.join("save-store/00000000")
}

fn write_larp(home: &Home, name: &str, text: &str) -> PathBuf {
    let folder = title_folder(home);
    fs::create_dir_all(&folder).expect("create the title's folder");
    let path = folder.join(name);
    fs::write(&path, text).expect("write larp's settings file");
    path
}

fn graphics_ready(run: &mut Run) -> sixstar::ui::Screen {
    run.until("the graphics page is settled", |screen| {
        screen.more.graphics.rows.iter().any(|row| {
            row.name == "LARP_RESOLUTION"
                && row.source.is_some_and(|source| source != Source::Default)
        })
    })
}

fn form_of(screen: &sixstar::ui::Screen) -> Option<GraphicsForm> {
    screen.more.graphics.form.clone()
}

fn graphics_row<'a>(screen: &'a sixstar::ui::Screen, name: &str) -> &'a sixstar::ui::GraphicsRow {
    screen
        .more
        .graphics
        .rows
        .iter()
        .find(|row| row.name == name)
        .unwrap_or_else(|| panic!("no row {name}"))
}

/// W8-b, W8-c, U19: saving, refusing names, updating, renaming, deleting and keeping an own
/// preset across a restart, and Play starting the values of the chosen own preset.
#[test]
fn own_presets_save_refuse_update_rename_delete_and_start() {
    let home = Home::new("presets-own");
    keep(&home, &picked(&home));
    say(&home, "stand-in.sh", "exit 0");
    let mut run = Run::start_with(&home, &check(), parts());
    let shown = graphics_ready(&mut run);
    assert_eq!(shown.more.graphics.own, None);
    assert_eq!(shown.picture.own, vec![false; 5]);
    assert!(shown.picture.profiles.iter().all(|name| name != "Mine"));

    run.handle(Event::OpenSavePreset);
    run.until("the save form", |screen| {
        form_of(screen) == Some(GraphicsForm::Save { refused: None })
    });
    let long = "a".repeat(65);
    for (name, sentence) in [
        ("", "Enter a name for the preset."),
        (long.as_str(), "The name can have at most 64 characters."),
        ("a\u{7}b", "The name has a hidden character. Take it out."),
        (
            "Balanced",
            "One of SixStar's presets already has that name.",
        ),
    ] {
        run.handle(Event::SubmitPreset(name.to_owned()));
        let shown = run.until(sentence, |screen| {
            form_of(screen)
                == Some(GraphicsForm::Save {
                    refused: Some(sentence.to_owned()),
                })
        });
        assert_eq!(shown.more.graphics.own, None, "{name:?}");
        assert!(home.settings().own_presets.is_empty(), "{name:?}");
    }
    run.handle(Event::SubmitPreset("Mine".to_owned()));
    let shown = run.until("the saved preset", |screen| {
        screen.more.graphics.form.is_none() && screen.more.graphics.own.as_deref() == Some("Mine")
    });
    assert_eq!(home.settings().profile, Profile::own("Mine".to_owned()));
    let saved = home.settings().own_presets;
    assert_eq!(saved.len(), 1);
    assert_eq!(
        saved[0].settings.get("LARP_RESOLUTION").map(String::as_str),
        Some("3840x2160")
    );
    let resolution = shown
        .more
        .graphics
        .rows
        .iter()
        .find(|row| row.name == "LARP_RESOLUTION")
        .expect("the resolution row");
    assert_eq!(resolution.source, Some(Source::Own));
    assert!(resolution.next_start, "larp takes a size at its start");
    assert_eq!(
        shown.picture.profiles.last().map(String::as_str),
        Some("Mine")
    );
    assert_eq!(shown.picture.own.last(), Some(&true));
    assert_eq!(shown.picture.chosen, 5);
    assert_eq!(shown.picture.reason, Reason::ChosenByPerson);
    assert_eq!(shown.picture.line, None);
    assert_eq!(shown.picture.frames, None);

    // A second own preset of another name; its name is refused ignoring case in the save form.
    run.handle(Event::OpenSavePreset);
    run.until("another form", |screen| {
        form_of(screen) == Some(GraphicsForm::Save { refused: None })
    });
    run.handle(Event::SubmitPreset("mine".to_owned()));
    run.until("the duplicate refusal", |screen| {
        form_of(screen)
            == Some(GraphicsForm::Save {
                refused: Some("Another of your presets already has that name.".into()),
            })
    });
    run.handle(Event::ClosePresetForm);
    run.until("the form closed", |screen| {
        screen.more.graphics.form.is_none()
    });

    // A single change over the own preset, then UPDATE saves it and clears the change.
    run.handle(Event::SetGraphics("stretch".into(), "1".into()));
    let shown = run.until("the single change", |screen| {
        screen.more.graphics.has_changes
            && screen
                .more
                .graphics
                .rows
                .iter()
                .any(|row| row.name == "stretch" && row.source == Some(Source::Person))
    });
    assert!(
        !graphics_row(&shown, "stretch")
            .source_tip
            .contains("Preset:"),
        "the preset sets no value to name"
    );
    run.handle(Event::UpdatePreset);
    let shown = run.until("updated", |screen| {
        !screen.more.graphics.has_changes
            && screen
                .more
                .graphics
                .rows
                .iter()
                .any(|row| row.name == "stretch" && row.source == Some(Source::Own))
    });
    assert!(shown.more.graphics.own.is_some());
    let settings = home.settings();
    assert!(settings.profile_switches.is_empty());
    assert_eq!(
        settings.own_presets[0]
            .settings
            .get("stretch")
            .map(String::as_str),
        Some("1")
    );

    // A change over a value the own preset sets stands beside that value, and going back to the
    // preset's own value clears the change.
    run.handle(Event::SetGraphics("stretch".into(), "0".into()));
    let shown = run.until("the change over the own preset", |screen| {
        screen
            .more
            .graphics
            .rows
            .iter()
            .any(|row| row.name == "stretch" && row.source == Some(Source::Person))
    });
    let tip = &graphics_row(&shown, "stretch").source_tip;
    assert!(tip.contains("Preset: 1."), "the preset's value: {tip}");
    run.handle(Event::SetGraphics("stretch".into(), "1".into()));
    run.until("the own value again", |screen| {
        !screen.more.graphics.has_changes
            && screen
                .more
                .graphics
                .rows
                .iter()
                .any(|row| row.name == "stretch" && row.source == Some(Source::Own))
    });

    // Play starts the own preset's values.
    run.saves_read();
    run.handle(Event::Play);
    run.until("the game ended", |screen| {
        screen.stage == Stage::Closed || screen.stage == Stage::Stopped
    });
    let menu = fs::read_to_string(title_folder(&home).join("menu_style.ini"))
        .expect("the menu style file of the own preset");
    assert!(
        menu.lines().any(|line| line.trim() == "stretch = 1"),
        "{menu:?}"
    );

    // Rename the chosen preset; the choice follows it.
    run.handle(Event::OpenRenamePreset);
    run.until("the rename form", |screen| {
        form_of(screen)
            == Some(GraphicsForm::Rename {
                from: "Mine".into(),
                refused: None,
            })
    });
    run.handle(Event::SubmitPreset("Renamed".to_owned()));
    let shown = run.until("renamed", |screen| {
        screen.more.graphics.own.as_deref() == Some("Renamed")
    });
    assert!(shown.more.graphics.form.is_none());
    assert_eq!(home.settings().profile, Profile::own("Renamed".to_owned()));
    assert_eq!(home.settings().own_presets[0].name, "Renamed");
    assert!(shown.picture.profiles.iter().any(|name| name == "Renamed"));
    drop(run);

    // All of it survives a restart.
    let mut run = Run::start_with(&home, &check(), parts());
    let shown = run.until("the own preset after a restart", |screen| {
        screen.more.graphics.own.as_deref() == Some("Renamed")
            && screen.picture.profiles.iter().any(|name| name == "Renamed")
    });
    assert_eq!(home.settings().profile, Profile::own("Renamed".to_owned()));
    assert_eq!(
        home.settings().own_presets[0]
            .settings
            .get("stretch")
            .map(String::as_str),
        Some("1")
    );
    assert!(
        shown
            .more
            .graphics
            .rows
            .iter()
            .any(|row| row.name == "stretch" && row.source == Some(Source::Own))
    );

    // Back to recommended returns to the automatic pick and leaves the own preset saved.
    run.handle(Event::Recommended(Section::Graphics));
    // The own preset stays on offer, after SixStar's five.
    let shown = run.until("back to recommended", |screen| {
        screen.more.graphics.own.is_none()
            && screen.picture.own == [false, false, false, false, false, true]
    });
    assert_eq!(
        shown.picture.profiles.last().map(String::as_str),
        Some("Renamed")
    );
    assert_eq!(home.settings().profile, Profile::automatic());
    assert!(home.settings().profile_switches.is_empty());
    assert_eq!(home.settings().own_presets.len(), 1);
    assert_eq!(home.settings().own_presets[0].name, "Renamed");
    assert_ne!(shown.picture.chosen, 5);
    // Choosing the own preset again from Play picks it.
    run.handle(Event::PickProfile(5));
    run.until("the own preset chosen again", |screen| {
        screen.more.graphics.own.as_deref() == Some("Renamed")
    });

    // Delete returns to the automatic pick and removes it from the file.
    run.handle(Event::DeletePreset("Renamed".to_owned()));
    let shown = run.until("deleted", |screen| {
        screen.more.graphics.own.is_none() && screen.picture.own.iter().all(|own| !own)
    });
    assert_eq!(home.settings().profile, Profile::automatic());
    assert_eq!(home.settings().own_presets, Vec::new());
    assert_eq!(shown.picture.profiles.len(), 5);
}

/// H14: a switch changed under a preset of the person's own that does not list it shows the
/// pencil and the undo arrow, and its source tip says "Yours."; the change reaches the game.
#[test]
fn a_switch_changed_under_an_own_preset_that_lacks_it_is_the_persons() {
    let home = Home::new("presets-own-unlisted-switch");
    let mut settings = picked(&home);
    settings.profile = Profile::own("Mine".to_owned());
    settings.own_presets = vec![OwnPreset::new(
        "Mine".to_owned(),
        BTreeMap::from([("stretch".to_owned(), "1".to_owned())]),
    )];
    keep(&home, &settings);
    say(&home, "stand-in.sh", "exit 0");
    let mut run = Run::start_with(&home, &check(), parts());
    let shown = run.until("the own preset's rows", |screen| {
        screen.more.graphics.own.as_deref() == Some("Mine")
            && screen
                .more
                .graphics
                .rows
                .iter()
                .any(|row| row.name == "volumetrics_raymarch_resolution_unclamped")
    });
    let row = graphics_row(&shown, "volumetrics_raymarch_resolution_unclamped");
    assert_eq!(row.source, Some(Source::Default));
    assert_eq!(row.value, "Default");
    assert!(!row.changed && !row.undo);
    run.handle(Event::SetGraphics(
        "volumetrics_raymarch_resolution_unclamped".to_owned(),
        "on".to_owned(),
    ));
    let shown = run.until("the flipped switch", |screen| {
        graphics_row(screen, "volumetrics_raymarch_resolution_unclamped").undo
    });
    let row = graphics_row(&shown, "volumetrics_raymarch_resolution_unclamped");
    assert_eq!(row.source, Some(Source::Person));
    assert_eq!(row.value, "on");
    assert!(row.changed);
    assert_eq!(row.tip, "Fog at full resolution.");
    assert_eq!(row.source_tip, "Yours.");
    assert_eq!(row.description, "Fog at full resolution. Yours.");
    assert_eq!(
        home.settings()
            .profile_switches
            .get("volumetrics_raymarch_resolution_unclamped")
            .map(String::as_str),
        Some("on")
    );
    // The change reaches the game's settings file at the next start.
    run.saves_read();
    run.handle(Event::Play);
    run.until("the game ended", |screen| {
        screen.stage == Stage::Closed || screen.stage == Stage::Stopped
    });
    let file =
        fs::read_to_string(title_folder(&home).join("settings.ini")).expect("larp's settings file");
    assert!(
        file.contains("volumetrics_raymarch_resolution_unclamped = on"),
        "{file:?}"
    );
}

/// W9-b, U20: importing applies only the single changes, keeps the chosen preset, counts the
/// keys left out and refuses a file that is no settings file, too large or unreadable.
#[test]
fn import_changes_only_the_single_changes_and_counts_what_it_left_out() {
    let home = Home::new("presets-import");
    let mut settings = picked(&home);
    settings.profile = Profile::named("balanced".to_owned());
    keep(&home, &settings);
    let mut run = Run::start_with(&home, &check(), parts());
    let shown = graphics_ready(&mut run);
    assert_eq!(shown.picture.chosen, 2);

    // One change of the person's before the import survives it.
    run.handle(Event::SetGraphics("stretch".into(), "1".into()));
    run.until("the change", |screen| {
        screen
            .more
            .graphics
            .rows
            .iter()
            .any(|row| row.name == "stretch" && row.source == Some(Source::Person))
    });

    let file = home.root.join("import.ini");
    fs::write(
        &file,
        "[larp-settings]\nformat = larp-settings\nversion = 1\n\n[settings]\nframe_rate = 30\n\
         gamma = 15\nhdr = 1\nstream_budget = 4096\nunknown_key = 1\n\n[menu]\nstyle = new\n\n\
         [controls]\nenabled = 0\nsensitivity = 1.50\n",
    )
    .expect("write the import file");
    // Without a portal, IMPORT opens the typed-path box.
    run.handle(Event::Import);
    run.until("the typed import path", |screen| {
        matches!(form_of(screen), Some(GraphicsForm::ImportPath { .. }))
    });
    run.handle(Event::ImportPath(file.to_string_lossy().into_owned()));
    let shown = run.until("the import line", |screen| {
        screen.more.graphics.notice.as_ref().is_some_and(|notice| {
            notice
                .text
                .starts_with("Imported 5 settings. 3 settings left out.")
        })
    });
    assert!(
        shown
            .more
            .graphics
            .notice
            .as_ref()
            .is_some_and(|notice| !notice.failed)
    );
    let after = home.settings();
    assert_eq!(after.profile, Profile::named("balanced".to_owned()));
    let changes = after.profile_switches;
    assert_eq!(
        changes.get("LARP_FRAME_RATE").map(String::as_str),
        Some("30")
    );
    assert_eq!(changes.get("gamma").map(String::as_str), Some("15"));
    assert_eq!(changes.get("style").map(String::as_str), Some("new"));
    assert_eq!(changes.get("enabled").map(String::as_str), Some("off"));
    assert_eq!(changes.get("sensitivity").map(String::as_str), Some("1.5"));
    assert_eq!(changes.get("stretch").map(String::as_str), Some("1"));
    assert!(!changes.contains_key("LARP_HDR"));
    assert!(!changes.contains_key("stream_budget"));
    assert!(!changes.contains_key("unknown_key"));
    assert_eq!(shown.picture.chosen, 2);
    for row in &shown.more.graphics.rows {
        if matches!(row.name.as_str(), "LARP_FRAME_RATE" | "gamma" | "style") {
            assert_eq!(row.source, Some(Source::Person), "{}", row.name);
            assert!(row.changed, "{}", row.name);
        }
    }

    // Files that are not usable settings files change nothing and say so. No two in a row say the
    // same, so each answer is waited for.
    let before = home.settings();
    let large = home.root.join("large.ini");
    fs::write(&large, vec![b'a'; export::MAX_BYTES + 1]).expect("write the large file");
    let binary = home.root.join("binary.ini");
    fs::write(&binary, [0x80, 0x81, 0x82]).expect("write the binary file");
    let other = home.root.join("other.txt");
    fs::write(&other, "just some words\n").expect("write the other file");
    let missing = home.root.join("missing.ini");
    for (path, sentence) in [
        (
            large.as_path(),
            "That file is too large to be a settings file.",
        ),
        (binary.as_path(), "That file isn't a settings file."),
        (
            missing.as_path(),
            "Couldn't read that file. Choose a file you exported.",
        ),
        (other.as_path(), "That file isn't a settings file."),
    ] {
        run.handle(Event::ImportPath(path.to_string_lossy().into_owned()));
        let shown = run.until(sentence, |screen| {
            screen
                .more
                .graphics
                .notice
                .as_ref()
                .is_some_and(|notice| notice.text == sentence && notice.failed)
        });
        assert!(shown.more.graphics.form.is_none());
        assert_eq!(home.settings(), before, "{path:?}");
    }

    // Cancelling says nothing.
    run.handle(Event::Import);
    run.until("the typed import path", |screen| {
        matches!(form_of(screen), Some(GraphicsForm::ImportPath { .. }))
    });
    run.handle(Event::ClosePresetForm);
    run.until("the cancelled import", |screen| {
        screen.more.graphics.form.is_none() && screen.more.graphics.notice.is_none()
    });
}

/// W7-h: an import that skips a name the Proton page's switches own says why, in one sentence
/// after the count, once however many such names there are; a skip of another kind adds nothing.
#[test]
fn an_import_that_skips_a_proton_page_switch_says_why_once() {
    let home = Home::new("presets-import-switches");
    keep(&home, &picked(&home));
    let mut run = Run::start_with(&home, &check(), parts());
    graphics_ready(&mut run);
    let import = |run: &mut Run, name: &str, text: &str, prefix: &str| -> String {
        let file = home.root.join(name);
        fs::write(&file, text).expect("write the import file");
        run.handle(Event::Import);
        run.until("the typed import path", |screen| {
            matches!(form_of(screen), Some(GraphicsForm::ImportPath { .. }))
        });
        run.handle(Event::ImportPath(file.to_string_lossy().into_owned()));
        let shown = run.until("the import line", |screen| {
            screen
                .more
                .graphics
                .notice
                .as_ref()
                .is_some_and(|notice| !notice.failed && notice.text.starts_with(prefix))
        });
        shown.more.graphics.notice.expect("the notice").text
    };
    let many = import(
        &mut run,
        "many.ini",
        "[larp-settings]\nformat = larp-settings\nversion = 1\n[settings]\ngamma = 12\n\
         PROTON_ENABLE_HDR = 1\nPROTON_NO_NTSYNC = 1\nhdr = on\nunknown_key = 1\n",
        "Imported 1 setting. 4 settings left out.",
    );
    let many_reason = many
        .strip_prefix("Imported 1 setting. 4 settings left out.")
        .expect("the count first");
    let sentence = many_reason.trim();
    assert!(
        many_reason.starts_with(' ') && sentence.ends_with('.'),
        "a sentence after the count: {many:?}"
    );
    assert_eq!(many.matches(sentence).count(), 1, "{many:?}");

    let one = import(
        &mut run,
        "one.ini",
        "[larp-settings]\nformat = larp-settings\nversion = 1\n[settings]\ngamma = 12\n\
         PROTON_ENABLE_HDR = 1\nunknown_key = 1\n",
        "Imported 1 setting. 2 settings left out.",
    );
    assert_eq!(
        one.strip_prefix("Imported 1 setting. 2 settings left out."),
        Some(many_reason),
        "the same reason sentence once, however many names: {one:?}"
    );

    let plain = import(
        &mut run,
        "plain.ini",
        "[larp-settings]\nformat = larp-settings\nversion = 1\n[settings]\ngamma = 12\n\
         stream_budget = 4096\nunknown_key = 1\n",
        "Imported 1 setting. 2 settings left out.",
    );
    assert_eq!(plain, "Imported 1 setting. 2 settings left out.");

    let changes = home.settings().profile_switches;
    assert_eq!(changes.get("gamma").map(String::as_str), Some("12"));
    for name in ["PROTON_ENABLE_HDR", "PROTON_NO_NTSYNC", "LARP_HDR"] {
        assert!(!changes.contains_key(name), "{name} was applied");
    }
}

/// K1: a valid settings file whose only known names the Proton page's switches own is still a
/// settings file: it says nothing was imported, counts the names left out and gives the reason.
/// A file naming no name the table knows stays refused as not a settings file.
#[test]
fn an_import_of_only_proton_page_names_is_still_a_settings_file() {
    let home = Home::new("presets-import-proton-only");
    keep(&home, &picked(&home));
    let mut run = Run::start_with(&home, &check(), parts());
    graphics_ready(&mut run);
    let import = |run: &mut Run, name: &str, text: &str| {
        let file = home.root.join(name);
        fs::write(&file, text).expect("write the import file");
        run.handle(Event::Import);
        run.until("the typed import path", |screen| {
            matches!(form_of(screen), Some(GraphicsForm::ImportPath { .. }))
        });
        run.handle(Event::ImportPath(file.to_string_lossy().into_owned()));
    };

    // The reason sentence a normal import that leaves a Proton-page name out carries.
    import(
        &mut run,
        "mixed.ini",
        "[larp-settings]\nformat = larp-settings\nversion = 1\n[settings]\ngamma = 12\nhdr = on\n",
    );
    let mixed = run.until("the mixed import", |screen| {
        screen
            .more
            .graphics
            .notice
            .as_ref()
            .is_some_and(|notice| !notice.failed && notice.text.contains("left out"))
    });
    let mixed_text = mixed.more.graphics.notice.expect("the notice").text;
    let reason = mixed_text
        .find("The Proton page")
        .map(|at| mixed_text[at..].to_owned())
        .expect("the Proton page reason");
    let before = home.settings();

    import(
        &mut run,
        "hdr-only.ini",
        "[larp-settings]\nformat = larp-settings\nversion = 1\n[settings]\nhdr = on\n",
    );
    let shown = run.until("the proton-only import notice", |screen| {
        screen.more.graphics.notice.as_ref().is_some_and(|notice| {
            !notice.failed && notice.text != mixed_text && notice.text.ends_with(&reason)
        })
    });
    let notice = shown.more.graphics.notice.expect("the notice");
    assert!(
        !notice.text.starts_with("Imported"),
        "a zero import is not a count of imported settings: {:?}",
        notice.text
    );
    assert_eq!(
        home.settings(),
        before,
        "the proton-only import changed settings"
    );

    import(
        &mut run,
        "unknown-only.ini",
        "[larp-settings]\nformat = larp-settings\nversion = 1\n[settings]\nunknown_key = 1\n",
    );
    let shown = run.until("the unknown-only refusal", |screen| {
        screen.more.graphics.notice.as_ref().is_some_and(|notice| {
            notice.failed && notice.text == "That file isn't a settings file."
        })
    });
    assert_eq!(
        shown.more.graphics.notice.expect("the notice").text,
        "That file isn't a settings file."
    );
    assert_eq!(home.settings(), before);
}

/// W9-a, W9-b: the desktop's save dialog and file chooser through the portal.
#[test]
fn export_and_import_go_through_the_portal() {
    let home = Home::new("presets-portal");
    keep(&home, &picked(&home));
    let bus = Bus::start(&home.root);
    let target = home.root.join("portal-export.ini");
    let import_path = home.root.join("portal-import.ini");
    fs::write(
        &import_path,
        "[larp-settings]\nformat = larp-settings\nversion = 1\n\n[settings]\ngamma = 9\n",
    )
    .expect("write the import file");
    let asked = portal(
        &bus,
        Answer::InTurn(vec![
            format!("file://{}", target.display()),
            format!("file://{}", import_path.display()),
        ]),
    );
    let mut run = Run::start_with(
        &home,
        &check(),
        Setup {
            portal: Portal::at(bus.address.clone()),
            ..parts()
        },
    );
    graphics_ready(&mut run);
    run.handle(Event::Export);
    let told = asked
        .recv_timeout(Duration::from_secs(20))
        .expect("the portal was asked");
    assert_eq!(told.method, "SaveFile");
    assert_eq!(told.title, "Export settings");
    assert_eq!(
        told.current_name.as_deref(),
        Some("larp-settings-export.ini")
    );
    let shown =
        run.until("the exported file", |screen| {
            screen.more.graphics.notice.as_ref().is_some_and(|notice| {
                notice.text == "Saved to ~/portal-export.ini." && !notice.failed
            })
        });
    assert!(shown.more.graphics.form.is_none());
    let bytes = fs::read(&target).expect("the exported file");
    let parsed = export::parse(&bytes).expect("an export larp can read");
    assert_eq!(parsed.skipped, 0);
    assert!(
        parsed
            .settings
            .iter()
            .any(|setting| setting.name() == "LARP_RESOLUTION" && setting.value() == "3840x2160")
    );

    // IMPORT through the portal applies the file without a typed box.
    run.handle(Event::Import);
    let told = asked
        .recv_timeout(Duration::from_secs(20))
        .expect("the portal was asked");
    assert_eq!(told.method, "OpenFile");
    assert_eq!(told.title, "Import settings");
    let shown = run.until("the imported setting", |screen| {
        screen
            .more
            .graphics
            .notice
            .as_ref()
            .is_some_and(|notice| notice.text == "Imported 1 setting." && !notice.failed)
    });
    assert!(shown.more.graphics.form.is_none());
    assert_eq!(
        home.settings()
            .profile_switches
            .get("gamma")
            .map(String::as_str),
        Some("9")
    );
}

/// W9-a, W9-b: cancelling either desktop dialog writes nothing and says nothing.
#[test]
fn a_cancelled_portal_choice_writes_and_says_nothing() {
    let home = Home::new("presets-portal-cancel");
    keep(&home, &picked(&home));
    let bus = Bus::start(&home.root);
    let asked = portal(&bus, Answer::Cancelled);
    let mut run = Run::start_with(
        &home,
        &check(),
        Setup {
            portal: Portal::at(bus.address.clone()),
            ..parts()
        },
    );
    graphics_ready(&mut run);
    for (event, method) in [(Event::Export, "SaveFile"), (Event::Import, "OpenFile")] {
        run.handle(event);
        let told = asked
            .recv_timeout(Duration::from_secs(20))
            .expect("the portal was asked");
        assert_eq!(told.method, method);
        run.handle(Event::OpenSettings);
        let shown = run.until("the silent cancel", |screen| {
            matches!(screen.page, Page::Settings(_))
                && screen.more.graphics.form.is_none()
                && screen.more.graphics.notice.is_none()
        });
        assert!(shown.more.graphics.notice.is_none(), "{method}");
        run.handle(Event::Back);
        run.until("back on Play", |screen| screen.page == Page::Main);
    }
    assert_eq!(
        fs::read_dir(&home.root)
            .expect("the home folder")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".ini"))
            .count(),
        0
    );
    assert_eq!(
        home.settings().profile_switches,
        std::collections::BTreeMap::new()
    );
}

/// W9-a: exporting writes the table's bytes where the person asks, leaves no partial file on a
/// failure, and says where the file lies.
#[test]
fn export_writes_the_file_whole_and_says_where_it_lies() {
    let home = Home::new("presets-export");
    keep(&home, &picked(&home));
    let mut run = Run::start_with(&home, &check(), parts());
    graphics_ready(&mut run);
    let exports = home.root.join("exports");
    fs::create_dir_all(&exports).expect("create the export folder");
    let target = exports.join("larp-settings-export.ini");
    run.handle(Event::Export);
    run.until("the typed export path", |screen| {
        matches!(form_of(screen), Some(GraphicsForm::ExportPath { .. }))
    });
    run.handle(Event::ExportPath(target.to_string_lossy().into_owned()));
    let shown = run.until("the export line", |screen| {
        screen.more.graphics.notice.as_ref().is_some_and(|notice| {
            notice.text == "Saved to ~/exports/larp-settings-export.ini." && !notice.failed
        })
    });
    assert!(shown.more.graphics.form.is_none());
    let bytes = fs::read(&target).expect("the exported file");
    let text = String::from_utf8(bytes.clone()).expect("UTF-8 export");
    assert!(text.starts_with("[larp-settings]\nformat = larp-settings\nversion = 1\n"));
    assert!(text.contains("resolution = 3840x2160"), "{text}");
    assert!(text.contains("upscaler = fsr"), "{text}");
    assert!(!text.contains("stream_budget") && !text.contains("card_budget"));
    assert!(!text.contains("hdr ="));
    let parsed = export::parse(&bytes).expect("our own export parses");
    assert_eq!(parsed.skipped, 0);
    assert!(
        parsed
            .settings
            .iter()
            .any(|setting| setting.name() == "LARP_UPSCALER" && setting.value() == "fsr")
    );

    // A folder is not a file: an error sentence and no partial file beside it.
    run.handle(Event::Export);
    run.until("the typed export path", |screen| {
        matches!(form_of(screen), Some(GraphicsForm::ExportPath { .. }))
    });
    run.handle(Event::ExportPath(exports.to_string_lossy().into_owned()));
    run.until("the folder refusal", |screen| {
        screen.more.graphics.notice.as_ref().is_some_and(|notice| {
            notice.text == "That place isn't a file. Choose another one." && notice.failed
        })
    });
    let left: Vec<_> = fs::read_dir(&exports)
        .expect("the export folder")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    assert_eq!(left, [target.file_name().expect("a name")]);

    // A folder that is not there is not made: the error leaves no file at all.
    let missing = home.root.join("not-there/out.ini");
    run.handle(Event::ExportPath(missing.to_string_lossy().into_owned()));
    run.until("the missing folder refusal", |screen| {
        screen.more.graphics.notice.as_ref().is_some_and(|notice| {
            notice.text == "Couldn't save the settings file there. Check the folder and try again."
                && notice.failed
        })
    });
    assert!(!home.root.join("not-there").exists());

    // A file of the person's own is asked about first, and stays unless they say yes.
    fs::write(&target, "a file of their own").expect("write their file");
    for is_agreed in [false, true] {
        run.handle(Event::Export);
        run.until("the typed export path", |screen| {
            matches!(form_of(screen), Some(GraphicsForm::ExportPath { .. }))
        });
        run.handle(Event::ExportPath(target.to_string_lossy().into_owned()));
        let asked = run.until("the question", |screen| screen.replacing.is_some());
        let question = asked.replacing.expect("a question");
        assert_eq!(
            (&*question.title, &*question.text),
            (
                "Replace larp-settings-export.ini?",
                "The one in ~/exports is lost for good."
            )
        );
        assert_eq!(
            fs::read_to_string(&target).expect("their file"),
            "a file of their own"
        );
        run.handle(Event::AnswerReplace(question.number, is_agreed));
        let answered = run.until("the answer", |screen| {
            screen.replacing.is_none() && form_of(screen).is_none()
        });
        assert_eq!(answered.more.graphics.notice.is_some(), is_agreed);
    }
    assert_eq!(fs::read(&target).expect("the export"), bytes);
}

/// graphics.md: after a game ends with changed settings the question asks once for the save set
/// the next start uses; KEEP saves the changes and the question stays silent afterwards.
#[test]
fn a_game_changed_setting_is_asked_once_and_keep_is_silent() {
    let home = Home::new("presets-changed-keep");
    keep(&home, &picked(&home));
    write_larp(&home, "settings.ini", "gamma = 12\nframe_rate = 30\n");
    let mut run = Run::start_with(&home, &check(), parts());
    let shown = run.until("the question", |screen| {
        screen.changes.showing && screen.changes.rows.len() == 2
    });
    let row = |label: &str| {
        shown
            .changes
            .rows
            .iter()
            .find(|row| row.label == label)
            .unwrap_or_else(|| panic!("no changed row {label}"))
    };
    assert_eq!(
        (
            row("Frame-rate cap").sixstar.as_str(),
            row("Frame-rate cap").game.as_str()
        ),
        ("60", "30")
    );
    assert_eq!(
        (row("Gamma").sixstar.as_str(), row("Gamma").game.as_str()),
        ("Default", "12")
    );
    assert_eq!(
        (shown.changes.busy, shown.changes.problem.as_deref()),
        (false, None)
    );

    // Escape closes it until the next opening.
    run.handle(Event::DismissChanges);
    run.until("dismissed", |screen| !screen.changes.showing);
    run.handle(Event::OpenSettings);
    let shown = run.until("still dismissed", |screen| {
        matches!(screen.page, Page::Settings(_)) && !screen.changes.showing
    });
    assert_eq!(shown.changes.rows, Vec::new());
    drop(run);

    // It comes back at the next opening, and KEEP saves the values as the person's changes.
    let mut run = Run::start_with(&home, &check(), parts());
    run.until("the question again", |screen| {
        screen.changes.showing && screen.changes.rows.len() == 2
    });
    run.handle(Event::KeepChanges);
    let shown = run.until("kept", |screen| {
        !screen.changes.showing && screen.more.unsaved.is_none() && screen.changes.rows.is_empty()
    });
    assert!(!shown.changes.showing);
    let settings = home.settings();
    assert_eq!(
        settings.profile_switches.get("gamma").map(String::as_str),
        Some("12")
    );
    assert_eq!(
        settings
            .profile_switches
            .get("LARP_FRAME_RATE")
            .map(String::as_str),
        Some("30")
    );
    drop(run);

    // A later opening finds nothing to ask.
    let mut run = Run::start_with(&home, &check(), parts());
    let shown = graphics_ready(&mut run);
    let screens = run.during(Duration::from_millis(400));
    assert!(
        !shown.changes.showing
            && screens
                .iter()
                .all(|screen| !screen.changes.showing && screen.changes.rows.is_empty()),
        "the question came back after KEEP: {screens:?}"
    );
}

/// graphics.md: GO BACK writes SixStar's values over the changes and records them; the next
/// opening asks nothing.
#[test]
fn go_back_restores_sixstars_values_and_records_them() {
    let home = Home::new("presets-changed-back");
    keep(&home, &picked(&home));
    let settings_file = write_larp(&home, "settings.ini", "gamma = 12\nframe_rate = 30\n");
    let mut run = Run::start_with(&home, &check(), parts());
    run.until("the question", |screen| {
        screen.changes.showing && screen.changes.rows.len() == 2
    });
    run.handle(Event::RestoreChanges);
    run.until("restored", |screen| {
        !screen.changes.showing && screen.changes.rows.is_empty()
    });
    assert!(home.settings().profile_switches.is_empty());
    let text = fs::read_to_string(&settings_file).expect("larp's settings file");
    assert!(
        text.lines().any(|line| line.trim() == "gamma = default"),
        "{text:?}"
    );
    assert!(
        text.lines().any(|line| line.trim() == "frame_rate = 60"),
        "{text:?}"
    );
    drop(run);
    let mut run = Run::start_with(&home, &check(), parts());
    let shown = graphics_ready(&mut run);
    let screens = run.during(Duration::from_millis(400));
    assert!(
        !shown.changes.showing && screens.iter().all(|screen| !screen.changes.showing),
        "the question came back after GO BACK: {screens:?}"
    );
}

/// The built-in list with `builds` signed by a key of the test's own, and the updates thread the
/// window reads it from, with the builds the list holds.
fn updates_with_builds(home: &Home, builds: Value) -> (Arc<Updates>, Vec<Build>) {
    let key = signed::Key::new();
    let built_in = include_str!("../../src/engine/list/built-in.json");
    let mut list: Value = serde_json::from_str(built_in).expect("the built-in list");
    list["serial"] = 1.into();
    list["builds"] = builds;
    let text = list.to_string();
    let signature = key.sign(text.as_bytes());
    let config = home.folders().config;
    let mut lists = Lists::open_from(&config, &key.public, built_in).expect("the test list");
    assert_eq!(
        lists.accept(text.as_bytes(), &signature).unwrap(),
        Accepted::New
    );
    let listed = lists.current().builds.clone();
    let updates =
        Arc::new(Updates::start(lists, &config, None, false, |_| {}).expect("the update thread"));
    (updates, listed)
}

/// Leaves `build` installed as 1.1.5 in `home`'s data folder and records the yes to its warning
/// in `settings`.
fn install_build(home: &Home, settings: &mut Settings, build: &Build) {
    let source = builds::Source::of(build);
    settings
        .warned_sources
        .insert(build.id.clone(), source.clone());
    let maker = home
        .folders()
        .data
        .join("tools")
        .join(format!("maker-{}", source.key()));
    fs::create_dir_all(maker.join("v1.1.5/files/bin")).expect("the build's folder");
    fs::write(maker.join("v1.1.5/files/bin/larp.exe"), b"MZ").expect("the program");
    fs::write(
        maker.join("v1.1.5/record.json"),
        json!({"sha256": "0".repeat(64), "kind": "Zip", "entries": []}).to_string(),
    )
    .expect("the version's record");
    fs::write(
        maker.join(".installed.json"),
        json!({
            "source": source,
            "name": build.name.clone(),
            "version": "v1.1.5",
            "published": 1,
            "fraction": "",
            "alternate": false,
            "sha256": "0".repeat(64),
        })
        .to_string(),
    )
    .expect("the installed record");
}

/// F1: with a build chosen that swaps sharpening 0.15 to 0.1 and leaves exposure unread, GO BACK
/// writes 0.1 and leaves the unread row's line and record as they were; KEEP leaves them too.
#[test]
fn a_builds_swaps_and_unread_rows_hold_in_go_back_and_keep() {
    let build = json!({
        "id": "vodka-continued",
        "name": "Vodka Continued",
        "line": "1.1.5.",
        "repository": "https://github.com/maker/vodka",
        "executable": "bin/larp.exe",
        "systems": ["linux"],
        "unread": ["exposure"],
        "swaps": {"LARP_SHARPENING": {"0.15": "0.1"}},
    });
    for (home_name, answer) in [
        ("build-rules-back", Event::RestoreChanges),
        ("build-rules-keep", Event::KeepChanges),
    ] {
        let home = Home::new(home_name);
        let (updates, listed) = updates_with_builds(&home, json!([build.clone()]));
        let mut settings = picked(&home);
        install_build(&home, &mut settings, &listed[0]);
        settings.build = Some("vodka-continued".to_owned());
        settings
            .profile_switches
            .insert("LARP_SHARPENING".to_owned(), "0.15".to_owned());
        keep(&home, &settings);
        let file = write_larp(
            &home,
            "settings.ini",
            "upscaler_sharpening = 0.3\nexposure = -0.5\n",
        );
        let setup = Setup {
            updates: Some(updates),
            ..parts()
        };
        let mut run = Run::start_with(&home, &check(), setup);
        let shown = run.until("the build's question", |screen| {
            screen.changes.showing
                && screen.changes.rows.len() == 1
                && screen.changes.rows[0].label == "Upscaler sharpening"
                && screen.changes.rows[0].sixstar == "0.1"
                && screen.changes.rows[0].game == "0.3"
        });
        assert_eq!(
            shown.changes.rows.len(),
            1,
            "the unread row was asked about"
        );
        let go_back = matches!(answer, Event::RestoreChanges);
        run.handle(answer);
        run.until("answered", |screen| {
            !screen.changes.showing && screen.changes.rows.is_empty()
        });
        let text = fs::read_to_string(&file).expect("larp's settings file");
        let exposure: Vec<&str> = text
            .lines()
            .filter(|line| line.starts_with("exposure ="))
            .collect();
        assert_eq!(exposure, ["exposure = -0.5"], "{text}");
        if go_back {
            assert!(
                text.lines()
                    .any(|line| line.trim() == "upscaler_sharpening = 0.1"),
                "{text}"
            );
        }
        let saved = home.settings();
        assert!(
            !saved.profile_switches.contains_key("exposure"),
            "{:?}",
            saved.profile_switches
        );
        let record = home
            .folders()
            .data
            .join("save-store/00000000/graphics.json");
        let marks = fs::read_to_string(&record).unwrap_or_default();
        assert!(!marks.contains("exposure"), "{marks}");
    }
}

/// F2: while the changed-in-game question stands, choosing another build asks again with the new
/// build's rows and swaps, replacing the question or taking it away.
#[test]
fn choosing_a_build_replaces_or_takes_away_the_standing_question() {
    let vodka = json!({
        "id": "vodka-continued",
        "name": "Vodka Continued",
        "line": "1.1.5.",
        "repository": "https://github.com/maker/vodka",
        "executable": "bin/larp.exe",
        "systems": ["linux"],
        "unread": ["exposure"],
        "swaps": {"LARP_SHARPENING": {"0.15": "0.1"}},
    });
    let quiet = json!({
        "id": "quiet",
        "name": "Quiet",
        "line": "1.0.",
        "repository": "https://github.com/maker/quiet",
        "executable": "bin/larp.exe",
        "systems": ["linux"],
        "unread": ["exposure", "LARP_SHARPENING"],
    });
    let home = Home::new("presets-build-switch-question");
    let (updates, listed) = updates_with_builds(&home, json!([vodka, quiet]));
    let mut settings = picked(&home);
    for build in &listed {
        install_build(&home, &mut settings, build);
    }
    settings
        .profile_switches
        .insert("LARP_SHARPENING".to_owned(), "0.15".to_owned());
    keep(&home, &settings);
    write_larp(
        &home,
        "settings.ini",
        "upscaler_sharpening = 0.3\nexposure = -0.5\n",
    );
    let setup = Setup {
        updates: Some(updates),
        ..parts()
    };
    let mut run = Run::start_with(&home, &check(), setup);
    let offered = |screen: &sixstar::ui::Screen, id: &str| {
        screen
            .builds
            .cards
            .iter()
            .any(|card| card.id == BuildRef::Id(id.to_owned()) && card.installed)
    };
    let shown = run.until("the question under larp", |screen| {
        screen.changes.showing
            && screen.changes.rows.len() == 2
            && screen.changes.rows.iter().any(|row| {
                row.label == "Upscaler sharpening" && row.sixstar == "0.15" && row.game == "0.3"
            })
            && offered(screen, "vodka-continued")
            && offered(screen, "quiet")
    });
    assert!(
        shown
            .changes
            .rows
            .iter()
            .any(|row| row.label == "Exposure (EV)"),
        "the unread row was not asked about under larp"
    );
    run.handle(Event::ChooseBuild(BuildRef::Id(
        "vodka-continued".to_owned(),
    )));
    let shown = run.until("the build's question", |screen| {
        screen.changes.showing
            && screen.changes.rows.len() == 1
            && screen.changes.rows[0].label == "Upscaler sharpening"
            && screen.changes.rows[0].sixstar == "0.1"
            && screen.changes.rows[0].game == "0.3"
    });
    assert_eq!(shown.changes.rows.len(), 1);
    run.handle(Event::ChooseBuild(BuildRef::Id("quiet".to_owned())));
    run.until("no question for the quiet build", |screen| {
        !screen.changes.showing && screen.changes.rows.is_empty()
    });
}

/// W2 brief, join-engine.md, F4: KEEP leaves a taken value recorded only once the settings file
/// can be saved; if it cannot, the question stays with its changes and says so, and the next
/// opening asks again rather than losing the game's value.
#[test]
fn a_keep_whose_settings_cannot_be_saved_asks_again_and_loses_nothing() {
    let home = Home::new("presets-keep-unsaved");
    keep(&home, &picked(&home));
    write_larp(&home, "settings.ini", "gamma = 12\nframe_rate = 30\n");
    let mut run = Run::start_with(&home, &check(), parts());
    let shown = run.until("the question", |screen| {
        screen.changes.showing && screen.changes.rows.len() == 2
    });
    let rows = shown.changes.rows.clone();
    // The window has recorded the data folder it uses; the save of the kept change is the one
    // that cannot be written.
    let settings_file = home.folders().config.join("settings.json");
    let before = fs::read(&settings_file).expect("the settings file");
    let blocker = home.folders().config.join("settings.json.tmp");
    fs::create_dir_all(blocker.join("in-the-way")).expect("block the save");
    run.handle(Event::KeepChanges);
    let shown = run.until("the unsaved keep", |screen| {
        screen.more.unsaved == Some(Spot::Preset)
            && screen.changes.problem.as_deref() == Some("Couldn't save changes.")
    });
    assert!(
        shown.changes.showing,
        "the question closed though the settings were not saved"
    );
    assert_eq!(shown.changes.rows, rows, "the question lost its changes");
    assert_eq!(
        fs::read(&settings_file).expect("the settings file"),
        before,
        "the settings file changed without being saved"
    );
    assert!(home.settings().profile_switches.is_empty());
    let record = home
        .folders()
        .data
        .join("save-store/00000000/graphics.json");
    let text = fs::read_to_string(&record).expect("the record");
    assert!(
        !text.contains("\"gamma\"") && !text.contains("\"LARP_FRAME_RATE\""),
        "a taken value was recorded before the settings were saved: {text}"
    );
    drop(run);
    fs::remove_dir_all(&blocker).expect("free the way");
    let mut run = Run::start_with(&home, &check(), parts());
    run.until("the same question at the next opening", |screen| {
        screen.changes.showing && screen.changes.rows.len() == 2
    });
    run.handle(Event::KeepChanges);
    run.until("the kept values saved", |screen| {
        !screen.changes.showing && screen.changes.rows.is_empty()
    });
    let saved = home.settings();
    assert_eq!(
        saved.profile_switches.get("gamma").map(String::as_str),
        Some("12")
    );
    assert_eq!(
        saved
            .profile_switches
            .get("LARP_FRAME_RATE")
            .map(String::as_str),
        Some("30")
    );
}

/// graphics.md: a game that changes larp's settings asks after it ends, and the next unchanged
/// game asks nothing.
#[test]
fn a_game_that_changes_settings_asks_after_it_ends_and_an_unchanged_one_does_not() {
    let home = Home::new("presets-after-game");
    keep(&home, &picked(&home));
    let settings_file = title_folder(&home).join("settings.ini");
    say(
        &home,
        "stand-in.sh",
        &format!("echo 'gamma = 14' >> '{}'\nexit 0", settings_file.display()),
    );
    let mut run = Run::start_with(&home, &check(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    run.until("the game ended", |screen| {
        screen.stage == Stage::Closed || screen.stage == Stage::Stopped
    });
    let shown = run.until("the question after the game", |screen| {
        screen.changes.showing
            && screen
                .changes
                .rows
                .iter()
                .any(|row| row.label == "Gamma" && row.game == "14")
    });
    assert_eq!(shown.changes.rows.len(), 1);
    run.handle(Event::KeepChanges);
    run.until("kept", |screen| {
        !screen.changes.showing
            && home
                .settings()
                .profile_switches
                .get("gamma")
                .map(String::as_str)
                == Some("14")
    });

    // The next game changes nothing: no question comes back.
    say(&home, "stand-in.sh", "exit 0");
    run.saves_read();
    run.handle(Event::Play);
    run.until("the unchanged game ended", |screen| {
        screen.stage == Stage::Closed || screen.stage == Stage::Stopped
    });
    run.handle(Event::Back);
    let shown = run.until("after the unchanged game", |screen| {
        screen.page == Page::Main && !screen.changes.showing && screen.changes.rows.is_empty()
    });
    assert!(!shown.changes.showing);
    let screens = run.during(Duration::from_millis(300));
    assert!(screens.iter().all(|screen| !screen.changes.showing));
}

/// W2 brief: a start refused by larp's settings files says so in a sentence of its own, never as
/// the launcher's own fault, and leaves what is in the way as it was.
#[test]
fn a_start_refused_by_the_settings_files_says_so() {
    const IN_THE_WAY: &str = "A link or folder is in the way of the game's settings files. Move it out, then press Play again.";
    const TOO_LARGE: &str = "The game's settings file is too large to read. Shrink or remove it, then press Play again.";
    const UNREADABLE: &str = "The game's settings files can't be read. Check them in the data folder, then press Play again.";
    const FAULT: &str = "Internal error. Send the report from Logs.";

    // The save check stands before the settings files and sees a link in the save folder first.
    const SAVE_LINKS: &str = "Remove links and special files from the save folder first.";

    // A link in place of settings.ini.
    let home = Home::new("presets-refused-link");
    keep(&home, &picked(&home));
    fs::create_dir_all(title_folder(&home)).expect("the title's folder");
    let target = home.root.join("outside.ini");
    fs::write(&target, "gamma = 12\n").expect("write the link's target");
    std::os::unix::fs::symlink(&target, title_folder(&home).join("settings.ini"))
        .expect("link in place of settings.ini");
    let mut run = Run::start_with(&home, &check(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    let shown = run.until("the link refusal", |screen| {
        matches!(
            &screen.stage,
            Stage::Blocked(sentence) | Stage::Failed(sentence) if sentence == SAVE_LINKS
        )
    });
    assert_ne!(shown.stage, Stage::Failed(FAULT.to_owned()));
    assert_eq!(
        fs::read_to_string(&target).expect("the link's target"),
        "gamma = 12\n"
    );
    drop(run);

    // A link in place of the record the start keeps outside the save folder: the save check
    // leaves it alone, and the settings files refuse it themselves.
    let home = Home::new("presets-refused-record-link");
    keep(&home, &picked(&home));
    let record = record_folder(&home);
    fs::create_dir_all(&record).expect("the record's folder");
    let target = home.root.join("outside-graphics.json");
    fs::write(&target, "{}").expect("write the link's target");
    std::os::unix::fs::symlink(&target, record.join("graphics.json"))
        .expect("link in place of the record");
    let mut run = Run::start_with(&home, &check(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    run.until("the record link refusal", |screen| {
        screen.stage == Stage::Failed(IN_THE_WAY.to_owned())
    });
    assert_eq!(
        fs::read_to_string(&target).expect("the link's target"),
        "{}"
    );
    drop(run);

    // A folder in place of settings.ini: the save check reads an empty folder in the save tree
    // and the settings files refuse it themselves.
    let home = Home::new("presets-refused-folder");
    keep(&home, &picked(&home));
    fs::create_dir_all(title_folder(&home).join("settings.ini")).expect("a folder in the way");
    let mut run = Run::start_with(&home, &check(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    run.until("the folder refusal", |screen| {
        screen.stage == Stage::Failed(IN_THE_WAY.to_owned())
    });
    drop(run);

    // A folder in place of the new file the start writes beside settings.ini.
    let home = Home::new("presets-refused-temporary");
    keep(&home, &picked(&home));
    fs::create_dir_all(title_folder(&home).join("settings.ini.new"))
        .expect("a folder at the temporary name");
    let mut run = Run::start_with(&home, &check(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    run.until("the temporary name refusal", |screen| {
        screen.stage == Stage::Failed(IN_THE_WAY.to_owned())
    });
    drop(run);

    // A file over 1 MiB.
    let home = Home::new("presets-refused-large");
    keep(&home, &picked(&home));
    fs::create_dir_all(title_folder(&home)).expect("the title's folder");
    fs::write(
        title_folder(&home).join("settings.ini"),
        vec![b'a'; (1 << 20) + 1],
    )
    .expect("write the large file");
    let mut run = Run::start_with(&home, &check(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    run.until("the large refusal", |screen| {
        screen.stage == Stage::Failed(TOO_LARGE.to_owned())
    });
    drop(run);

    // A file nobody may read: the record outside the save folder, which the save check leaves
    // alone and the settings files refuse themselves.
    let home = Home::new("presets-refused-unreadable");
    keep(&home, &picked(&home));
    let record = record_folder(&home);
    fs::create_dir_all(&record).expect("the record's folder");
    let path = record.join("graphics.json");
    fs::write(&path, "{}").expect("write the unreadable record");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).expect("make it unreadable");
    let mut run = Run::start_with(&home, &check(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    run.until("the unreadable refusal", |screen| {
        screen.stage == Stage::Failed(UNREADABLE.to_owned())
    });
    assert_eq!(
        fs::metadata(&path).expect("the record stays").len(),
        2,
        "the refused record was changed"
    );
    drop(run);
}

/// U19, W8-d: an own preset the settings name but no longer hold falls back to the automatic
/// pick, says so, and offers none of the own preset's actions.
#[test]
fn a_gone_own_preset_falls_back_to_the_automatic_pick() {
    let home = Home::new("presets-gone");
    let mut settings = picked(&home);
    settings.profile = Profile::own("ghost".to_owned());
    keep(&home, &settings);
    let mut run = Run::start_with(&home, &check(), parts());
    let shown = run.until("the fallback preset", |screen| {
        screen
            .picture
            .advice
            .iter()
            .any(|advice| advice.starts_with("ghost is no longer available."))
    });
    assert_eq!(shown.more.graphics.own, None);
    assert_eq!(shown.picture.profiles.len(), 5);
    assert_eq!(shown.picture.own, vec![false; 5]);
    assert_ne!(shown.picture.reason, Reason::ChosenByPerson);
}

/// R1 F1, R2 G1: once KEEP's settings are saved the record holds the kept files, so a later
/// change on the Graphics page reaches larp and no stale question comes back.
#[test]
fn a_keep_then_a_page_change_reaches_larp_without_a_question() {
    let home = Home::new("presets-keep-then-change");
    keep(&home, &picked(&home));
    let settings_file = title_folder(&home).join("settings.ini");
    say(
        &home,
        "stand-in.sh",
        &format!("echo 'gamma = 12' >> '{}'\nexit 0", settings_file.display()),
    );
    let mut run = Run::start_with(&home, &check(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    run.until("the game ended", |screen| {
        screen.stage == Stage::Closed || screen.stage == Stage::Stopped
    });
    let shown = run.until("the question after the game", |screen| {
        screen.changes.showing
            && screen
                .changes
                .rows
                .iter()
                .any(|row| row.label == "Gamma" && row.game == "12")
    });
    assert_eq!(shown.changes.rows.len(), 1);
    run.handle(Event::KeepChanges);
    run.until("kept", |screen| {
        !screen.changes.showing
            && home
                .settings()
                .profile_switches
                .get("gamma")
                .map(String::as_str)
                == Some("12")
    });
    let record =
        fs::read_to_string(record_folder(&home).join("graphics.json")).expect("the record");
    assert!(
        record.contains("\"gamma\":\"12\""),
        "the kept file value was not recorded: {record}"
    );

    // Change Gamma on the page: the next start gives larp 15.
    run.handle(Event::SetGraphics("gamma".to_owned(), "15".to_owned()));
    run.until("the page change", |screen| {
        screen.more.graphics.rows.iter().any(|row| {
            row.name == "gamma" && row.source == Some(Source::Person) && row.value == "15"
        })
    });
    // The next game changes an unrelated setting, so the question after it shows that setting
    // alone: a still-open Gamma would come back beside it.
    say(
        &home,
        "stand-in.sh",
        &format!(
            "echo 'frame_rate = 30' >> '{}'\nexit 0",
            settings_file.display()
        ),
    );
    run.saves_read();
    run.handle(Event::Play);
    let shown = run.until("the question after the second game", |screen| {
        screen.changes.showing
            && screen
                .changes
                .rows
                .iter()
                .any(|row| row.label == "Frame-rate cap" && row.game == "30")
    });
    let text = fs::read_to_string(&settings_file).expect("settings.ini");
    assert!(
        text.lines().any(|line| line.trim() == "gamma = 15"),
        "{text:?}"
    );
    assert_eq!(
        shown
            .changes
            .rows
            .iter()
            .map(|row| row.label.as_str())
            .collect::<Vec<_>>(),
        ["Frame-rate cap"],
        "a stale Gamma question came beside the frame rate"
    );
    run.handle(Event::RestoreChanges);
    run.until("restored", |screen| {
        !screen.changes.showing && screen.changes.rows.is_empty()
    });
    drop(run);

    // A later opening asks nothing.
    let mut run = Run::start_with(&home, &check(), parts());
    let shown = graphics_ready(&mut run);
    let screens = run.during(Duration::from_millis(400));
    assert!(
        !shown.changes.showing
            && screens
                .iter()
                .all(|screen| !screen.changes.showing && screen.changes.rows.is_empty()),
        "the stale question came back: {screens:?}"
    );
}

/// R3 F6: KEEP whose settings cannot be saved records nothing; a start in between leaves the
/// game's value open, and the next opening asks again instead of overwriting it.
#[test]
fn a_keep_that_cannot_be_saved_stays_open_through_play_and_a_restart() {
    let home = Home::new("presets-keep-unsaved-play");
    keep(&home, &picked(&home));
    let settings_file = title_folder(&home).join("settings.ini");
    say(
        &home,
        "stand-in.sh",
        &format!("echo 'gamma = 12' >> '{}'\nexit 0", settings_file.display()),
    );
    let mut run = Run::start_with(&home, &check(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    run.until("the game ended", |screen| {
        screen.stage == Stage::Closed || screen.stage == Stage::Stopped
    });
    run.until("the question", |screen| {
        screen.changes.showing
            && screen
                .changes
                .rows
                .iter()
                .any(|row| row.label == "Gamma" && row.game == "12")
    });
    let blocker = home.folders().config.join("settings.json.tmp");
    fs::create_dir_all(blocker.join("in-the-way")).expect("block the save");
    run.handle(Event::KeepChanges);
    run.until("the unsaved keep", |screen| {
        screen.more.unsaved == Some(Spot::Preset)
            && screen.changes.showing
            && screen.changes.problem.is_some()
    });
    run.handle(Event::DismissChanges);
    run.until("the question put off", |screen| !screen.changes.showing);

    // PLAY while the settings cannot be saved: the game's value stays open and is never recorded
    // as SixStar's own, so the question comes back after that game ends.
    say(
        &home,
        "stand-in.sh",
        &format!(
            "echo 'frame_rate = 30' >> '{}'\nexit 0",
            settings_file.display()
        ),
    );
    run.saves_read();
    run.handle(Event::Play);
    run.until("the question after the game", |screen| {
        screen.changes.showing
            && screen
                .changes
                .rows
                .iter()
                .any(|row| row.label == "Gamma" && row.game == "12")
            && screen
                .changes
                .rows
                .iter()
                .any(|row| row.label == "Frame-rate cap" && row.game == "30")
    });
    let text = fs::read_to_string(&settings_file).expect("settings.ini");
    assert!(
        text.lines().any(|line| line.trim() == "gamma = 12"),
        "{text:?}"
    );
    let record =
        fs::read_to_string(record_folder(&home).join("graphics.json")).expect("the record");
    assert!(
        !record.contains("\"gamma\":\"12\"") && !record.contains("\"LARP_FRAME_RATE\":\"30\""),
        "the unsaved kept value was recorded as settled: {record}"
    );
    drop(run);
    fs::remove_dir_all(&blocker).expect("free the way");

    // After a restart the question comes again, so the value is kept rather than overwritten.
    let mut run = Run::start_with(&home, &check(), parts());
    let shown = run.until("the question again after the restart", |screen| {
        screen.changes.showing
            && screen
                .changes
                .rows
                .iter()
                .any(|row| row.label == "Gamma" && row.game == "12")
    });
    assert_eq!(shown.changes.rows.len(), 2, "{:?}", shown.changes.rows);
    run.handle(Event::KeepChanges);
    run.until("kept now", |screen| {
        !screen.changes.showing
            && home
                .settings()
                .profile_switches
                .get("gamma")
                .map(String::as_str)
                == Some("12")
            && home
                .settings()
                .profile_switches
                .get("LARP_FRAME_RATE")
                .map(String::as_str)
                == Some("30")
    });
}

/// R1 F7, R2 G4: the question knows SixStar's own AMD upscaler values from the start's files,
/// and GO BACK writes them, not `default`.
#[test]
fn the_question_knows_sixstars_amd_upscaler_defaults() {
    let home = Home::new("presets-amd-own-defaults");
    let mut settings = picked(&home);
    settings.profile = Profile::own("Mine".to_owned());
    settings.own_presets = vec![OwnPreset::new(
        "Mine".to_owned(),
        std::collections::BTreeMap::from([("gamma".to_owned(), "10".to_owned())]),
    )];
    keep(&home, &settings);
    let loader = home
        .folders()
        .data
        .join(crate::play::LARP_SETUP)
        .join("bin/fsr/amd_fidelityfx_loader_dx12.dll");
    fs::create_dir_all(loader.parent().expect("the folder")).expect("make the larp folder");
    fs::write(&loader, b"loader").expect("write the FSR loader");
    write_larp(
        &home,
        "settings.ini",
        "upscaler = dlss\nupscaler_mode = quality\n",
    );
    let mut run = Run::start_with(&home, &check(), parts());
    let shown = run.until("the question", |screen| {
        screen.changes.showing
            && screen.changes.rows.len() == 2
            && screen
                .changes
                .rows
                .iter()
                .any(|row| row.label == "Upscaler" && row.sixstar == "fsr")
    });
    let row = |label: &str| {
        shown
            .changes
            .rows
            .iter()
            .find(|row| row.label == label)
            .unwrap_or_else(|| panic!("no changed row {label}"))
    };
    assert_eq!(
        (
            row("Upscaler").sixstar.as_str(),
            row("Upscaler").game.as_str()
        ),
        ("fsr", "dlss")
    );
    assert_eq!(
        (
            row("Upscaler mode").sixstar.as_str(),
            row("Upscaler mode").game.as_str()
        ),
        ("balanced", "quality")
    );
    run.handle(Event::RestoreChanges);
    run.until("restored", |screen| {
        !screen.changes.showing && screen.changes.rows.is_empty()
    });
    let text = fs::read_to_string(title_folder(&home).join("settings.ini")).expect("settings.ini");
    assert!(
        text.lines().any(|line| line.trim() == "upscaler = fsr"),
        "{text:?}"
    );
    assert!(
        text.lines()
            .any(|line| line.trim() == "upscaler_mode = balanced"),
        "{text:?}"
    );
}

/// R3 end of window-build: after Escape closes the question, the memory warning beside Play
/// speaks of the resolution larp starts with from the game's file.
#[test]
fn after_escape_the_memory_warning_speaks_of_the_files_resolution() {
    let home = Home::new("presets-shortage-escaped");
    let mut settings = picked(&home);
    settings.profile = Profile::named("very-high".to_owned());
    keep(&home, &settings);
    write_larp(&home, "settings.ini", "resolution = 3840x2160\n");
    let mut run = Run::start_with(&home, &FakeCheck::four_k(Maker::Amd, 8000), parts());
    run.until("the question", |screen| {
        screen.changes.showing
            && screen.changes.rows.iter().any(|row| {
                row.label == "Resolution" && row.sixstar == "2560x1440" && row.game == "3840x2160"
            })
    });
    run.handle(Event::DismissChanges);
    run.until("dismissed", |screen| !screen.changes.showing);
    let shown = run.until("the warning", |screen| screen.picture.short.is_some());
    assert_eq!(
        shown.picture.short.as_deref(),
        Some(
            "7.8\u{a0}GB of video memory, 8.4\u{a0}GB needed. The game may run poorly or not at \
             all."
        )
    );
}

/// R3 F3: choosing the preset that is chosen already and Back to recommended keep the fields a
/// newer launcher wrote inside `profile`.
#[test]
fn a_newer_launchers_profile_fields_survive_recommended_and_reselecting() {
    let home = Home::new("presets-profile-fields");
    let settings = picked(&home);
    keep(&home, &settings);
    let path = home.folders().config.join("settings.json");
    let mut saved: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).expect("the settings")).expect("the settings file");
    saved["profile"] = serde_json::json!({"kind": "automatic", "source": "hardware"});
    fs::write(
        &path,
        serde_json::to_vec(&saved).expect("the newer settings"),
    )
    .expect("write the newer settings");
    let mut run = Run::start_with(&home, &check(), parts());
    graphics_ready(&mut run);
    run.handle(Event::SetGraphics("gamma".to_owned(), "15".to_owned()));
    run.until("the change", |screen| screen.more.graphics.has_changes);
    run.handle(Event::Recommended(Section::Graphics));
    run.until("back to recommended", |screen| {
        !screen.more.graphics.has_changes
    });
    drop(run);
    let mut saved: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).expect("the settings after the reset"))
            .expect("the settings file");
    assert_eq!(saved["profile"]["kind"], "automatic", "{saved}");
    assert_eq!(saved["profile"]["source"], "hardware", "{saved}");

    saved["profile"] =
        serde_json::json!({"kind": "named", "name": "very-high", "source": "hardware"});
    fs::write(&path, serde_json::to_vec(&saved).expect("the newer choice"))
        .expect("write the newer choice");
    let mut run = Run::start_with(&home, &check(), parts());
    let shown = run.until("the chosen preset", |screen| {
        screen
            .picture
            .profiles
            .get(screen.picture.chosen)
            .is_some_and(|name| name == "Very High")
            && screen.picture.reason == Reason::ChosenByPerson
    });
    let index = shown.picture.chosen;
    run.handle(Event::PickProfile(index));
    drop(run);
    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).expect("the settings after choosing again"))
            .expect("the settings file");
    assert_eq!(saved["profile"]["kind"], "named", "{saved}");
    assert_eq!(saved["profile"]["name"], "very-high", "{saved}");
    assert_eq!(saved["profile"]["source"], "hardware", "{saved}");
}

/// graphics.md: undoing puts one row back to the chosen preset's value and leaves every other
/// row, the chosen preset and the own presets as they are, across a restart; a name that holds
/// no change does nothing.
#[test]
fn undo_puts_one_row_back_and_leaves_the_other_rows_and_the_preset() {
    let home = Home::new("presets-undo");
    keep(&home, &picked(&home));
    let mut run = Run::start_with(&home, &check(), parts());
    let shown = graphics_ready(&mut run);
    let chosen = shown.picture.chosen;
    let reason = Reason::PickedFor {
        card: "A graphics card".into(),
        memory_gb: 24,
    };
    for (name, value) in [
        ("--console", "series-s"),
        ("LARP_FRAME_RATE", "40"),
        ("stretch", "1"),
    ] {
        run.handle(Event::SetGraphics(name.to_owned(), value.to_owned()));
    }
    let shown = run.until("three single changes", |screen| {
        ["--console", "LARP_FRAME_RATE", "stretch"]
            .iter()
            .all(|name| graphics_row(screen, name).undo)
    });
    assert!(
        !graphics_row(&shown, "LARP_RESOLUTION").undo,
        "an unchanged row"
    );
    assert!(graphics_row(&shown, "LARP_HDR").proton);
    assert!(
        !graphics_row(&shown, "LARP_HDR").undo,
        "the Proton page's row"
    );
    assert_eq!(shown.picture.chosen, chosen);
    assert_eq!(shown.picture.reason, reason);
    assert_eq!(home.settings().profile_switches.len(), 3);

    // Setting a control by hand to the value the preset gives clears its change and shows no
    // undo button, as it did before.
    run.handle(Event::SetGraphics("--console".into(), "series-x".into()));
    let shown = run.until("the console back by hand", |screen| {
        let console = graphics_row(screen, "--console");
        console.value == "series-x" && !console.changed && !console.undo
    });
    assert!(shown.more.graphics.has_changes);
    assert!(graphics_row(&shown, "LARP_FRAME_RATE").undo);
    assert_eq!(home.settings().profile_switches.len(), 2);
    run.handle(Event::SetGraphics("--console".into(), "series-s".into()));
    run.until("the console change again", |screen| {
        graphics_row(screen, "--console").undo
    });

    // A name that holds no change changes nothing; undoing one row leaves the other two.
    run.handle(Event::UndoGraphics("LARP_RESOLUTION".into()));
    run.handle(Event::UndoGraphics("not_a_row".into()));
    run.handle(Event::UndoGraphics("--console".into()));
    let shown = run.until("the console back to the preset", |screen| {
        let console = graphics_row(screen, "--console");
        console.value == "series-x" && !console.changed && !console.undo
    });
    assert_eq!(graphics_row(&shown, "--console").source, Some(Source::Larp));
    assert!(graphics_row(&shown, "LARP_FRAME_RATE").undo);
    assert!(graphics_row(&shown, "stretch").undo);
    assert!(shown.more.graphics.has_changes);
    assert_eq!(shown.picture.chosen, chosen);
    assert_eq!(shown.picture.reason, reason);
    let switches = home.settings().profile_switches;
    assert_eq!(switches.len(), 2);
    assert_eq!(
        switches.get("LARP_FRAME_RATE").map(String::as_str),
        Some("40")
    );
    assert_eq!(switches.get("stretch").map(String::as_str), Some("1"));
    assert!(!switches.contains_key("LARP_RESOLUTION"));
    assert!(!switches.contains_key("not_a_row"));
    drop(run);

    // It survives a restart, and the other two changes are still there.
    let mut run = Run::start_with(&home, &check(), parts());
    let shown = run.until("the undone row after a restart", |screen| {
        let console = graphics_row(screen, "--console");
        let resolution = graphics_row(screen, "LARP_RESOLUTION");
        console.value == "series-x"
            && !console.undo
            && resolution.value == "3840x2160"
            && resolution.source == Some(Source::Measured)
            && graphics_row(screen, "stretch").undo
    });
    assert_eq!(shown.picture.chosen, chosen);
    assert_eq!(home.settings().profile_switches.len(), 2);

    run.handle(Event::UndoGraphics("LARP_FRAME_RATE".into()));
    run.until("the frame-rate cap back to the preset", |screen| {
        let rate = graphics_row(screen, "LARP_FRAME_RATE");
        rate.value == "60" && !rate.changed && !rate.undo
    });
    assert_eq!(home.settings().profile_switches.len(), 1);

    run.handle(Event::UndoGraphics("stretch".into()));
    let shown = run.until("the last change gone", |screen| {
        !screen.more.graphics.has_changes && !graphics_row(screen, "stretch").undo
    });
    let stretch = graphics_row(&shown, "stretch");
    assert_eq!(stretch.value, "0");
    assert_eq!(stretch.source, Some(Source::Default));
    assert_eq!(shown.picture.chosen, chosen);
    assert_eq!(shown.picture.reason, reason);
    let settings = home.settings();
    assert!(settings.profile_switches.is_empty());
    assert_eq!(settings.profile, Profile::automatic());
    assert_eq!(settings.own_presets, Vec::new());

    // Over an own preset: the last change undone leaves the preset chosen and the row holding
    // the preset's own value.
    run.handle(Event::SetGraphics("stretch".into(), "1".into()));
    run.until("the change before the save", |screen| {
        graphics_row(screen, "stretch").undo
    });
    run.handle(Event::OpenSavePreset);
    run.until("the save form", |screen| {
        form_of(screen) == Some(GraphicsForm::Save { refused: None })
    });
    run.handle(Event::SubmitPreset("Mine".into()));
    run.until("the own preset chosen", |screen| {
        screen.more.graphics.own.as_deref() == Some("Mine") && !screen.more.graphics.has_changes
    });
    run.handle(Event::SetGraphics("stretch".into(), "0".into()));
    let shown = run.until("the change over the own preset", |screen| {
        let stretch = graphics_row(screen, "stretch");
        stretch.value == "0" && stretch.undo
    });
    let tip = &graphics_row(&shown, "stretch").source_tip;
    assert!(tip.contains("Preset: 1."), "the preset's value: {tip}");
    assert_eq!(shown.picture.reason, Reason::ChosenByPerson);
    run.handle(Event::UndoGraphics("stretch".into()));
    let shown = run.until("the own preset's value back", |screen| {
        let stretch = graphics_row(screen, "stretch");
        stretch.value == "1" && stretch.source == Some(Source::Own) && !stretch.undo
    });
    assert!(!shown.more.graphics.has_changes);
    assert_eq!(shown.more.graphics.own.as_deref(), Some("Mine"));
    assert_eq!(shown.picture.reason, Reason::ChosenByPerson);
    let settings = home.settings();
    assert_eq!(settings.profile, Profile::own("Mine".to_owned()));
    assert!(settings.profile_switches.is_empty());
    assert_eq!(
        settings.own_presets[0]
            .settings
            .get("stretch")
            .map(String::as_str),
        Some("1")
    );
}

/// graphics.md: a change the game's file made that nobody answered yet is no single change of
/// the person, so its row has no undo button; Keep makes it the person's, which undo can take
/// back.
#[test]
fn an_unanswered_game_change_has_no_undo_until_kept() {
    let home = Home::new("presets-undo-game");
    let mut settings = picked(&home);
    settings.profile = Profile::named("balanced".to_owned());
    keep(&home, &settings);
    let settings_file = title_folder(&home).join("settings.ini");
    say(
        &home,
        "stand-in.sh",
        &format!("echo 'gamma = 12' >> '{}'\nexit 0", settings_file.display()),
    );
    let mut run = Run::start_with(&home, &check(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    run.until("the game ended", |screen| {
        screen.stage == Stage::Closed || screen.stage == Stage::Stopped
    });
    let shown = run.until("the question after the game", |screen| {
        screen.changes.showing
            && screen
                .changes
                .rows
                .iter()
                .any(|row| row.label == "Gamma" && row.game == "12")
    });
    assert!(!graphics_row(&shown, "gamma").changed);
    assert!(!graphics_row(&shown, "gamma").undo);
    assert!(!shown.more.graphics.has_changes);

    run.handle(Event::KeepChanges);
    let shown = run.until("kept", |screen| {
        !screen.changes.showing && graphics_row(screen, "gamma").undo
    });
    assert!(graphics_row(&shown, "gamma").changed);
    assert_eq!(graphics_row(&shown, "gamma").value, "12");
    assert!(shown.more.graphics.has_changes);
    assert_eq!(
        home.settings()
            .profile_switches
            .get("gamma")
            .map(String::as_str),
        Some("12")
    );

    run.handle(Event::UndoGraphics("gamma".into()));
    let shown = run.until("the kept change undone", |screen| {
        !graphics_row(screen, "gamma").undo && !screen.more.graphics.has_changes
    });
    assert!(!graphics_row(&shown, "gamma").changed);
    assert_eq!(graphics_row(&shown, "gamma").value, "Default");
    assert!(home.settings().profile_switches.is_empty());
}

/// graphics.md: an undo that cannot be saved leaves the settings file as it was, and names the
/// card when the row whose change went (a name the table does not know) has no row left to carry
/// the sentence.
#[test]
fn an_undo_that_cannot_be_saved_names_the_card() {
    let home = Home::new("presets-undo-unsaved");
    keep(&home, &picked(&home));
    let path = home.folders().config.join("settings.json");
    let mut saved: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).expect("the settings")).expect("the settings file");
    saved["profile_switches"] = serde_json::json!({"future_change": "from-single"});
    fs::write(&path, serde_json::to_vec(&saved).expect("the settings"))
        .expect("write the settings");
    let mut run = Run::start_with(&home, &check(), parts());
    let shown = run.until("the unknown single change", |screen| {
        graphics_row(screen, "future_change").undo
    });
    assert_eq!(graphics_row(&shown, "future_change").value, "from-single");
    // The settings cannot be written now: a folder holds the temporary file's name.
    let blocker = home.folders().config.join("settings.json.tmp");
    fs::create_dir_all(&blocker).expect("block the temporary settings file");
    run.handle(Event::UndoGraphics("future_change".into()));
    let shown = run.until("the refused undo", |screen| {
        screen.more.unsaved == Some(Spot::Preset)
    });
    assert!(
        shown
            .more
            .graphics
            .rows
            .iter()
            .all(|row| row.name != "future_change"),
        "the row whose change was undone stayed"
    );
    assert!(
        home.settings()
            .profile_switches
            .contains_key("future_change")
    );
    fs::remove_dir(&blocker).expect("free the temporary settings file");
    drop(run);
}

/// graphics.md: undoing a Keyboard driving change puts larp's line back to its default and
/// records it, so the classic default `on` is what larp starts with next.
#[test]
fn undo_puts_a_keyboard_driving_change_back_to_larps_default() {
    let home = Home::new("presets-undo-keyboard");
    keep(&home, &picked(&home));
    say(&home, "stand-in.sh", "exit 0");
    let mut run = Run::start_with(&home, &check(), parts());
    ready(&mut run);
    run.until("the keyboard driving row", |screen| {
        screen
            .more
            .graphics
            .rows
            .iter()
            .any(|row| row.name == "keyboard_driving")
    });
    run.handle(Event::SetGraphics(
        "keyboard_driving".to_owned(),
        "off".to_owned(),
    ));
    run.until("the keyboard driving change", |screen| {
        graphics_row(screen, "keyboard_driving").undo
    });
    run.saves_read();
    run.handle(Event::Play);
    run.until("the first game began", |screen| {
        matches!(screen.stage, Stage::Getting(_) | Stage::Running(_))
    });
    run.until("the first game ended", |screen| {
        screen.stage == Stage::Closed || screen.stage == Stage::Stopped
    });
    let screens = run.during(Duration::from_millis(300));
    assert!(
        screens.iter().all(|screen| !screen.changes.showing),
        "the start's own change asked a question: {screens:?}"
    );
    assert_eq!(
        controls_file_last(&home, "keyboard_driving").as_deref(),
        Some("keyboard_driving = 0")
    );
    let record =
        fs::read_to_string(record_folder(&home).join("graphics.json")).expect("the record");
    assert!(record.contains("\"keyboard_driving\":\"off\""), "{record}");

    run.handle(Event::UndoGraphics("keyboard_driving".to_owned()));
    run.until("the row back to larp's default", |screen| {
        let row = graphics_row(screen, "keyboard_driving");
        !row.undo && !row.changed
    });
    run.saves_read();
    run.handle(Event::Play);
    run.until("the second game began", |screen| {
        matches!(screen.stage, Stage::Getting(_) | Stage::Running(_))
    });
    run.until("the second game ended", |screen| {
        screen.stage == Stage::Closed || screen.stage == Stage::Stopped
    });
    assert_eq!(
        controls_file_last(&home, "keyboard_driving"),
        None,
        "{:?}",
        fs::read_to_string(title_folder(&home).join("controls.ini"))
    );
    let record =
        fs::read_to_string(record_folder(&home).join("graphics.json")).expect("the record");
    assert!(
        record.contains("\"keyboard_driving\":\"on\"")
            && !record.contains("\"keyboard_driving\":\"off\""),
        "{record}"
    );
}

/// graphics.md: after Keep turns a menu change of Keyboard driving into the person's change,
/// undoing it puts larp's default back in the file and in the record.
#[test]
fn undo_after_a_kept_keyboard_driving_change_puts_back_larps_default() {
    let home = Home::new("presets-undo-keyboard-kept");
    keep(&home, &picked(&home));
    let controls = title_folder(&home).join("controls.ini");
    let marker = home.root.join("gave-keyboard");
    say(
        &home,
        "stand-in.sh",
        &format!(
            "if [ ! -e '{m}' ]; then\n  touch '{m}'\n  printf 'keyboard_driving = 0\\n' >> '{c}'\nfi\nexit 0",
            m = marker.display(),
            c = controls.display(),
        ),
    );
    let mut run = Run::start_with(&home, &check(), parts());
    ready(&mut run);
    run.saves_read();
    run.handle(Event::Play);
    let shown = run.until("the question after the game", |screen| {
        screen.changes.showing
            && screen.changes.rows.iter().any(|row| {
                row.label == "Keyboard driving" && row.sixstar == "Default" && row.game == "off"
            })
    });
    assert!(
        !graphics_row(&shown, "keyboard_driving").undo,
        "an unanswered game change is no single change"
    );
    run.handle(Event::KeepChanges);
    let shown = run.until("kept", |screen| {
        !screen.changes.showing && graphics_row(screen, "keyboard_driving").undo
    });
    assert_eq!(graphics_row(&shown, "keyboard_driving").value, "off");
    assert_eq!(
        home.settings()
            .profile_switches
            .get("keyboard_driving")
            .map(String::as_str),
        Some("off")
    );
    run.handle(Event::UndoGraphics("keyboard_driving".to_owned()));
    let shown = run.until("the kept change undone", |screen| {
        !graphics_row(screen, "keyboard_driving").undo
    });
    assert!(!shown.more.graphics.has_changes);
    run.saves_read();
    run.handle(Event::Play);
    run.until("the game began", |screen| {
        matches!(screen.stage, Stage::Getting(_) | Stage::Running(_))
    });
    run.until("the game ended", |screen| {
        screen.stage == Stage::Closed || screen.stage == Stage::Stopped
    });
    assert_eq!(
        controls_file_last(&home, "keyboard_driving"),
        None,
        "{:?}",
        fs::read_to_string(&controls)
    );
    let record =
        fs::read_to_string(record_folder(&home).join("graphics.json")).expect("the record");
    assert!(
        record.contains("\"keyboard_driving\":\"on\"")
            && !record.contains("\"keyboard_driving\":\"off\""),
        "{record}"
    );
}

/// Plays to the end of a game that starts.
pub(crate) fn play_once(run: &mut Run) -> sixstar::ui::Screen {
    run.saves_read();
    run.handle(Event::Play);
    run.until("the game began", |screen| {
        matches!(screen.stage, Stage::Getting(_) | Stage::Running(_))
    });
    run.until("the game ended", |screen| {
        screen.stage == Stage::Closed || screen.stage == Stage::Stopped
    })
}

/// A window after a game on Balanced whose menu chose DittoSR, which the table does not take, over
/// the person's Upscaler `off`, and the person kept it. Later games change nothing.
fn kept_dittosr(home: &Home) -> Run {
    let mut settings = picked(home);
    settings.profile = Profile::named("balanced".to_owned());
    keep(home, &settings);
    let settings_file = title_folder(home).join("settings.ini");
    let temp = title_folder(home).join("settings.ini.new");
    let marker = home.root.join("gave-ditto");
    say(
        home,
        "stand-in.sh",
        &format!(
            "if [ ! -e '{m}' ]; then\n  touch '{m}'\n  while IFS= read -r line; do\n    case \"$line\" in\n      upscaler\\ =*) printf 'upscaler = dittosr\\n' ;;\n      *) printf '%s\\n' \"$line\" ;;\n    esac\n  done < '{f}' > '{t}'\n  mv '{t}' '{f}'\nfi\nexit 0",
            m = marker.display(),
            f = settings_file.display(),
            t = temp.display(),
        ),
    );
    let mut run = Run::start_with(home, &check(), parts());
    ready(&mut run);
    run.handle(Event::SetGraphics(
        "LARP_UPSCALER".to_owned(),
        "off".to_owned(),
    ));
    run.until("the upscaler change", |screen| {
        graphics_row(screen, "LARP_UPSCALER").undo
    });
    run.saves_read();
    run.handle(Event::Play);
    run.until("the question after the game", |screen| {
        screen.changes.showing
            && screen
                .changes
                .rows
                .iter()
                .any(|row| row.label == "Upscaler" && row.sixstar == "off" && row.game == "dittosr")
    });
    run.handle(Event::KeepChanges);
    let shown = run.until("kept", |screen| {
        !screen.changes.showing
            && graphics_row(screen, "LARP_UPSCALER").undo
            && graphics_row(screen, "LARP_UPSCALER").value == "off"
    });
    assert_eq!(
        graphics_row(&shown, "LARP_UPSCALER").source,
        Some(Source::Person)
    );
    run
}

/// graphics.md: a value kept at the question that the table does not take stays until the person
/// changes that very option. The change it was kept over, saving a preset and picking another one
/// are no such change; the option's own control is, also where it asks for the preset's value.
#[test]
fn a_kept_value_stays_until_its_own_option_is_changed() {
    let home = Home::new("presets-kept-stays");
    let mut run = kept_dittosr(&home);
    let kept = Some("upscaler = dittosr".to_owned());
    for start in ["first", "second"] {
        play_once(&mut run);
        assert_eq!(
            settings_file_last(&home, "upscaler"),
            kept,
            "the {start} start wrote the change the value was kept over"
        );
    }

    run.handle(Event::OpenSavePreset);
    run.until("the save form", |screen| {
        form_of(screen) == Some(GraphicsForm::Save { refused: None })
    });
    run.handle(Event::SubmitPreset("Mine".to_owned()));
    run.until("the saved preset", |screen| {
        screen.more.graphics.own.as_deref() == Some("Mine") && !screen.more.graphics.has_changes
    });
    play_once(&mut run);
    assert_eq!(
        settings_file_last(&home, "upscaler"),
        kept,
        "saving a preset took the kept value"
    );

    run.handle(Event::PickProfile(2));
    run.until("Balanced chosen", |screen| {
        screen.picture.chosen == 2 && graphics_row(screen, "LARP_UPSCALER").value == "fsr"
    });
    play_once(&mut run);
    assert_eq!(
        settings_file_last(&home, "upscaler"),
        kept,
        "picking another preset took the kept value"
    );

    run.handle(Event::SetGraphics(
        "LARP_UPSCALER".to_owned(),
        "fsr".to_owned(),
    ));
    play_once(&mut run);
    assert_eq!(
        settings_file_last(&home, "upscaler").as_deref(),
        Some("upscaler = fsr"),
        "the option's own control did not reach larp"
    );
}

/// graphics.md: Escape at the question holds until the next game, whatever other option or preset
/// the person changes meanwhile.
#[test]
fn escape_holds_through_other_changes_on_the_page() {
    let home = Home::new("presets-escape-holds");
    let mut settings = picked(&home);
    settings.profile = Profile::named("balanced".to_owned());
    keep(&home, &settings);
    say(&home, "stand-in.sh", "exit 0");
    write_larp(&home, "settings.ini", "gamma = 12\n");
    let asks_gamma = |screen: &sixstar::ui::Screen| {
        let mut rows = screen.changes.rows.iter();
        screen.changes.showing && rows.any(|row| row.label == "Gamma" && row.game == "12")
    };
    let mut run = Run::start_with(&home, &check(), parts());
    run.until("the question", asks_gamma);
    run.handle(Event::DismissChanges);
    run.until("dismissed", |screen| !screen.changes.showing);

    run.handle(Event::SetGraphics("stretch".to_owned(), "1".to_owned()));
    run.until("another option changed", |screen| {
        graphics_row(screen, "stretch").undo
    });
    let changed = run.during(Duration::from_millis(400));
    run.handle(Event::PickProfile(3));
    run.until("another preset picked", |screen| screen.picture.chosen == 3);
    let picked = run.during(Duration::from_millis(400));
    assert!(
        changed
            .iter()
            .chain(&picked)
            .all(|screen| !screen.changes.showing),
        "a change of something else brought the question back"
    );

    ready(&mut run);
    play_once(&mut run);
    run.until("the question after the next game", asks_gamma);
    assert_eq!(
        settings_file_last(&home, "gamma").as_deref(),
        Some("gamma = 12")
    );
}

/// graphics.md: after Keep records a value larp's menu wrote that the table cannot take while the
/// person's change over it stays, undoing the change writes the preset's value and records it.
#[test]
fn undo_after_keeping_an_untakeable_change_writes_the_presets_value() {
    let home = Home::new("presets-undo-ditto");
    let mut run = kept_dittosr(&home);
    run.handle(Event::UndoGraphics("LARP_UPSCALER".to_owned()));
    let shown = run.until("undone to the preset", |screen| {
        let row = graphics_row(screen, "LARP_UPSCALER");
        row.value == "fsr" && row.source == Some(Source::Larp) && !row.undo
    });
    assert!(!shown.more.graphics.has_changes);
    play_once(&mut run);
    assert_eq!(
        settings_file_last(&home, "upscaler").as_deref(),
        Some("upscaler = fsr")
    );
    let record =
        fs::read_to_string(record_folder(&home).join("graphics.json")).expect("the record");
    assert!(record.contains("\"LARP_UPSCALER\":\"fsr\""), "{record}");
}

/// graphics.md: a change on the page after the game changed the same option shows that game change
/// again before Play can start: an undo, a control set by hand and Back to recommended alike.
#[test]
fn a_page_change_looks_at_larps_files_again_before_play() {
    let cases = [
        ("undo", "Default", "gamma = default"),
        ("a control set by hand", "13", "gamma = 13"),
        ("back to recommended", "Default", "gamma = default"),
    ];
    for (arm, (what, row, file)) in cases.into_iter().enumerate() {
        let home = Home::new("presets-undo-hidden");
        keep(&home, &picked(&home));
        let settings_file = title_folder(&home).join("settings.ini");
        let go_on = home.root.join("go-game");
        let game_ready = home.root.join("game-ready");
        let changed = home.root.join("changed-gamma");
        say(
            &home,
            "stand-in.sh",
            &format!(
                "if [ ! -e '{m}' ]; then\n  touch '{m}'\n  printf 'gamma = 12\\n' >> '{f}'\nfi\ntouch '{r}'\nwhile [ ! -e '{g}' ]; do sleep 0.05; done\nexit 0",
                m = changed.display(),
                f = settings_file.display(),
                r = game_ready.display(),
                g = go_on.display(),
            ),
        );
        let mut run = Run::start_with(&home, &check(), parts());
        ready(&mut run);
        run.saves_read();
        run.handle(Event::Play);
        let started = std::time::Instant::now();
        while !game_ready.exists() {
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "{what}: the stand-in game never started"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        // While the game runs the person sets the same value the game's file holds.
        run.handle(Event::SetGraphics("gamma".to_owned(), "12".to_owned()));
        run.until("the page change while the game runs", |screen| {
            graphics_row(screen, "gamma").undo
        });
        fs::write(&go_on, b"").expect("let the game end");
        run.until("the game ended", |screen| {
            screen.stage == Stage::Closed || screen.stage == Stage::Stopped
        });
        let screens = run.during(Duration::from_millis(400));
        assert!(
            screens.iter().all(|screen| !screen.changes.showing),
            "{what}: a question asked while the page hid the game's value: {screens:?}"
        );
        match arm {
            0 => run.handle(Event::UndoGraphics("gamma".to_owned())),
            1 => run.handle(Event::SetGraphics("gamma".to_owned(), "13".to_owned())),
            _ => run.handle(Event::Recommended(Section::Graphics)),
        }
        let expected_game = "12";
        let expected_sixstar = if arm == 1 { "13" } else { "Default" };
        run.until("the game's change back in the question", |screen| {
            screen.changes.showing
                && screen.changes.rows.iter().any(|change| {
                    change.label == "Gamma"
                        && change.sixstar == expected_sixstar
                        && change.game == expected_game
                })
        });
        run.handle(Event::RestoreChanges);
        run.until("answered", |screen| {
            !screen.changes.showing && screen.changes.rows.is_empty()
        });
        assert_eq!(
            settings_file_last(&home, "gamma").as_deref(),
            Some(file),
            "{what}: the file and the page do not agree"
        );
        let shown = run.until("the row after the answer", |screen| {
            !screen.changes.showing && graphics_row(screen, "gamma").value == row
        });
        assert!(
            !shown.changes.showing,
            "{what}: the question came back after Restore"
        );
        run.saves_read();
        run.handle(Event::Play);
        run.until("the game began", |screen| {
            matches!(screen.stage, Stage::Getting(_) | Stage::Running(_))
        });
        run.until("the game ended", |screen| {
            screen.stage == Stage::Closed || screen.stage == Stage::Stopped
        });
        assert_eq!(
            settings_file_last(&home, "gamma").as_deref(),
            Some(file),
            "{what}: the next start changed the answered value"
        );
    }
}

fn controls_file_last(home: &Home, key: &str) -> Option<String> {
    last_line(home, "controls.ini", key)
}

pub(crate) fn settings_file_last(home: &Home, key: &str) -> Option<String> {
    last_line(home, "settings.ini", key)
}

/// The last line of larp's file that sets `key` itself, not one that `key` only begins.
fn last_line(home: &Home, name: &str, key: &str) -> Option<String> {
    let text = fs::read_to_string(title_folder(home).join(name)).ok()?;
    text.lines()
        .rfind(|line| {
            line.split_once('=')
                .is_some_and(|(held, _)| held.trim() == key)
        })
        .map(|line| line.trim().to_owned())
}

/// F2: a value changed in larp's menu stays a change when a later preset wants the same value.
/// Walking the review's four starts, answering Keep or Go back then asks nothing twice.
#[test]
fn a_preset_with_the_games_value_leaves_it_to_ask_on_the_way_back() {
    for keep_answer in [true, false] {
        let home = Home::new("presets-games-value");
        let mut settings = picked(&home);
        settings.profile = Profile::named("balanced".to_owned());
        keep(&home, &settings);
        let settings_file = title_folder(&home).join("settings.ini");
        let record_file = record_folder(&home).join("graphics.json");
        let marker = home.root.join("ran-once");
        say(
            &home,
            "stand-in.sh",
            &format!(
                "if [ ! -e '{m}' ]; then\n  touch '{m}'\n  printf 'upscaler_mode = quality\\n' \
                 >> '{f}'\nfi\nexit 0",
                m = marker.display(),
                f = settings_file.display(),
            ),
        );
        let mut run = Run::start_with(&home, &check(), parts());
        ready(&mut run);
        run.saves_read();
        // Start 1: Balanced writes balanced; the menu changes it to quality.
        run.handle(Event::Play);
        run.until("the question after the first game", |screen| {
            screen.changes.showing
                && screen.changes.rows.iter().any(|row| {
                    row.label == "Upscaler mode"
                        && row.sixstar == "balanced"
                        && row.game == "quality"
                })
        });
        // Step 2: Escape closes the question.
        run.handle(Event::DismissChanges);
        run.until("dismissed", |screen| !screen.changes.showing);

        // Start 2: High, whose value is also quality, settles nothing.
        run.handle(Event::PickProfile(3));
        run.until("High chosen", |screen| screen.picture.chosen == 3);
        run.saves_read();
        run.handle(Event::Play);
        run.until("the next game begins", |screen| {
            matches!(screen.stage, Stage::Getting(_) | Stage::Running(_))
        });
        run.until("the High game ended", |screen| {
            screen.stage == Stage::Closed || screen.stage == Stage::Stopped
        });
        let record = fs::read_to_string(&record_file).expect("the record");
        assert!(
            record.contains("\"LARP_UPSCALER_SCALE\":\"(unanswered)\""),
            "the High start recorded the menu's value: {record}"
        );

        // Start 3: back on Balanced the window asks before Play and does not overwrite the menu's
        // value.
        run.handle(Event::PickProfile(2));
        run.until("Balanced chosen", |screen| screen.picture.chosen == 2);
        let shown = run.until("the question on the way back", |screen| {
            screen.changes.showing
                && screen.changes.rows.iter().any(|row| {
                    row.label == "Upscaler mode"
                        && row.sixstar == "balanced"
                        && row.game == "quality"
                })
        });
        assert_eq!(
            shown
                .changes
                .rows
                .iter()
                .map(|row| row.label.as_str())
                .collect::<Vec<_>>(),
            ["Upscaler mode"],
            "another setting came to the question"
        );
        assert_eq!(
            settings_file_last(&home, "upscaler_mode").as_deref(),
            Some("upscaler_mode = quality"),
            "the window overwrote the menu's value"
        );
        if keep_answer {
            run.handle(Event::KeepChanges);
        } else {
            run.handle(Event::RestoreChanges);
        }
        run.until("answered", |screen| {
            !screen.changes.showing && screen.changes.rows.is_empty()
        });
        let expected = if keep_answer {
            "upscaler_mode = quality"
        } else {
            "upscaler_mode = balanced"
        };
        assert_eq!(
            settings_file_last(&home, "upscaler_mode").as_deref(),
            Some(expected)
        );
        if keep_answer {
            assert_eq!(
                home.settings()
                    .profile_switches
                    .get("LARP_UPSCALER_SCALE")
                    .map(String::as_str),
                Some("quality")
            );
            let record = fs::read_to_string(&record_file).expect("the record");
            assert!(
                record.contains("\"LARP_UPSCALER_SCALE\":\"quality\""),
                "Keep did not record the kept value: {record}"
            );
            // Back to the preset's own value: the answered change is gone for good.
            run.handle(Event::SetGraphics(
                "LARP_UPSCALER_SCALE".to_owned(),
                "balanced".to_owned(),
            ));
            run.until("the page value cleared", |screen| {
                !screen.more.graphics.has_changes
            });
        } else {
            let record = fs::read_to_string(&record_file).expect("the record");
            assert!(
                record.contains("\"LARP_UPSCALER_SCALE\":\"balanced\""),
                "Go back did not record SixStar's value: {record}"
            );
        }

        // Start 4: one change answered once is not asked again; Balanced writes its value.
        run.saves_read();
        run.handle(Event::Play);
        run.until("the next game begins", |screen| {
            matches!(screen.stage, Stage::Getting(_) | Stage::Running(_))
        });
        run.until("the answered game ended", |screen| {
            screen.stage == Stage::Closed || screen.stage == Stage::Stopped
        });
        assert_eq!(
            settings_file_last(&home, "upscaler_mode").as_deref(),
            Some("upscaler_mode = balanced")
        );
        drop(run);
    }
}

/// F3: an import changes which settings differ from larp's files, so the window looks at them
/// again even when the person closed an earlier question with Escape.
#[test]
fn an_import_looks_at_larps_files_again() {
    let home = Home::new("presets-import-look");
    let mut settings = picked(&home);
    settings.profile = Profile::named("balanced".to_owned());
    keep(&home, &settings);
    say(&home, "stand-in.sh", "exit 0");
    let settings_file = title_folder(&home).join("settings.ini");
    let mut run = Run::start_with(&home, &check(), parts());
    ready(&mut run);
    run.saves_read();
    run.handle(Event::Play);
    run.until("the first game ended", |screen| {
        screen.stage == Stage::Closed || screen.stage == Stage::Stopped
    });
    let mut text = fs::read_to_string(&settings_file).expect("settings.ini");
    text.push_str("gamma = 12\n");
    fs::write(&settings_file, &text).expect("write the game's change");
    run.launcher.came_to_front();
    run.until("the question", |screen| {
        screen.changes.showing
            && screen
                .changes
                .rows
                .iter()
                .any(|row| row.label == "Gamma" && row.game == "12")
    });
    run.handle(Event::DismissChanges);
    run.until("dismissed", |screen| !screen.changes.showing);
    let file = home.root.join("import.ini");
    fs::write(
        &file,
        "[larp-settings]\nformat = larp-settings\nversion = 1\n\n[settings]\ngamma = 15\n",
    )
    .expect("write the import file");
    run.handle(Event::Import);
    run.until("the typed import path", |screen| {
        matches!(form_of(screen), Some(GraphicsForm::ImportPath { .. }))
    });
    run.handle(Event::ImportPath(file.to_string_lossy().into_owned()));
    run.until("the import line", |screen| {
        screen
            .more
            .graphics
            .notice
            .as_ref()
            .is_some_and(|notice| notice.text == "Imported 1 setting." && !notice.failed)
    });
    let shown = run.until("the question after the import", |screen| {
        screen.changes.showing
            && screen
                .changes
                .rows
                .iter()
                .any(|row| row.label == "Gamma" && row.sixstar == "15" && row.game == "12")
    });
    assert_eq!(
        shown
            .more
            .graphics
            .notice
            .as_ref()
            .map(|notice| notice.text.as_str()),
        Some("Imported 1 setting.")
    );
    assert_eq!(
        home.settings()
            .profile_switches
            .get("gamma")
            .map(String::as_str),
        Some("15")
    );
}

/// F4: UPDATE, SAVE AS and RENAME carry settings this launcher's table does not take, and the
/// export leaves them out.
#[test]
fn own_preset_operations_carry_unknown_settings_and_export_leaves_them_out() {
    let home = Home::new("presets-f4-unknowns");
    keep(&home, &picked(&home));
    let path = home.folders().config.join("settings.json");
    let mut saved: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).expect("the settings")).expect("the settings file");
    saved["own_presets"] = serde_json::json!([{
        "name": "Mine",
        "settings": {
            "gamma": "15",
            "future_option": "kept",
            "LARP_FRAME_RATE": "abc",
            "LARP_DLSS_PATH": "C:\\x.dll",
            "sandbox_off": "true"
        },
        "future_entry": "kept"
    }]);
    saved["profile"] = serde_json::json!({"kind": "own", "name": "Mine"});
    saved["profile_switches"] = serde_json::json!({
        "gamma": "20",
        "future_change": "from-single",
        "LARP_DLSS_PATH": "D:\\single.dll"
    });
    fs::write(&path, serde_json::to_vec(&saved).expect("the settings"))
        .expect("write the settings file");
    let mut run = Run::start_with(&home, &check(), parts());
    run.until("the own preset", |screen| {
        screen.more.graphics.own.as_deref() == Some("Mine")
            && screen
                .more
                .graphics
                .rows
                .iter()
                .any(|row| row.name == "gamma")
    });

    // SAVE AS carries the preset's and the single changes' unknown names into the new preset.
    run.handle(Event::OpenSavePreset);
    run.until("the save form", |screen| {
        form_of(screen) == Some(GraphicsForm::Save { refused: None })
    });
    run.handle(Event::SubmitPreset("New".to_owned()));
    run.until("the saved preset", |screen| {
        form_of(screen).is_none() && screen.more.graphics.own.as_deref() == Some("New")
    });
    let expected = [
        ("gamma", "20"),
        ("future_option", "kept"),
        ("LARP_FRAME_RATE", "abc"),
        ("LARP_DLSS_PATH", "D:\\single.dll"),
        ("sandbox_off", "true"),
        ("future_change", "from-single"),
    ];
    let after_save = home.settings();
    assert_eq!(after_save.profile, Profile::own("New".to_owned()));
    let new = after_save
        .own_presets
        .iter()
        .find(|preset| preset.name == "New")
        .expect("the new preset");
    for (name, value) in expected {
        assert_eq!(
            new.settings.get(name).map(String::as_str),
            Some(value),
            "save as: {name}"
        );
    }
    assert!(after_save.profile_switches.is_empty());

    // UPDATE keeps the unknown names in the preset while taking the page's value.
    run.handle(Event::SetGraphics("gamma".to_owned(), "25".to_owned()));
    run.until("the page change", |screen| {
        screen.more.graphics.has_changes
            && screen
                .more
                .graphics
                .rows
                .iter()
                .any(|row| row.name == "gamma" && row.value == "25")
    });
    run.handle(Event::UpdatePreset);
    run.until("the updated preset", |screen| {
        !screen.more.graphics.has_changes && screen.more.graphics.own.as_deref() == Some("New")
    });
    let after_update = home.settings();
    let updated = after_update
        .own_presets
        .iter()
        .find(|preset| preset.name == "New")
        .expect("the updated preset");
    assert_eq!(
        updated.settings.get("gamma").map(String::as_str),
        Some("25")
    );
    for (name, value) in [
        ("future_option", "kept"),
        ("LARP_FRAME_RATE", "abc"),
        ("LARP_DLSS_PATH", "D:\\single.dll"),
        ("sandbox_off", "true"),
        ("future_change", "from-single"),
    ] {
        assert_eq!(
            updated.settings.get(name).map(String::as_str),
            Some(value),
            "update: {name}"
        );
    }

    // RENAME keeps the preset and its unknown settings, with its future fields.
    run.handle(Event::OpenRenamePreset);
    run.until("the rename form", |screen| {
        matches!(form_of(screen), Some(GraphicsForm::Rename { .. }))
    });
    run.handle(Event::SubmitPreset("Renamed".to_owned()));
    run.until("the renamed preset", |screen| {
        form_of(screen).is_none() && screen.more.graphics.own.as_deref() == Some("Renamed")
    });
    let renamed = home.settings();
    assert_eq!(renamed.profile, Profile::own("Renamed".to_owned()));
    let preset = renamed
        .own_presets
        .iter()
        .find(|preset| preset.name == "Renamed")
        .expect("the renamed preset");
    for (name, value) in [
        ("future_option", "kept"),
        ("LARP_FRAME_RATE", "abc"),
        ("LARP_DLSS_PATH", "D:\\single.dll"),
        ("sandbox_off", "true"),
        ("future_change", "from-single"),
    ] {
        assert_eq!(
            preset.settings.get(name).map(String::as_str),
            Some(value),
            "rename: {name}"
        );
    }

    // The export leaves those names out.
    let target = home.root.join("export.ini");
    run.handle(Event::Export);
    run.until("the typed export path", |screen| {
        matches!(form_of(screen), Some(GraphicsForm::ExportPath { .. }))
    });
    run.handle(Event::ExportPath(target.to_string_lossy().into_owned()));
    run.until("the export line", |screen| {
        screen
            .more
            .graphics
            .notice
            .as_ref()
            .is_some_and(|notice| !notice.failed)
    });
    let text = fs::read_to_string(&target).expect("the exported file");
    assert!(text.contains("gamma = 25"), "{text}");
    for name in [
        "future_option",
        "future_change",
        "LARP_DLSS_PATH",
        "sandbox_off",
        "frame_rate = abc",
    ] {
        assert!(!text.contains(name), "{name} in {text}");
    }
}
