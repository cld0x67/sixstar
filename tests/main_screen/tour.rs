//! A walk through the states of Play, the tabs of Settings and the places beside them, at the
//! smallest window, the measured one and a large one: nothing is cut or runs into anything else,
//! and each state is written down as a picture to look at.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use i_slint_core::items::AccessibleRole;
use sixstar::engine::list::Overrides;
use sixstar::engine::preset::{Computer, graphics as preset_graphics};
use sixstar::engine::state::Settings;
use sixstar::ui::{
    BuildCard, BuildRef, BuildSource, GraphicsControl, GraphicsForm, GraphicsKind,
    GraphicsSettings, Page, Phase, Platform, Screen, Section, Slot, Stage, UntestedCard,
};
use slint::platform::Key;

use crate::common::screens;
use crate::opened::Opened;

/// The three windows: measured, smallest, and a large one.
const WINDOWS: [(u16, u16); 3] = [(1000, 680), (760, 560), (2560, 1440)];

fn play() -> Vec<(&'static str, Screen)> {
    let now = SystemTime::now();
    let with = |stage: Stage| Screen {
        stage,
        ..screens::found()
    };
    let mut starting = screens::running_at(Phase::Starting);
    starting.allowed = [].into();
    let mut first_shaders = screens::running_at(Phase::Shaders {
        left: 54_173,
        all: None,
    });
    let mut shaders = screens::running_at(Phase::Shaders {
        left: 34_100,
        all: Some(60_619),
    });
    for screen in [&mut first_shaders, &mut shaders] {
        if let Stage::Running(running) = &mut screen.stage {
            running.lines = vec!["The first start takes 10 to 30 minutes.".into()];
        }
    }
    let mut running = screens::running();
    if let Stage::Running(running) = &mut running.stage {
        running.since = now.checked_sub(Duration::from_secs(3734));
    }
    let mut updates = screens::offered();
    updates.play_time = screens::long_total(now).play_time;
    let mut chosen_other = screens::found();
    chosen_other.picture.chosen = 0;
    chosen_other.picture.line = Some("4K, full textures. For cards with 16 GB and more.".into());
    chosen_other.more.graphics.has_changes = true;
    let mut searching = screens::found();
    searching.exe = Slot::Searching {
        path: "/mnt/games/my-game".into(),
        slow: true,
    };
    let mut untested = screens::found();
    untested.untested_card = Some(UntestedCard);
    let mut unsafe_box = screens::found();
    unsafe_box.more.advanced.sandbox_off = true;
    let mut sheet = screens::found();
    sheet.builds.sheet = true;
    sheet.builds.cards = vec![
        BuildCard::official(Some("v1.3.1".into()), true),
        maker("Alpine", "v5"),
        maker("Fast", "v1.2"),
    ];
    sheet.builds.consents = vec![String::new(); 3];
    let mut other_build = sheet.clone();
    other_build.builds.sheet = false;
    other_build.builds.chosen = 1;
    let mut windows = screens::found();
    windows.platform = Platform::Windows;
    vec![
        ("empty", screens::empty()),
        ("ready", screens::found()),
        ("after-games", screens::after_game(now)),
        ("getting", screens::getting()),
        ("starting", starting),
        ("shaders-first", first_shaders),
        ("shaders", shaders),
        ("running", running),
        ("crash", screens::crash()),
        ("crash-known", screens::known_crash()),
        ("crash-step", screens::crash_with_a_step()),
        ("stuck", screens::stuck()),
        ("searching", searching),
        (
            "blocked",
            with(Stage::Blocked(
                "Bubblewrap is missing. Install it with your package manager.".into(),
            )),
        ),
        ("warnings", screens::full_picture(screens::found())),
        ("update", updates),
        ("other-preset", chosen_other),
        ("untested-card", untested),
        ("sandbox-off", unsafe_box),
        ("builds-open", sheet),
        ("other-build", other_build),
        ("windows", windows),
    ]
}

fn maker(name: &str, version: &str) -> BuildCard {
    BuildCard {
        id: BuildRef::Id(name.to_lowercase()),
        name: name.into(),
        line: format!("{name}, a build of the test's own."),
        source: BuildSource::Maker,
        version: Some(version.into()),
        installed: true,
        offer: None,
        ask_first: true,
        work: None,
        problem: None,
    }
}

fn settings() -> Vec<(&'static str, Screen)> {
    let now = SystemTime::now();
    let mut clean = screens::settings(Section::Proton);
    clean.more.proton.changed = false;
    clean.more.advanced.changed = false;
    let mut steam = screens::settings(Section::Launcher);
    steam.steam = Box::new(screens::steam_flatpak());
    let mut added = screens::settings(Section::Launcher);
    added.steam = Box::new(screens::steam_added_two());
    let mut changed = screens::settings(Section::Launcher);
    changed.more.window.changed = true;
    let mut updates = screens::settings(Section::Updates);
    updates.more.updates.offers = screens::offered().more.updates.offers;
    vec![
        ("graphics", screens::settings(Section::Graphics)),
        ("proton", screens::settings(Section::Proton)),
        ("proton-recommended", clean),
        ("safety", screens::settings(Section::Safety)),
        ("storage", screens::settings(Section::Storage)),
        ("updates", updates),
        ("sources", screens::settings(Section::Sources)),
        ("launcher", screens::settings(Section::Launcher)),
        ("launcher-changed", changed),
        ("launcher-flatpak", steam),
        ("launcher-added", added),
        ("logs", screens::logs(now)),
    ]
}

