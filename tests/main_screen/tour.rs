//! A walk through the states of Play, the tabs of Settings and the places beside them, at the
//! smallest window, the measured one and a large one: nothing is cut or runs into anything else,
//! and each state is written down as a picture to look at.

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use sixstar::ui::{
    BuildCard, BuildOffer, BuildRef, BuildSource, BuildWork, FolderBox, LauncherAction,
    NewLauncher, Offer, Offered, Page, Phase, Platform, Progress, ProtonSwitch, Screen, Section,
    Slot, Spot, Stage, StorageClear, StoragePage, UntestedCard, VariableRow,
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

fn proton() -> Vec<(&'static str, Screen)> {
    let variable = |name: &str, value: &str, line: &str, dimmed| VariableRow {
        name: name.into(),
        value: value.into(),
        line: line.into(),
        dimmed,
    };
    let mut filled = screens::settings(Section::Proton);
    filled.more.proton.variables = vec![
        variable("DXVK_FRAME_RATE", "60", "", false),
        variable(
            "VKD3D_SHADER_CACHE_PATH",
            "/mnt/games/a-folder-for-everything/shader-caches/vkd3d-proton/of-this-game",
            "",
            false,
        ),
        variable(
            "WINEPREFIX",
            "/mnt/other",
            "SixStar sets this one itself. Yours isn't used.",
            true,
        ),
        variable(
            "MY_OWN_ONE",
            "1",
            "Left out: not an allowed variable.",
            true,
        ),
    ];
    let mut unsafe_all = filled.clone();
    unsafe_all.page = Page::Settings(Section::Safety);
    unsafe_all.more.advanced.sandbox_off = true;
    unsafe_all.more.advanced.lists_off = true;
    let mut refused = screens::settings(Section::Proton);
    refused.more.proton.builds[1].refused = Some(
        "GE-Proton 9-20 needs an unsupported older runtime. Pick GE-Proton 11 or newer.".into(),
    );
    refused.more.proton.winecfg_failure = Some("winecfg didn't start.".into());
    refused.more.proton.reset_failure = Some("The data folder's drive is full.".into());
    refused.more.unsaved = Some(Spot::Switch(ProtonSwitch::Hdr));
    let mut playing = screens::settings(Section::Proton);
    playing.more.proton.unavailable = Some("Close the game first.".into());
    let mut reset = screens::settings(Section::Proton);
    reset.more.proton.reset_done = Some("Reset. Your saves are still there.".into());
    vec![
        ("filled", filled),
        ("unsafe", unsafe_all),
        ("refused", refused),
        ("playing", playing),
        ("reset", reset),
    ]
}

fn storage() -> Vec<(&'static str, Screen)> {
    let with = |page: StoragePage| {
        let mut screen = screens::settings(Section::Storage);
        screen.storage = Box::new(page);
        screen
    };
    let mut blocked = screens::storage_filled();
    blocked.blocked = Some("Clearing waits until the game ends.".into());
    let mut clearing = screens::storage_filled();
    clearing.clearing = Some(StorageClear::ShaderCache);
    let mut one_build = screens::storage_filled();
    one_build.parts[0].builds.truncate(1);
    one_build.parts[0].builds[0].bytes = screens::STORAGE_BYTES[0];
    let mut plain = with(one_build);
    plain.more.folders.extra.clear();
    plain.more.folders.changed = false;
    let mut typing = with(screens::storage_filled());
    typing.more.folders.typing = Some((
        FolderBox::Data,
        "No window to choose in opened. Type the path.".into(),
    ));
    let mut typing_extra = with(screens::storage_filled());
    typing_extra.more.folders.typing = Some((
        FolderBox::Extra,
        "No window to choose in opened. Type the path.".into(),
    ));
    let mut bad = with(screens::storage_filled());
    bad.more.folders.data_folder = Some(
        "/run/media/somebody/a-drive-with-a-long-name/games/launchers/sixstar/data-folder".into(),
    );
    bad.more.folders.data_folder_problem = Some("No permission to write there.".into());
    bad.more.folders.extra[0].problem = Some("The folder is gone.".into());
    let mut windows = with(screens::storage_filled());
    windows.platform = Platform::Windows;
    vec![
        ("filled", with(screens::storage_filled())),
        ("plain", plain),
        ("counting", with(screens::storage_counting())),
        ("cleared", with(screens::storage_cleared())),
        ("clearing", with(clearing)),
        ("blocked", with(blocked)),
        ("typing", typing),
        ("typing-extra", typing_extra),
        ("bad-folder", bad),
        ("windows", windows),
    ]
}

/// The Updates tab with the tested Proton and two builds of their makers'.
fn updates_tab() -> Screen {
    let mut screen = screens::settings(Section::Updates);
    screen.more.proton.chosen = 0;
    screen.more.updates.proton = Some("8.0".into());
    screen.more.updates.changed = false;
    screen.more.updates.daily = true;
    screen.builds.cards = vec![
        BuildCard::official(Some("v1.3.0".into()), true),
        maker("Alpine", "v5"),
        maker("Fast", "v1.2"),
    ];
    screen.builds.consents = vec![String::new(); 3];
    screen.more.updates.current_builds =
        vec![BuildRef::Id("alpine".into()), BuildRef::Id("fast".into())];
    screen
}

fn updates() -> Vec<(&'static str, Screen)> {
    let newer = |line: Option<&str>, failed, action| NewLauncher {
        version: Some("0.2.0".into()),
        news: "Save sets, a shorter first start and three crash fixes.".into(),
        line: line.map(str::to_owned),
        failed,
        action,
        enabled: true,
    };
    let current = updates_tab();
    let mut never = updates_tab();
    never.more.updates.current = false;
    never.more.updates.larp_current = false;
    never.more.updates.checked = None;
    never.more.updates.current_builds.clear();
    let mut checking = never.clone();
    checking.more.updates.checking = true;
    let mut failed = never.clone();
    failed.more.updates.news = Some("No update server responded. Retrying tomorrow.".into());
    let mut offers = updates_tab();
    offers.more.updates.offers = screens::offered().more.updates.offers;
    offers.more.updates.offers.push(Offer {
        what: Offered::Proton,
        version: "GE-Proton11-20".into(),
        notes: String::new(),
        size: 480_000_000,
        waits: false,
        cancels: false,
        source_larp: false,
        problem: None,
    });
    offers.more.updates.news = Some("From the next start: new presets and 2 crash fixes.".into());
    offers.more.updates.new_launcher = Some(newer(
        None,
        false,
        LauncherAction::Get(screens::launcher_offer()),
    ));
    offers.more.updates.current_builds.clear();
    offers.builds.cards[1].offer = Some(BuildOffer {
        version: "v6".into(),
        size: 96_000_000,
        repair: false,
        changed: false,
    });
    offers.builds.cards[2].offer = Some(BuildOffer {
        version: "v1.2".into(),
        size: 90_000_000,
        repair: true,
        changed: false,
    });
    let mut under_way = offers.clone();
    under_way.more.updates.news = None;
    under_way.more.updates.offers[0].waits = true;
    under_way.more.updates.new_launcher = Some(newer(
        Some("Downloading: 41%"),
        false,
        LauncherAction::Cancel,
    ));
    under_way.builds.cards[1].work = Some(BuildWork::Installing(Progress::Active {
        done: 31_000_000,
        total: 96_000_000,
    }));
    let mut taken = updates_tab();
    taken.more.updates.larp = Some("v1.4.0".into());
    taken.more.updates.taken = vec![Offered::Larp];
    // A Proton of the person's own, over a newer tested one.
    taken.more.proton.chosen = 1;
    taken.more.updates.proton = Some("9.0".into());
    let mut own_proton = offers.clone();
    own_proton.more.proton.chosen = 1;
    own_proton.more.updates.proton = Some("9.0".into());
    let mut relaunch = updates_tab();
    relaunch.more.updates.new_launcher = Some(NewLauncher {
        news: "Installed.".into(),
        ..newer(None, false, LauncherAction::Relaunch)
    });
    let mut broken = updates_tab();
    broken.more.updates.new_launcher = Some(newer(
        Some("one.example is unreachable. Check your network."),
        true,
        LauncherAction::Get(screens::launcher_offer()),
    ));
    let mut link = updates_tab();
    link.more.sources.unchecked = true;
    link.more.sources.repository = Some("https://forge.example/somebody/larp-fast".into());
    link.more.updates.larp_source = Some("forge.example/somebody/larp-fast".into());
    link.more.updates.larp_damaged = true;
    link.more.updates.larp_current = false;
    vec![
        ("current", current),
        ("never-checked", never),
        ("checking", checking),
        ("failed", failed),
        ("offers", offers),
        ("under-way", under_way),
        ("taken", taken),
        ("own-proton", own_proton),
        ("relaunch", relaunch),
        ("launcher-failed", broken),
        ("own-larp", link),
    ]
}

fn sources() -> Vec<(&'static str, Screen)> {
    let mut link = screens::settings(Section::Sources);
    let sources = &mut link.more.sources;
    sources.repository = Some("https://forge.example/somebody/larp-fast".into());
    sources.unchecked = true;
    sources.changed = true;
    sources.line = "v1.4.0 installed".into();
    sources.rows[1].added = vec![
        "https://mirror.example/a-folder-with-a-long-name/of-many-files/GE-Proton11-19-x86_64.tar.gz"
            .into(),
        "https://mirror.example/proton.tar.gz".into(),
    ];
    let mut troubled = link.clone();
    troubled.more.sources.line = "Not downloaded yet".into();
    troubled.more.sources.problem =
        Some("forge.example is unreachable. Check your network, then try again.".into());
    let mut locked = screens::settings(Section::Sources);
    locked.more.sources.locked =
        Some("SixStar is open in another window. Close that one first.".into());
    vec![
        ("link", link),
        ("link-failed", troubled),
        ("locked", locked),
    ]
}

fn logs() -> Vec<(&'static str, Screen)> {
    let now = SystemTime::now();
    vec![
        ("many", screens::logs_games(now, 12)),
        ("none", screens::logs_none()),
        ("report", screens::logs_report(now)),
        ("no-log", screens::logs_no_log(now)),
        ("compare", screens::compare_screen(now, 4, 4, false)),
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

/// The sample calls its safety changed whatever its switches say, which the program never does.
fn honest(screen: &Screen) -> Screen {
    let mut screen = screen.clone();
    let safety = &mut screen.more.advanced;
    safety.changed = safety.sandbox_off || safety.lists_off;
    screen
}

/// What a press or the keyboard brings up on the tabs, which no screen holds: a form, a question, a
/// tip.
enum Reach {
    Press(&'static str),
    Tab(&'static str),
}

#[test]
fn what_opens_on_the_settings_tabs_is_tidy() {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("tour");
    fs::create_dir_all(&folder).expect("create the picture directory");
    let opened = Opened::new(&screens::found(), WINDOWS[0]);
    let mut untidy = Vec::new();
    for (width, height) in WINDOWS {
        for (name, section, reach) in [
            ("variable", Section::Proton, Reach::Press("Add variable")),
            ("sandbox", Section::Safety, Reach::Press("Sandbox")),
            ("lists", Section::Safety, Reach::Press("Unlisted settings")),
            (
                "clear",
                Section::Storage,
                Reach::Press("Clear Shader cache"),
            ),
            ("address", Section::Sources, Reach::Press("Add Proton")),
            ("tip-switch", Section::Proton, Reach::Tab("Raw mouse input")),
            (
                "tip-writable",
                Section::Storage,
                Reach::Tab("Writable: /mnt/music"),
            ),
            ("tip-check", Section::Updates, Reach::Tab("Check daily")),
        ] {
            // Another place in between puts away what the last state opened.
            opened.display(&screens::found());
            opened.headless.point_at((1.0, 1.0));
            opened.headless.resize(width, height);
            opened.display(&honest(&screens::settings(section)));
            match reach {
                Reach::Press(control) => opened.invoke(control),
                Reach::Tab(control) => opened.tab_to(control),
            }
            opened.settle();
            let what = format!("opened-{name}-{width}x{height}");
            opened
                .headless
                .picture(width, height)
                .write(&folder.join(format!("{what}.ppm")));
            // A tip lies over what it explains nothing about.
            if !name.starts_with("tip") {
                untidy.extend(opened.untidy(&what));
            }
            opened.headless.press(Key::Escape);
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
            opened.display(&honest(screen));
            let what = format!("{part}-{name}-{width}x{height}");
            opened
                .headless
                .picture(width, height)
                .write(&folder.join(format!("{what}.ppm")));
            untidy.extend(opened.untidy(&what));
        }
    }
    // An address too long for its row loses its middle, and its tip has it whole.
    untidy.retain(|fault| {
        part != "sources" || !fault.contains(": cut: ") || !fault.contains("\"https://")
    });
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
fn every_state_of_proton_is_tidy() {
    walk("proton", &proton());
}

#[test]
fn every_state_of_storage_is_tidy() {
    walk("storage", &storage());
}

#[test]
fn every_state_of_updates_is_tidy() {
    walk("updates", &updates());
}

#[test]
fn every_state_of_sources_is_tidy() {
    walk("sources", &sources());
}

#[test]
fn every_state_of_logs_is_tidy() {
    walk("logs", &logs());
}

#[test]
fn every_other_place_is_tidy() {
    walk("place", &places());
}
