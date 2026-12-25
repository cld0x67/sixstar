//! The window's side of the one switch over the lists SixStar refuses by: the Advanced switch and
//! its question, the Proton page's own variables and untested Protons, the Graphics page's own
//! settings and the import's count of them, and the copied report's line.

use std::fs;
use std::time::Duration;

use sixstar::engine::hardware::Maker;
use sixstar::engine::state::Proton;
use sixstar::ui::{
    Event, GraphicsForm, GraphicsKind, SettingFile, Source, Stage, Variable, VariableRow,
};

use crate::more::{STEAM_RUNTIME_3, STEAM_RUNTIME_4, proton};
use crate::play::{keep, parts, picked, ready, say};
use crate::presets::{play_once, settings_file_last};
use crate::{FakeCheck, Home, Run};

fn check() -> FakeCheck {
    FakeCheck::four_k(Maker::Amd, 24 << 10)
}

fn title_folder(home: &Home) -> std::path::PathBuf {
    home.folders().data.join("game/data/00000000")
}

fn graphics_ready(run: &mut Run) -> sixstar::ui::Screen {
    run.until("the graphics page is settled", |screen| {
        screen.more.graphics.rows.iter().any(|row| {
            row.name == "LARP_RESOLUTION"
                && row
                    .source
                    .is_some_and(|source| source != sixstar::ui::Source::Default)
        })
    })
}

fn desktop_graphics_row<'a>(
    screen: &'a sixstar::ui::Screen,
    name: &str,
) -> &'a sixstar::ui::GraphicsRow {
    screen
        .more
        .graphics
        .rows
        .iter()
        .find(|row| {
            matches!(row.kind, GraphicsKind::Option | GraphicsKind::Custom) && row.name == name
        })
        .unwrap_or_else(|| panic!("no row {name}"))
}

fn variable_row<'a>(screen: &'a sixstar::ui::Screen, name: &str) -> &'a VariableRow {
    let mut rows = screen.more.proton.variables.iter();
    rows.find(|row| row.name == name)
        .unwrap_or_else(|| panic!("no variable row {name}"))
}

/// The switch turns on only when the window says so, saves, comes back after a restart, and
/// Advanced's BACK TO RECOMMENDED turns it off with the rest.
#[test]
fn the_lists_switch_saves_and_advanced_turns_it_off() {
    let home = Home::new("lists-switch");
    let mut settings = picked(&home);
    settings.sandbox_off = false;
    keep(&home, &settings);
    let mut run = Run::start_with(&home, &check(), parts());
    let shown = ready(&mut run);
    assert!(!shown.more.advanced.lists_off);
    assert!(!shown.more.advanced.changed);

    run.handle(Event::ListsOff(true));
    let shown = run.until("lists off", |screen| screen.more.advanced.lists_off);
    assert!(shown.more.advanced.changed);
    assert!(home.settings().lists_off);
    drop(run);

    let mut run = Run::start_with(&home, &check(), parts());
    let shown = ready(&mut run);
    assert!(
        shown.more.advanced.lists_off,
        "the switch did not come back"
    );

    // BACK TO RECOMMENDED turns it off with the sandbox switch and saves both.
    run.handle(Event::SandboxOff(true));
    run.until("both off", |screen| {
        screen.more.advanced.sandbox_off && screen.more.advanced.lists_off
    });
    run.handle(Event::Recommended(sixstar::ui::Section::Safety));
    let shown = run.until("recommended", |screen| {
        !screen.more.advanced.changed && !screen.more.advanced.lists_off
    });
    assert!(!shown.more.advanced.sandbox_off);
    let saved = home.settings();
    assert!(!saved.lists_off && !saved.sandbox_off);
    drop(run);

    let mut run = Run::start_with(&home, &check(), parts());
    assert!(!ready(&mut run).more.advanced.lists_off);
}