fn places() -> Vec<(&'static str, Screen)> {
    let at = |page| Screen {
        page,
        ..screens::found()
    };
    vec![
        ("builds", at(Page::Builds)),
        ("mods", at(Page::Mods)),
        ("saves", at(Page::Saves)),
    ]
}

/// The Graphics tab at its end, where two settings of larp's stand that the person added.
fn own_settings() -> Screen {
    let mut settings = Settings::default();
    settings.lists_off = true;
    settings.profile_switches = BTreeMap::from([
        ("picture/bloom_scale".to_owned(), "7".to_owned()),
        ("menu/accent".to_owned(), "blue".to_owned()),
    ]);
    let mut screen = screens::settings(Section::Graphics);
    screen.more.advanced.lists_off = true;
    let built = preset_graphics(
        Overrides::of(&settings),
        None,
        &Computer::default(),
        &settings.profile_switches,
        &[],
    );
    *screen.more.graphics = GraphicsSettings::from_settings(&built, &settings);
    screen.more.graphics.reveal = screen.more.graphics.custom_add_row;
    screen.more.graphics.reveal_serial = 1;
    screen
}

/// The boxes to type in on the Graphics tab: the name of a preset, and a setting of the person's
/// own under the list.
#[test]
fn the_forms_of_the_graphics_tab_are_tidy() {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("tour");
    fs::create_dir_all(&folder).expect("create the picture directory");
    let mut naming = screens::settings(Section::Graphics);
    naming.more.graphics.form = Some(GraphicsForm::Save {
        refused: Some("This name is taken.".into()),
    });
    let mut untidy = Vec::new();
    for (width, height) in WINDOWS {
        for (name, screen, opens) in [
            ("naming", naming.clone(), None),
            ("own", own_settings(), None),
            ("adding", own_settings(), Some("Add setting")),
        ] {
            let opened = Opened::new(&screen, (width, height));
            opened.settle();
            if let Some(button) = opens {
                opened.invoke(button);
                opened.settle();
            }
            let what = format!("graphics-{name}-{width}x{height}");
            opened
                .headless
                .picture(width, height)
                .write(&folder.join(format!("{what}.ppm")));
            untidy.extend(opened.untidy(&what));
        }
    }
    assert!(untidy.is_empty(), "{}", untidy.join("\n"));
}

