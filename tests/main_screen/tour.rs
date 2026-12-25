//! A walk through the states of Play, the tabs of Settings and the places beside them, at the
//! smallest window, the measured one and a large one: nothing is cut or runs into anything else,
//! and each state is written down as a picture to look at.

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use sixstar::ui::{
    BuildCard, BuildRef, BuildSource, Page, Phase, Platform, Screen, Section, Slot, Stage,
    UntestedCard,
};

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
        }
    }
    assert!(untidy.is_empty(), "{}", untidy.join("\n"));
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