/// Risk "a second window turns it back": a second window that waited for the first one keeps the
/// switch the first saved, on top of its own change.
#[test]
fn a_second_window_keeps_the_lists_switch_the_first_turned_on() {
    let home = Home::new("lists-second-window");
    keep(&home, &picked(&home));
    let mut first = Run::start_with(&home, &check(), parts());
    ready(&mut first);
    let mut second = Run::start_with(&home, &check(), parts());
    second.until("the second window waits", |screen| {
        matches!(screen.stage, Stage::Blocked(_))
    });
    second.handle(Event::Allow(sixstar::ui::Access::Network, true));
    second.until("its own switch", |screen| {
        screen.allowed.contains(&sixstar::ui::Access::Network)
    });
    first.handle(Event::ListsOff(true));
    first.until("on in the first", |screen| screen.more.advanced.lists_off);
    drop(first);
    let mut open = None;
    for _ in 0..100 {
        second.launcher.came_to_front();
        let shown = second.during(Duration::from_millis(50));
        if let Some(screen) = shown
            .into_iter()
            .find(|screen| screen.more.advanced.lists_off)
        {
            open = Some(screen);
            break;
        }
    }
    let shown = open.expect("the second window opened and kept the switch");
    assert!(shown.allowed.contains(&sixstar::ui::Access::Network));
    let saved = home.settings();
    assert!(saved.lists_off, "the second window turned the switch back");
    assert!(saved.network);
}