fn walk(part: &str, states: &[(&'static str, Screen)]) {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("tour");
    fs::create_dir_all(&folder).expect("create the picture directory");
    let opened = Opened::new(&screens::found(), WINDOWS[0]);
    let mut untidy = Vec::new();
    for (width, height) in WINDOWS {
        for (name, screen) in states {
            opened.headless.point_at((1.0, 1.0));
            opened.headless.resize(width, height);
            opened.display(screen);
            let what = format!("{part}-{name}-{width}x{height}");
            opened
                .headless
                .picture(width, height)
                .write(&folder.join(format!("{what}.ppm")));
            untidy.extend(opened.untidy(&what));
            for control in opened.controls() {
                // The smallest thing to press is a dot of the presets, 20 px wide and cut to 14
                // where there are many.
                if control.edges.right - control.edges.left < 14.0 {
                    untidy.push(format!("{what}: collapsed: {control:?}"));
                }
            }
        }
    }
    assert!(untidy.is_empty(), "{}", untidy.join("\n"));
}

/// The two paths and the bar are the page's column: each spans all of it whatever the bar shows
/// and however long a path is.
#[test]
fn the_paths_and_the_bar_span_the_column_in_every_state_of_play() {
    let opened = Opened::new(&screens::found(), WINDOWS[0]);
    let mut wrong = Vec::new();
    for ((width, height), column) in WINDOWS.into_iter().zip([438.0, 330.0, 1300.0]) {
        for (state, screen) in play() {
            opened.headless.resize(width, height);
            opened.display(&screen);
            let nodes = opened.nodes();
            let named = |names: &[&str]| {
                nodes
                    .iter()
                    .find(|node| names.contains(&node.name.as_str()))
                    .map(|node| (node.edges.left, node.edges.right - node.edges.left))
            };
            let folder = named(&["Choose game folder", "Change game folder"]);
            let exe = named(&["Choose game exe", "Change game exe"]);
            let bar =
                named(&["Getting ready", "Compiling shaders", "Stop", "Stopping"]).or_else(|| {
                    nodes
                        .iter()
                        .find(|node| node.is_control() && node.name == "Play")
                        .map(|node| (node.edges.left, node.edges.right - node.edges.left))
                });
            let spans = |part: Option<(f32, f32)>| {
                part.is_some_and(|(left, wide)| {
                    folder.is_some_and(|(first, _)| (left - first).abs() < 1.0)
                        && (wide - column).abs() < 1.0
                })
            };
            if ![folder, exe, bar].into_iter().all(spans) {
                wrong.push(format!("{state} at {width}: {folder:?} {exe:?} {bar:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Tab goes through every setting of larp's from the first to the last and to the undo button of a
/// changed one, and Shift with Tab the same way back: a row the keyboard passes over cannot be
/// changed without a mouse.
#[test]
fn the_keyboard_reaches_every_setting_of_the_graphics_tab() {
    let mut screen = screens::settings(Section::Graphics);
    let rows = &mut screen.more.graphics.rows;
    // One changed row in the middle and one at the end, beside the one the sample has.
    let options: Vec<usize> = (0..rows.len())
        .filter(|&row| {
            rows[row].kind == GraphicsKind::Option && rows[row].control != GraphicsControl::None
        })
        .collect();
    for row in [options[options.len() / 2], options[options.len() - 1]] {
        rows[row].changed = true;
        rows[row].undo = true;
    }
    let stops: Vec<String> = rows
        .iter()
        .filter(|row| row.kind == GraphicsKind::Option)
        .flat_map(|row| {
            let own = if row.proton {
                Some("Open Proton".to_owned())
            } else {
                (row.control != GraphicsControl::None).then(|| row.label.clone())
            };
            let undo = (row.undo && !row.proton).then(|| format!("Put back {}", row.label));
            own.into_iter().chain(undo)
        })
        .collect();
    assert!(stops.len() > 100, "{}", stops.len());

    let opened = Opened::new(&screen, WINDOWS[0]);
    opened.tab_to(&stops[0]);
    for (index, stop) in stops.iter().enumerate().skip(1) {
        opened.headless.press(Key::Tab);
        opened.settle();
        assert_eq!(opened.focused().as_ref(), Some(stop), "stop {index}");
    }
    for (index, stop) in stops.iter().enumerate().rev().skip(1) {
        opened.headless.press(Key::Backtab);
        opened.settle();
        assert_eq!(opened.focused().as_ref(), Some(stop), "back at {index}");
    }
}

/// The buttons that go once they did what they say hand the keyboard to the tab's row: a person
/// without a mouse goes on from there.
#[test]
fn a_button_that_goes_with_its_act_hands_the_keyboard_on() {
    let changed = screens::settings(Section::Graphics);
    let mut own = changed.clone();
    own.more.graphics.own = Some("My preset".into());
    own.more.graphics.has_changes = true;
    for (button, before) in [
        ("Reset to recommended", &changed),
        ("Save to this preset", &own),
    ] {
        let opened = Opened::new(before, WINDOWS[0]);
        opened.tab_to(button);
        opened.headless.press(Key::Return);
        let mut after = before.clone();
        after.more.graphics.changed = false;
        after.more.graphics.has_changes = false;
        opened.display(&after);
        assert!(
            opened
                .controls()
                .iter()
                .all(|control| control.name != button),
            "{button} stays"
        );
        assert_eq!(opened.focused().as_deref(), Some("Graphics"), "{button}");
    }
}

/// Every group of settings can be picked in the smallest window: the row of names moves with the
/// arrow keys, and the one that is shown is all in view.
#[test]
fn the_arrow_keys_go_through_every_group_of_the_graphics_tab() {
    let screen = screens::settings(Section::Graphics);
    let opened = Opened::new(&screen, (760, 560));
    let shown = || {
        let nodes = opened.nodes();
        let mut chips: Vec<_> = nodes
            .into_iter()
            .filter(|node| node.role == AccessibleRole::Tab && node.selected == Some(true))
            .filter(|node| node.edges.left > 300.0)
            .collect();
        assert_eq!(chips.len(), 1, "one group is shown: {chips:?}");
        chips.remove(0)
    };
    let first = shown().name;
    opened.tab_to(&first);
    let mut seen = vec![first];
    loop {
        opened.headless.press(Key::RightArrow);
        // The list moves in one turn, and the chip that is shown for it in the next.
        for _ in 0..2 {
            opened.settle();
        }
        let chip = shown();
        assert!(
            chip.edges.left >= 300.0 && chip.edges.right <= 748.0,
            "{chip:?}"
        );
        assert_eq!(opened.focused().as_ref(), Some(&chip.name));
        if seen.last() == Some(&chip.name) {
            break;
        }
        seen.push(chip.name);
    }
    let groups: Vec<String> = screen
        .more
        .graphics
        .rows
        .iter()
        .filter(|row| !row.group.is_empty())
        .map(|row| row.group.clone())
        .fold(Vec::new(), |mut groups, group| {
            if groups.last() != Some(&group) {
                groups.push(group);
            }
            groups
        });
    assert_eq!(seen, groups);
}

#[test]
fn every_state_of_play_is_tidy() {
    walk("play", &play());
}

#[test]
fn every_tab_of_settings_is_tidy() {
    walk("settings", &settings());
}

#[test]
fn every_other_place_is_tidy() {
    walk("place", &places());
}