/// Every sentence of Proton and Graphics: a typed variable, a custom setting and an older Proton
/// pass with the switch on; turning it off leaves each saved, dimmed and named, and the next start
/// leaves each out; turning it on again restores the page and the start to the same entries.
#[test]
fn entries_typed_with_the_switch_on_survive_off_and_start_as_the_page_says() {
    let home = Home::new("lists-entries");
    let steam = home.root.join(".local/share/Steam/compatibilitytools.d");
    let older = steam.join("GE-Proton9-27");
    proton(&older, Some(STEAM_RUNTIME_3));
    proton(&steam.join("GE-Proton11-17"), Some(STEAM_RUNTIME_4));
    keep(&home, &picked(&home));
    let env_out = home.root.join("stand-in-env");
    say(
        &home,
        "stand-in.sh",
        &format!(
            "printf 'MANGOHUD=%s\\nLARP_RESOLUTION=%s\\n' \
             \"${{MANGOHUD:-unset}}\" \"${{LARP_RESOLUTION:-unset}}\" > '{}'\nexit 0",
            env_out.display()
        ),
    );
    let larp_file = title_folder(&home).join("settings.ini");
    let with_switch_off_dump = || fs::read_to_string(&env_out).expect("the stand-in's environment");
    let mut run = Run::start_with(&home, &check(), parts());
    ready(&mut run);
    let shown = run.until("the installed Protons", |screen| {
        let mut builds = screen.more.proton.builds.iter();
        builds.any(|build| build.name == "GE-Proton9-27")
    });
    assert!(!shown.more.advanced.lists_off);
    let older_build = |screen: &sixstar::ui::Screen| {
        screen
            .more
            .proton
            .builds
            .iter()
            .find(|build| build.name == "GE-Proton9-27")
            .cloned()
            .expect("the older Proton is listed")
    };
    let old = older_build(&shown);
    assert!(!old.untested);
    assert!(old.refused.is_some());
    assert!(
        shown
            .more
            .graphics
            .rows
            .iter()
            .all(|row| row.label != "YOUR OWN SETTINGS"),
        "the own settings group stands with the switch off and no entry"
    );

    // The switch on: the older Proton is offered as untested, and the Graphics group opens.
    run.handle(Event::ListsOff(true));
    let shown = run.until("the lists off", |screen| screen.more.advanced.lists_off);
    let old = older_build(&shown);
    assert!(old.untested);
    assert_eq!(old.refused, None);
    assert!(
        shown
            .more
            .graphics
            .rows
            .iter()
            .any(|row| row.kind == GraphicsKind::Heading && row.label == "YOUR OWN SETTINGS")
    );

    // Pick the older Proton; the picker and the Updates page name it without the mark.
    let index = shown
        .more
        .proton
        .builds
        .iter()
        .position(|build| build.name == "GE-Proton9-27")
        .expect("its index");
    run.handle(Event::PickProton(index));
    let shown = run.until("the older Proton chosen", |screen| {
        screen.more.proton.chosen == index
    });
    assert_eq!(
        home.settings().proton,
        Proton::installed(older.clone()),
        "the older Proton was not saved"
    );
    assert_eq!(shown.more.updates.proton.as_deref(), Some("GE-Proton9-27"));

    // Any name the system can store is taken; SixStar's own names are saved and said not used.
    for (name, value) in [
        ("MANGOHUD", "1"),
        ("HOME", "/tmp"),
        ("LARP_RESOLUTION", "1x1"),
        ("gamma", "999"),
    ] {
        run.handle(Event::AddVariable(Variable {
            name: name.into(),
            value: value.into(),
        }));
    }
    let shown = run.until("the typed entries", |screen| {
        screen.more.proton.variables.len() == 4
    });
    let var = |name: &str| variable_row(&shown, name);
    assert_eq!(
        (var("MANGOHUD").line.as_str(), var("MANGOHUD").dimmed),
        ("", false)
    );
    assert_eq!(
        var("HOME").line,
        "SixStar sets this one itself. Yours isn't used."
    );
    assert!(!var("HOME").dimmed);
    assert_eq!(
        (
            var("LARP_RESOLUTION").value.as_str(),
            var("LARP_RESOLUTION").line.as_str()
        ),
        ("1x1", "")
    );
    assert_eq!(
        var("gamma").line,
        "Sets larp's setting in its settings file."
    );

    // A name the OS cannot store is refused and keeps nothing.
    run.handle(Event::AddVariable(Variable {
        name: "A=B".into(),
        value: "1".into(),
    }));
    let shown = run.during(Duration::from_millis(200));
    assert!(
        shown
            .iter()
            .all(|screen| screen.more.proton.variables.len() == 4)
    );

    // The person's own setting and a page row named by larp's key.
    run.handle(Event::AddCustomSetting(
        SettingFile::Picture,
        "my_key".into(),
        "7".into(),
    ));
    let shown = run.until("the custom row", |screen| {
        screen
            .more
            .graphics
            .rows
            .iter()
            .any(|row| row.kind == GraphicsKind::Custom && row.name == "picture/my_key")
    });
    let custom = desktop_graphics_row(&shown, "picture/my_key");
    assert_eq!(
        (
            custom.label.as_str(),
            custom.value.as_str(),
            custom.source
        ),
        ("my_key", "7", Some(Source::Person))
    );
    assert!(!custom.dimmed && custom.left_out.is_none() && custom.remove);
    run.handle(Event::AddCustomSetting(
        SettingFile::Picture,
        "frame_rate".into(),
        "1500".into(),
    ));
    let shown = run.until("the known row set", |screen| {
        desktop_graphics_row(screen, "LARP_FRAME_RATE").value == "1500"
    });
    assert_eq!(
        desktop_graphics_row(&shown, "LARP_FRAME_RATE").source,
        Some(sixstar::ui::Source::Person)
    );
    assert!(
        shown
            .more
            .graphics
            .rows
            .iter()
            .all(|row| row.name != "picture/frame_rate"),
        "a name the page has became a new row"
    );
    assert_eq!(
        shown.more.graphics.reveal,
        shown
            .more
            .graphics
            .rows
            .iter()
            .position(|row| row.name == "LARP_FRAME_RATE")
    );
    assert!(shown.more.graphics.reveal_serial > 0);
    let saved = home.settings();
    assert_eq!(
        saved
            .profile_switches
            .get("picture/my_key")
            .map(String::as_str),
        Some("7")
    );
    assert_eq!(
        saved
            .profile_switches
            .get("LARP_FRAME_RATE")
            .map(String::as_str),
        Some("1500")
    );
    assert_eq!(
        saved.extra_variables.get("MANGOHUD").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        saved.extra_variables.get("gamma").map(String::as_str),
        Some("999")
    );

    // A start with the switch on gives the game all of it, and says so in the run log.
    let shown = play_once(&mut run);
    assert_eq!(shown.left_out, None, "{:?}", shown.stage);
    let env = with_switch_off_dump();
    assert!(env.contains("MANGOHUD=1"), "{env:?}");
    assert!(env.contains("LARP_RESOLUTION=1x1"), "{env:?}");
    let file = fs::read_to_string(&larp_file).expect("larp's settings file");
    assert!(file.lines().any(|line| line == "my_key = 7"), "{file:?}");
    assert!(file.lines().any(|line| line == "gamma = 999"), "{file:?}");
    let log = fs::read_to_string(home.folders().data.join("logs/sixstar-run-000001.log"))
        .expect("the first run's log");
    let first = log.lines().next().unwrap_or_default();
    assert!(
        first.starts_with("sixstar: lists off, let through: "),
        "{first:?}"
    );
    for name in [
        "MANGOHUD",
        "HOME",
        "LARP_RESOLUTION",
        "gamma",
        "picture/my_key",
    ] {
        assert!(first.contains(name), "{name}: {first:?}");
    }
    assert!(first.contains(&older.display().to_string()), "{first:?}");

    // Switch off: everything stays saved; the pages dim it and name why; the start leaves it out.
    let before = home.settings();
    run.handle(Event::ListsOff(false));
    let shown = run.until("the lists on again", |screen| {
        !screen.more.advanced.lists_off && screen.stage == Stage::Closed
    });
    assert_eq!(
        home.settings().extra_variables,
        before.extra_variables,
        "turning the switch off lost or changed a variable"
    );
    assert_eq!(
        home.settings().profile_switches,
        before.profile_switches,
        "turning the switch off lost or changed a custom setting"
    );
    let var = |name: &str| variable_row(&shown, name);
    for (name, reason) in [
        ("MANGOHUD", "Left out: MANGOHUD isn't an allowed variable."),
        ("HOME", "Left out: HOME isn't an allowed variable."),
        (
            "LARP_RESOLUTION",
            "Left out: The setting LARP_RESOLUTION doesn't take that value.",
        ),
        ("gamma", "Left out: gamma isn't an allowed variable."),
    ] {
        assert_eq!(
            (var(name).line.as_str(), var(name).dimmed),
            (reason, true),
            "{name}"
        );
    }
    let custom = desktop_graphics_row(&shown, "picture/my_key");
    assert_eq!(custom.value, "7");
    assert!(custom.dimmed);
    assert_eq!(
        custom.left_out.as_deref(),
        Some(
            "Left out: SixStar doesn't know this setting. Turn on Unlisted settings to use it."
        )
    );
    let frame = desktop_graphics_row(&shown, "LARP_FRAME_RATE");
    assert_eq!(
        frame.problem.as_deref(),
        Some("Your change to Frame-rate cap isn't supported in this version.")
    );
    let old = older_build(&shown);
    assert!(!old.untested);
    assert!(old.refused.is_some());
    assert_eq!(
        shown.more.proton.builds[shown.more.proton.chosen].name,
        "GE-Proton9-27"
    );

    let shown = play_once(&mut run);
    let env = with_switch_off_dump();
    assert!(env.contains("MANGOHUD=unset"), "{env:?}");
    assert!(!env.contains("LARP_RESOLUTION=1x1"), "{env:?}");
    let file = fs::read_to_string(&larp_file).expect("larp's settings file");
    assert!(!file.contains("my_key"), "{file:?}");
    assert!(!file.contains("gamma = 999"), "{file:?}");
    let left_out = shown.left_out.expect("the line on what was left out");
    // The line names the first three of the seven; the run log names each.
    for part in ["LARP_FRAME_RATE", "picture/my_key", "HOME", "4 more"] {
        assert!(left_out.contains(part), "{part}: {left_out:?}");
    }
    let log = fs::read_to_string(home.folders().data.join("logs/sixstar-run-000002.log"))
        .expect("the second run's log");
    assert!(
        !log.contains("sixstar: lists off"),
        "the switch says off now"
    );
    let named: Vec<&str> = log
        .lines()
        .filter_map(|line| line.strip_prefix("sixstar: left out: "))
        .filter_map(|line| line.split_once(": ").map(|(name, _)| name))
        .collect();
    assert_eq!(
        named,
        [
            "LARP_FRAME_RATE",
            "picture/my_key",
            "HOME",
            "LARP_RESOLUTION",
            "MANGOHUD",
            "gamma",
            &older.display().to_string(),
        ]
    );

    // Switch on again: nothing changed; the pages show the entries used again, and so does the
    // next start.
    run.handle(Event::ListsOff(true));
    let shown = run.until("the lists off again", |screen| {
        screen.more.advanced.lists_off && !screen.changes.showing
    });
    assert_eq!(home.settings().extra_variables, before.extra_variables);
    assert_eq!(home.settings().profile_switches, before.profile_switches);
    let var = |name: &str| variable_row(&shown, name);
    assert_eq!(var("MANGOHUD").line, "");
    assert!(!var("MANGOHUD").dimmed);
    assert_eq!(
        var("HOME").line,
        "SixStar sets this one itself. Yours isn't used."
    );
    let custom = desktop_graphics_row(&shown, "picture/my_key");
    assert!(!custom.dimmed && custom.left_out.is_none());
    assert_eq!(custom.source, Some(Source::Person));
    assert!(custom.tip.contains("Picture"), "its file: {}", custom.tip);
    play_once(&mut run);
    let env = with_switch_off_dump();
    assert!(env.contains("MANGOHUD=1"), "{env:?}");
    let file = fs::read_to_string(&larp_file).expect("larp's settings file");
    assert!(file.lines().any(|line| line == "my_key = 7"), "{file:?}");
    assert!(file.lines().any(|line| line == "gamma = 999"), "{file:?}");
}

/// An import with the switch on keeps the settings the table lacks as the person's own rows and
/// counts them apart; with the switch off it says how many were left out, as before.
#[test]
fn an_import_counts_the_settings_the_page_does_not_know_apart() {
    let home = Home::new("lists-import");
    let mut settings = picked(&home);
    settings.lists_off = true;
    keep(&home, &settings);
    let mut run = Run::start_with(&home, &check(), parts());
    graphics_ready(&mut run);
    let import = |run: &mut Run, name: &str, text: &str| -> String {
        let file = home.root.join(name);
        fs::write(&file, text).expect("write the import file");
        run.handle(Event::Import);
        run.until("the typed import path", |screen| {
            matches!(
                screen.more.graphics.form,
                Some(GraphicsForm::ImportPath { .. })
            )
        });
        run.handle(Event::ImportPath(file.to_string_lossy().into_owned()));
        let shown = run.until("the import line", |screen| {
            screen
                .more
                .graphics
                .notice
                .as_ref()
                .is_some_and(|notice| !notice.failed && notice.text.starts_with("Imported"))
        });
        shown.more.graphics.notice.expect("the notice").text
    };
    let line = import(
        &mut run,
        "three.ini",
        "[larp-settings]\nformat = larp-settings\nversion = 1\n[settings]\ngamma = 9\n\
         my_foo = 1\nmy_bar = 2\nmy_baz = 3\n",
    );
    assert_eq!(
        line,
        "Imported 4 settings! 3 of them aren't on this page and stand under YOUR OWN SETTINGS."
    );
    let shown = run.until("the imported rows", |screen| {
        ["picture/my_foo", "picture/my_bar", "picture/my_baz"]
            .iter()
            .all(|name| {
                screen
                    .more
                    .graphics
                    .rows
                    .iter()
                    .any(|row| row.kind == GraphicsKind::Custom && row.name == *name)
            })
    });
    for key in ["my_foo", "my_bar", "my_baz"] {
        let row = desktop_graphics_row(&shown, &format!("picture/{key}"));
        assert_eq!(row.label, key);
        assert_eq!(row.source, Some(Source::Person));
        assert!(!row.dimmed && row.remove);
        assert_eq!(
            home.settings()
                .profile_switches
                .get(&format!("picture/{key}"))
                .map(String::as_str),
            Some(row.value.as_str())
        );
    }
    let one = import(
        &mut run,
        "one.ini",
        "[larp-settings]\nformat = larp-settings\nversion = 1\n[settings]\nonly_one = 1\n",
    );
    assert_eq!(
        one,
        "Imported 1 setting! 1 of them isn't on this page and stands under YOUR OWN SETTINGS."
    );
    drop(run);

    // Switch off: the same file leaves the unknown names out and counts them as left out.
    let mut off = home.settings();
    off.lists_off = false;
    off.profile_switches.clear();
    keep(&home, &off);
    let mut run = Run::start_with(&home, &check(), parts());
    graphics_ready(&mut run);
    let line = import(
        &mut run,
        "off.ini",
        "[larp-settings]\nformat = larp-settings\nversion = 1\n[settings]\ngamma = 9\n\
         my_foo = 1\nmy_bar = 2\nmy_baz = 3\n",
    );
    assert_eq!(line, "Imported 1 setting. 3 settings left out.");
    assert!(
        home.settings()
            .profile_switches
            .keys()
            .all(|key| !key.starts_with("picture/"))
    );
    let shown = run.until("no custom rows", |screen| {
        screen
            .more
            .graphics
            .rows
            .iter()
            .all(|row| row.kind != GraphicsKind::Custom)
    });
    assert!(
        shown
            .more
            .graphics
            .rows
            .iter()
            .all(|row| row.label != "YOUR OWN SETTINGS")
    );
}

/// Risk "what the page says about an entry differs from what the start does with it": a custom
/// entry the game changed is asked about like any other, and KEEP keeps the game's value.
#[test]
fn a_game_changed_custom_setting_is_asked_about_and_kept() {
    let home = Home::new("lists-custom-changed");
    let mut settings = picked(&home);
    settings.lists_off = true;
    settings
        .profile_switches
        .insert("picture/foo".to_owned(), "7".to_owned());
    keep(&home, &settings);
    game_sets(&home, "foo", "9");
    let mut run = Run::start_with(&home, &check(), parts());
    ready(&mut run);
    play_once(&mut run);
    let shown = run.until("the question", |screen| {
        screen.changes.showing && screen.changes.rows.len() == 1
    });
    let row = &shown.changes.rows[0];
    assert_eq!(
        (row.label.as_str(), row.sixstar.as_str(), row.game.as_str()),
        ("foo", "7", "9")
    );
    run.handle(Event::KeepChanges);
    let shown = run.until("kept", |screen| {
        !screen.changes.showing
            && home
                .settings()
                .profile_switches
                .get("picture/foo")
                .map(String::as_str)
                == Some("9")
    });
    let row = desktop_graphics_row(&shown, "picture/foo");
    assert_eq!(row.value, "9");
    assert_eq!(settings_file_last(&home, "foo").as_deref(), Some("foo = 9"));
}

/// Risk "what the page says about an entry differs from what the start does with it": going back
/// writes SixStar's value over the game's custom line.
#[test]
fn a_game_changed_custom_setting_goes_back_to_the_pages_value() {
    let home = Home::new("lists-custom-back");
    let mut settings = picked(&home);
    settings.lists_off = true;
    settings
        .profile_switches
        .insert("picture/foo".to_owned(), "7".to_owned());
    keep(&home, &settings);
    game_sets(&home, "foo", "9");
    let mut run = Run::start_with(&home, &check(), parts());
    ready(&mut run);
    play_once(&mut run);
    run.until("the question", |screen| {
        screen.changes.showing && screen.changes.rows.len() == 1
    });
    run.handle(Event::RestoreChanges);
    run.until("restored", |screen| {
        !screen.changes.showing && screen.changes.rows.is_empty()
    });
    assert_eq!(
        home.settings()
            .profile_switches
            .get("picture/foo")
            .map(String::as_str),
        Some("7")
    );
    assert_eq!(settings_file_last(&home, "foo").as_deref(), Some("foo = 7"));
}

/// The stand-in game sets `key` of larp's settings file to `value` once, as larp's menu does, and
/// leaves every other line as it is; later games change nothing.
fn game_sets(home: &Home, key: &str, value: &str) {
    say(
        home,
        "stand-in.sh",
        &format!(
            "if [ ! -e '{marker}' ]; then\n  touch '{marker}'\n  while IFS= read -r line; do\n    \
             case \"$line\" in\n      {key}\\ =*) printf '{key} = {value}\\n' ;;\n      \
             *) printf '%s\\n' \"$line\" ;;\n    esac\n  done < '{file}' > '{temp}'\n  \
             mv '{temp}' '{file}'\nfi\nexit 0",
            marker = home.root.join("game-set").display(),
            file = title_folder(home).join("settings.ini").display(),
            temp = title_folder(home).join("settings.ini.new").display(),
        ),
    );
}

/// A setting typed among the variables counts over the Graphics page: a value of larp's menu that
/// the person keeps over it goes into that entry, so the next start leaves it in the file.
#[test]
fn a_value_kept_over_a_typed_entry_outlives_the_next_start() {
    let home = Home::new("lists-kept-over-typed");
    let mut settings = picked(&home);
    settings.lists_off = true;
    settings
        .extra_variables
        .insert("gamma".to_owned(), "999".to_owned());
    keep(&home, &settings);
    game_sets(&home, "gamma", "15");
    let mut run = Run::start_with(&home, &check(), parts());
    ready(&mut run);
    run.saves_read();
    run.handle(Event::Play);
    run.until("the question", |screen| {
        screen.changes.showing
            && screen
                .changes
                .rows
                .iter()
                .any(|row| row.label == "Gamma" && row.sixstar == "999" && row.game == "15")
    });
    run.handle(Event::KeepChanges);
    run.until("kept", |screen| !screen.changes.showing);
    play_once(&mut run);
    assert_eq!(
        settings_file_last(&home, "gamma").as_deref(),
        Some("gamma = 15"),
        "the next start wrote the typed entry over the kept value"
    );
}

/// The copied report says that the switch is on and what the start let through, independent of
/// how long the log is, and with the person's home folder still hidden.
#[test]
fn the_copied_report_names_the_switch_and_what_it_let_through_with_a_long_log() {
    let home = Home::new("lists-report");
    let older = home.root.join("GE-Proton9-27");
    proton(&older, Some(STEAM_RUNTIME_3));
    let mut settings = picked(&home);
    settings.lists_off = true;
    settings.proton = Proton::installed(older);
    settings
        .extra_variables
        .insert("MANGOHUD".to_owned(), "1".to_owned());
    settings
        .profile_switches
        .insert("picture/my_key".to_owned(), "7".to_owned());
    keep(&home, &settings);
    let lines: String = (0..250)
        .map(|index| format!("echo 'line {index}'\n"))
        .collect();
    say(
        &home,
        "stand-in.sh",
        &format!("echo EARLY-MARKER\n{lines}echo '[larp exited with code -1073741819]'\nexit 5"),
    );
    let mut run = Run::start_with(&home, &check(), parts());
    ready(&mut run);
    run.saves_read();
    run.handle(Event::Play);
    run.until("crashed", |screen| {
        matches!(screen.stage, Stage::Crashed(_))
    });
    run.handle(Event::CopyReport);
    let shown = run.until("the report", |screen| screen.crash.report.is_some());
    let report = shown.crash.report.expect("the copied report").text;
    let report = report.to_string();
    assert!(
        report.contains("lists: off, let through: variables MANGOHUD"),
        "{report}"
    );
    assert!(report.contains("settings picture/my_key"), "{report}");
    let home_path = home.root.display().to_string();
    assert!(
        !report.contains(&home_path),
        "the home folder stayed: {report}"
    );
    assert!(
        report.contains("older Proton ~/GE-Proton9-27"),
        "the older Proton was not named with the home folder shortened: {report}"
    );
    assert!(
        !report.contains("EARLY-MARKER"),
        "the report held the whole log"
    );
}

/// A game that leaves a custom setting as SixStar wrote it asks nothing; the page's own entry is
/// the one the start gave larp.
#[test]
fn an_unchanged_custom_setting_asks_nothing() {
    let home = Home::new("lists-custom-unchanged");
    let mut settings = picked(&home);
    settings.lists_off = true;
    settings
        .profile_switches
        .insert("picture/foo".to_owned(), "7".to_owned());
    keep(&home, &settings);
    say(&home, "stand-in.sh", "exit 0");
    let mut run = Run::start_with(&home, &check(), parts());
    ready(&mut run);
    run.saves_read();
    run.handle(Event::Play);
    run.until("the game ended", |screen| {
        screen.stage == Stage::Closed || screen.stage == Stage::Stopped
    });
    let screens = run.during(Duration::from_millis(400));
    assert!(
        screens.iter().all(|screen| !screen.changes.showing),
        "an unchanged custom setting asked"
    );
    let file = title_folder(&home).join("settings.ini");
    let text = fs::read_to_string(&file).expect("larp's settings file");
    assert!(text.lines().any(|line| line == "foo = 7"), "{text:?}");
    assert_eq!(
        home.settings()
            .profile_switches
            .get("picture/foo")
            .map(String::as_str),
        Some("7")
    );
}
