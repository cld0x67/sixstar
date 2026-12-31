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
use sixstar::engine::state::{Settings, SourcePart};
use sixstar::ui::{
    AddBuild, BackupRow, BuildCard, BuildOffer, BuildQuestion, BuildRef, BuildSource, BuildWork,
    ChangedOption, ChangesQuestion, Event, FileChoice, FileRow, FolderBox, GraphicsControl,
    GraphicsForm, GraphicsKind, GraphicsSettings, LauncherAction, ModAction, ModCard, ModWarning,
    NewLauncher, Offer, Offered, OwnCard, Page, PathTyping, Phase, Platform, Progress,
    ProtonSwitch, SaveQuestion, SaveState, SavesPage, Screen, Section, SetCard, Slot, Spot, Stage,
    StorageBuild, StorageClear, StorageKind, StoragePage, UntestedCard, VariableRow,
};
use slint::platform::Key;

use crate::common::screens;
use crate::opened::Opened;

/// The three windows: measured, smallest, and a large one.
const WINDOWS: [(u16, u16); 3] = [(1000, 680), (760, 560), (2560, 1440)];
/// An own card's name of sixty letters, longer than any card has room for.
const LONG_OWN_NAME: &str = "A build of the person's own with a name of sixty letters now";
/// An owner name too long for the second line of a card or a row.
const LONG_OWN_OWNER: &str =
    "git.example/an-owner-name-that-is-far-too-long-for-the-second-line-of-a-card";
/// A Storage row of an own build with an owner too long for its line.
const LONG_STORAGE_ROW: &str = "larp-rtx (github.com/an-owner-name-that-is-far-too-long-for-its-row-at-either-size-of-window-now) v0.5.2";
/// A file name of sixty letters, in the list of thirty.
const LONG_FILE_NAME: &str = "larp-fork-of-the-persons-own-with-a-sixty-letter-name-v2.zip";

/// The one text of the walk that no window has room for: it ends in dots, and its tip says it.
const LONG_NAME: &str = "Alpine for older cards, with every speedup its maker ever found";

pub(crate) fn play() -> Vec<(&'static str, Screen)> {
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
    let forks = || {
        let mut screen = screens::found();
        screen.builds.cards = vec![
            BuildCard::official(Some("v1.3.1".into()), true),
            own_named(
                "larp-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "vodka-rdna",
                "git.example/one",
                Some("v1.4.2"),
                true,
            ),
            own_named(
                "larp-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                "vodka-rdna",
                "git.example/two",
                Some("v1.4.2"),
                true,
            ),
            maker("Alpine", "v5"),
        ];
        screen.builds.consents = vec![String::new(); 4];
        screen.builds.chosen = 1;
        screen
    };
    let own_card_state = forks();
    let mut own_sheet = forks();
    own_sheet.builds.sheet = true;
    let mut own_long = screens::found();
    own_long.builds.cards = vec![
        BuildCard::official(Some("v1.3.1".into()), true),
        own_named(
            "larp-cccccccccccccccccccccccccccccccc",
            "larp-rtx",
            LONG_OWN_OWNER,
            Some("v0.5.2"),
            true,
        ),
    ];
    own_long.builds.consents = vec![String::new(); 2];
    own_long.builds.chosen = 1;
    let dropped = |chosen: usize, stage: Stage| {
        let mut screen = Screen {
            page: Page::Main,
            stage,
            ..dropped_builds()
        };
        screen.builds.chosen = chosen;
        screen
    };
    let blocked = format!("Alpine is blocked: {}", long_sentence());
    let broken = format!("Fast: {}", long_sentence());
    let mut dropped_sheet = dropped(4, Stage::Ready);
    dropped_sheet.builds.sheet = true;
    vec![
        ("build-blocked", dropped(1, Stage::Blocked(blocked))),
        ("build-broken", dropped(2, Stage::Failed(broken))),
        ("build-discontinued", dropped(4, Stage::Ready)),
        ("dropped-sheet", dropped_sheet),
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
        ("own-card", own_card_state),
        ("own-sheet", own_sheet),
        ("own-long-owner", own_long),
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
        gray: false,
        reason: String::new(),
        sentence: String::new(),
    }
}

pub(crate) fn settings() -> Vec<(&'static str, Screen)> {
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

pub(crate) fn proton() -> Vec<(&'static str, Screen)> {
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

pub(crate) fn storage() -> Vec<(&'static str, Screen)> {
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
    let mut own_long = with(screens::storage_filled());
    own_long.storage.parts[0].builds = vec![
        StorageBuild {
            name: "larp-rtx (github.com/cixxwastaken) v0.5.2".into(),
            bytes: 27 << 20,
        },
        StorageBuild {
            name: LONG_STORAGE_ROW.into(),
            bytes: 10 << 20,
        },
    ];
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
        ("own-long-owner", own_long),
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

pub(crate) fn updates() -> Vec<(&'static str, Screen)> {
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
    broken.more.updates.new_launcher = Some(NewLauncher {
        news: "Update not installed.".into(),
        ..newer(
            Some("one.example is unreachable. Check your network."),
            true,
            LauncherAction::Get(screens::launcher_offer()),
        )
    });
    let mut own = offers.clone();
    own.builds.cards = vec![
        BuildCard::official(Some("v1.3.0".into()), true),
        BuildCard {
            offer: Some(BuildOffer {
                version: "v0.5.3".into(),
                size: 96 << 20,
                repair: false,
                changed: false,
            }),
            ask_first: true,
            ..own_named(
                "larp-0123456789abcdef0123456789abcdef",
                "larp-rtx",
                "github.com/cixxwastaken",
                Some("v0.5.2"),
                true,
            )
        },
        BuildCard {
            offer: Some(BuildOffer {
                version: "v2".into(),
                size: 90 << 20,
                repair: false,
                changed: false,
            }),
            ..own_named(
                "larp-fedcba9876543210fedcba9876543210",
                LONG_OWN_NAME,
                "git.example/owner",
                Some("v1"),
                true,
            )
        },
    ];
    own.builds.consents = vec![String::new(); 3];
    own.more.updates.current_builds = vec![];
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
        ("own-builds", own),
    ]
}

pub(crate) fn sources() -> Vec<(&'static str, Screen)> {
    let mut added = screens::settings(Section::Sources);
    let sources = &mut added.more.sources;
    sources.changed = true;
    sources.rows[1].added = vec![
        "https://mirror.example/a-folder-with-a-long-name/of-many-files/GE-Proton11-19-x86_64.tar.gz"
            .into(),
        "https://mirror.example/proton.tar.gz".into(),
    ];
    let mut locked = screens::settings(Section::Sources);
    locked.more.sources.locked =
        Some("SixStar is open in another window. Close that one first.".into());
    vec![("added", added), ("locked", locked)]
}

pub(crate) fn logs() -> Vec<(&'static str, Screen)> {
    let now = SystemTime::now();
    vec![
        ("many", screens::logs_games(now, 12)),
        ("none", screens::logs_none()),
        ("report", screens::logs_report(now)),
        ("no-log", screens::logs_no_log(now)),
        ("compare", screens::compare_screen(now, 4, 4, false)),
    ]
}

pub(crate) fn places() -> Vec<(&'static str, Screen)> {
    let mut all = builds();
    all.extend(mods());
    all.extend(saves());
    all
}

/// The Saves page with the shared saves in use, two backups, a build's own set and a named one.
fn saves_page() -> Screen {
    let backup = |id: &str, (date, ago): (&str, &str), detail: &str, set: &str| BackupRow {
        id: id.into(),
        date: date.into(),
        ago: ago.into(),
        bytes: 13_500_000,
        detail: detail.into(),
        set: set.into(),
        work: String::new(),
        problem: String::new(),
        done: String::new(),
    };
    let set = |key: &str, title: &str, second: &str| SetCard {
        key: key.into(),
        receipt: key.into(),
        title: title.into(),
        second: second.into(),
        progress: true,
        copy: true,
        export: true,
        ..SetCard::default()
    };
    let mut screen = screens::found();
    screen.page = Page::Saves;
    screen.saves = SavesPage {
        request: 37,
        state: SaveState::Ready,
        build: "Alpine".into(),
        progress: true,
        rows: vec![
            backup(
                "later",
                ("2024-02-29 12:34:56 UTC", "3 hours ago"),
                "After playing Alpine v5",
                "Shared saves",
            ),
            backup(
                "earlier",
                ("2024-02-28 11:23:45 UTC", "1 day ago"),
                "Before Alpine v4",
                "Alpine saves",
            ),
        ],
        sets: vec![
            SetCard {
                in_play: true,
                ..set("shared", "Shared saves", "12.8 MB")
            },
            SetCard {
                delete: true,
                ..set("own:alpine:o1", "Alpine saves", "12.3 MB")
            },
            SetCard {
                rename: true,
                delete: true,
                use_right: true,
                ..set(
                    "named:1",
                    "Before the harbour",
                    "3.0 MB  /  Copied from Shared saves, 2 days ago",
                )
            },
        ],
        ..SavesPage::default()
    };
    screen
}

fn saves() -> Vec<(&'static str, Screen)> {
    let mut empty = screens::found();
    empty.page = Page::Saves;
    empty.saves.state = SaveState::Ready;
    empty.saves.sets = vec![SetCard {
        key: "shared".into(),
        receipt: "shared".into(),
        title: "Shared saves".into(),
        second: "No saves yet".into(),
        in_play: true,
        copy: true,
        export: true,
        ..SetCard::default()
    }];
    let mut renaming = saves_page();
    renaming.saves.sets[2].naming = 2;
    renaming.saves.sets[2].rename_problem = "That name is taken. Pick another.".into();
    let mut copying = saves_page();
    copying.saves.state = SaveState::Working;
    copying.saves.sets[2].work = "Copying…".into();
    let mut playing = saves_page();
    playing.saves.state = SaveState::Playing;
    let mut missing = saves_page();
    missing.saves.state = SaveState::Missing;
    missing.saves.private = true;
    missing.saves.sets.truncate(1);
    missing.saves.sets[0].in_play = false;
    let mut failed = saves_page();
    failed.saves.state = SaveState::Failed;
    let mut answered = saves_page();
    answered.saves.notice = Some("Saves backed up.".into());
    answered.saves.rows[0].done = "Exported to ~/sixstar-saves-Shared saves-2024-02-29.zip.".into();
    answered.saves.sets[1].problem =
        "Couldn't remove the save files. Close any program using them or check the folder \
         permissions, then try again."
            .into();
    answered.saves.set_problem = "This save set belongs to another game.".into();
    let mut typing = saves_page();
    typing.saves.typing = Some(Box::new(PathTyping {
        export: false,
        why: "The file chooser needs xdg-desktop-portal. Until it's installed, type the path."
            .into(),
    }));
    let mut long_build = saves_page();
    long_build.saves.build = LONG_NAME.into();
    vec![
        ("saves", saves_page()),
        ("saves-empty", empty),
        ("saves-renaming", renaming),
        ("saves-copying", copying),
        ("saves-playing", playing),
        ("saves-missing", missing),
        ("saves-failed", failed),
        ("saves-answered", answered),
        ("saves-typing", typing),
        ("saves-long-build", long_build),
    ]
}

fn offer(version: &str) -> BuildOffer {
    BuildOffer {
        version: version.into(),
        size: 96 << 20,
        repair: false,
        changed: false,
    }
}

/// The Builds page with larp's own release, one build with an update, one as it is and one that is
/// not on the computer.
fn build_page() -> Screen {
    let mut screen = screens::found();
    screen.page = Page::Builds;
    screen.builds.cards = vec![
        BuildCard::official(Some("v1.3.1".into()), true),
        BuildCard {
            offer: Some(offer("v6")),
            ..maker("Alpine", "v5")
        },
        maker("Fast", "v1.2"),
        BuildCard {
            version: None,
            installed: false,
            offer: Some(offer("v2")),
            ..maker("Wide", "v2")
        },
    ];
    screen.builds.consents = vec![String::new(); 4];
    screen
}

/// A sentence of the list of 300 characters, the longest it may hold.
fn long_sentence() -> String {
    let words = "Its last release sends the names of your files to a server of its maker's. ";
    let mut sentence: String = words.chars().cycle().take(299).collect();
    sentence.push('.');
    sentence
}

/// The Builds page with every build dropped by the list: one blocked and chosen, one broken, one
/// discontinued and one whose newest release is blocked before it was ever installed.
fn dropped_builds() -> Screen {
    let mut screen = build_page();
    let blocked = format!("Blocked: {}", long_sentence());
    screen.builds.cards[1] = BuildCard {
        gray: true,
        problem: Some(blocked.clone()),
        ..maker("Alpine", "v5")
    };
    screen.builds.cards[2].reason = long_sentence();
    screen.builds.cards[3] = BuildCard {
        version: None,
        installed: false,
        gray: true,
        problem: Some(blocked),
        ..maker("Wide", "v2")
    };
    screen.builds.cards.push(BuildCard {
        line: String::new(),
        reason: "SixStar no longer offers this build. It gets no more updates here.".into(),
        ..maker("Quick", "v3")
    });
    screen.builds.consents.push(String::new());
    screen.builds.chosen = 1;
    screen
}

fn own_entry(confirmed: bool) -> OwnCard {
    OwnCard {
        confirmed,
        remove_title: "Remove larp (forge.example/maker)?".into(),
        remove_text: "Its files and its card go. Your saves stay.".into(),
        ..OwnCard::default()
    }
}

/// An own build's card on the Builds page, after the official larp.
fn own_card(name: &str, version: Option<&str>, installed: bool) -> BuildCard {
    BuildCard {
        id: BuildRef::Id("larp-0123456789abcdef0123456789abcdef".into()),
        name: name.into(),
        line: "forge.example/maker".into(),
        source: BuildSource::Own,
        version: version.map(str::to_owned),
        installed,
        offer: None,
        ask_first: false,
        work: None,
        problem: None,
        gray: false,
        reason: String::new(),
        sentence: String::new(),
    }
}

/// An own build's card with its own id and owner line.
fn own_named(
    id: &str,
    name: &str,
    line: &str,
    version: Option<&str>,
    installed: bool,
) -> BuildCard {
    BuildCard {
        id: BuildRef::Id(id.into()),
        name: name.into(),
        line: line.into(),
        source: BuildSource::Own,
        version: version.map(str::to_owned),
        installed,
        offer: None,
        ask_first: false,
        work: None,
        problem: None,
        gray: false,
        reason: String::new(),
        sentence: String::new(),
    }
}

fn own_screen(card: BuildCard, own: OwnCard) -> Screen {
    let mut screen = screens::found();
    screen.page = Page::Builds;
    screen.builds.cards.push(card);
    screen.builds.consents.push("own-consent".into());
    screen.builds.own.insert(1, own);
    screen
}

/// The ADD BUILD box in the state `label` describes.
fn add_box(link: &str, refused: &str) -> Screen {
    let mut screen = screens::found();
    screen.page = Page::Builds;
    screen.builds.add = AddBuild {
        open: true,
        link: link.into(),
        refused: refused.into(),
        question: None,
    };
    screen
}

/// The question before an own build is added, with a sandbox or without one.
fn add_question(inside_sandbox: bool) -> Screen {
    let warning = if inside_sandbox {
        "forge.example/maker/larp isn't on SixStar's list, and nobody checked its files. They run \
         inside the sandbox."
    } else {
        "forge.example/maker/larp isn't on SixStar's list, and nobody checked its files. No \
         sandbox holds it: it can read and change all your files."
    };
    let mut screen = add_box("https://forge.example/maker/larp", "");
    screen.builds.add.question = Some(BuildQuestion {
        repository: "https://forge.example/maker/larp".into(),
        title: "Add larp?".into(),
        text: warning.into(),
    });
    screen
}

fn builds() -> Vec<(&'static str, Screen)> {
    let mut chosen = build_page();
    chosen.builds.chosen = 1;
    let mut looking = build_page();
    looking.builds.checking = true;
    for card in &mut looking.builds.cards[1..] {
        card.work = Some(BuildWork::LookingUp);
    }
    let mut installing = build_page();
    installing.builds.cards[3].work = Some(BuildWork::Installing(Progress::Active {
        done: 41,
        total: 100,
    }));
    let mut removing = build_page();
    removing.builds.cards[2].work = Some(BuildWork::Removing);
    let mut playing = build_page();
    playing.builds.unavailable = Some("Builds can't change while the game is running.".into());
    let mut hidden = build_page();
    hidden.builds.unavailable = Some("A build is being installed or removed.".into());
    hidden.builds.busy = true;
    hidden.builds.hidden_work = Some(BuildWork::Starting);
    let mut faults = build_page();
    faults.builds.cards[1].offer = Some(BuildOffer {
        repair: true,
        ..offer("v5")
    });
    faults.builds.cards[2].offer = Some(BuildOffer {
        changed: true,
        ..offer("v1.2")
    });
    faults.builds.cards[3].problem =
        Some("releases.example is unreachable. Check your network.".into());
    faults.builds.cards.push(BuildCard {
        source: BuildSource::Unlisted,
        line: String::new(),
        version: None,
        installed: false,
        problem: Some("This build is no longer offered. Pick another one.".into()),
        ..maker("Old", "")
    });
    faults.builds.consents.push(String::new());
    faults.builds.chosen = 4;
    let mut long = build_page();
    long.builds.cards[1].name = LONG_NAME.into();
    long.builds.cards[1].version = Some("v0.1.3-nightly.20261103".into());
    long.builds.cards[1].offer = Some(offer("v0.1.4-nightly.20261224"));
    let mut alone = screens::found();
    alone.page = Page::Builds;
    alone.builds.cards = vec![BuildCard::official(Some("v1.3.1".into()), true)];
    let long_own = own_screen(
        BuildCard {
            offer: Some(offer("v1")),
            ..own_card(LONG_OWN_NAME, None, false)
        },
        own_entry(true),
    );
    let two_files = own_screen(
        own_card("larp", None, false),
        OwnCard {
            file_choice: Some(FileChoice {
                title: "Which file?".into(),
                rows: vec![
                    FileRow {
                        name: "larp-1.3.1-win64.zip".into(),
                        size: 96 << 20,
                    },
                    FileRow {
                        name: "larp-1.3.1-win64-full.zip".into(),
                        size: 134 << 20,
                    },
                ],
            }),
            ..own_entry(true)
        },
    );
    let thirty_files = own_screen(
        own_card("larp", None, false),
        OwnCard {
            file_choice: Some(FileChoice {
                title: "Which file?".into(),
                rows: (0..30)
                    .map(|number| FileRow {
                        name: if number == 7 {
                            LONG_FILE_NAME.into()
                        } else {
                            format!("larp-1.3.1-part-{number:02}.zip")
                        },
                        size: (40 + number) << 20,
                    })
                    .collect(),
            }),
            ..own_entry(true)
        },
    );
    let two_programs = own_screen(
        own_card("larp", None, false),
        OwnCard {
            program_choice: Some(vec!["bin/larp.exe".into(), "tools/larp-helper.exe".into()]),
            ..own_entry(true)
        },
    );
    let update = own_screen(
        BuildCard {
            offer: Some(offer("v2")),
            ..own_card("larp", Some("v1"), true)
        },
        OwnCard {
            other_file: true,
            ..own_entry(true)
        },
    );
    let mut unconfirmed = own_screen(
        BuildCard {
            ask_first: true,
            ..own_card("larp", Some("v1"), true)
        },
        own_entry(false),
    );
    unconfirmed.builds.chosen = 1;
    let long_owner = own_screen(
        BuildCard {
            line: LONG_OWN_OWNER.into(),
            ..own_card("larp", Some("v0.5.2"), true)
        },
        own_entry(true),
    );
    vec![
        ("builds", build_page()),
        ("builds-dropped", dropped_builds()),
        ("builds-chosen", chosen),
        ("builds-looking", looking),
        ("builds-installing", installing),
        ("builds-removing", removing),
        ("builds-playing", playing),
        ("builds-hidden-work", hidden),
        ("builds-faults", faults),
        ("builds-long", long),
        ("builds-alone", alone),
        ("builds-own-long-name", long_own),
        ("builds-own-file-2", two_files),
        ("builds-own-file-30", thirty_files),
        ("builds-own-program-2", two_programs),
        ("builds-own-update", update),
        ("builds-own-add-empty", add_box("", "")),
        (
            "builds-own-add-typed",
            add_box("https://forge.example/maker/larp", ""),
        ),
        (
            "builds-own-add-refused",
            add_box(
                "https://localhost/a/b",
                "That isn't a repository link. Use one like https://host/owner/name.",
            ),
        ),
        (
            "builds-own-add-blocked",
            add_box(
                "https://forge.example/maker/larp",
                &format!("Blocked: {}", long_sentence()),
            ),
        ),
        ("builds-own-unconfirmed-chosen", unconfirmed),
        ("builds-own-long-owner", long_owner),
    ]
}

pub(crate) fn mod_page() -> Screen {
    let mut screen = screens::found();
    screen.page = Page::Mods;
    screen.mods.cards = vec![
        ModCard {
            key: "listed:1".into(),
            id: "night-lights".into(),
            name: "Night lights".into(),
            line: "Adds a softer glow to street lights.".into(),
            source: "Curated".into(),
            credits: "MIT  /  Light kit".into(),
            maker: "Light kit".into(),
            group: "Lights".into(),
            tested: true,
            enabled: Some(true),
            ..ModCard::default()
        },
        ModCard {
            key: "local:1".into(),
            id: "shade".into(),
            name: "shade.dll".into(),
            source: "Local".into(),
            enabled: Some(false),
            ..ModCard::default()
        },
        ModCard {
            key: "listed:2".into(),
            id: "clear-water".into(),
            name: "Clear water".into(),
            line: "Removes the foam from slow rivers.".into(),
            source: "Curated".into(),
            credits: "MIT  /  Water kit".into(),
            maker: "Water kit".into(),
            group: "Water".into(),
            tested: true,
            ..ModCard::default()
        },
    ];
    screen
}

fn mods() -> Vec<(&'static str, Screen)> {
    let mut empty = screens::found();
    empty.page = Page::Mods;
    let mut busy = mod_page();
    busy.mods.cards[2].work = Some("Downloading: 41%".into());
    busy.mods.cards[2].progress = Some(41);
    busy.mods.cards[2].cancel = true;
    let mut switching = mod_page();
    switching.mods.cards[1].work = Some("Turning on…".into());
    let mut playing = mod_page();
    playing.mods.status =
        Some("Mods can't change while the game is running or getting ready.".into());
    let mut faults = mod_page();
    faults.mods.problem = Some("Choose a .dll or .asi file, not a folder.".into());
    faults.mods.cards[1].problem = Some(
        "Night lights (curated) already uses plugins/lights.dll. Turn off the conflicting mod \
         first."
            .into(),
    );
    faults.mods.cards[2].source = "Previously listed".into();
    faults.mods.cards[2].enabled = Some(true);
    // The list names neither of these two any more, so nobody knows their makers.
    let mut dropped = mod_page();
    dropped.mods.cards[1] = ModCard {
        key: "listed:3".into(),
        id: "shade".into(),
        name: "Shade".into(),
        source: "Previously listed".into(),
        enabled: Some(false),
        blocked: true,
        problem: Some(format!("Blocked: {}", long_sentence())),
        ..ModCard::default()
    };
    dropped.mods.cards[2] = ModCard {
        key: "listed:4".into(),
        id: "clear-water".into(),
        name: "Clear water".into(),
        source: "Previously listed".into(),
        enabled: Some(true),
        line: long_sentence(),
        ..ModCard::default()
    };
    vec![
        ("mods-dropped", dropped),
        ("mods", mod_page()),
        ("mods-empty", empty),
        ("mods-downloading", busy),
        ("mods-switching", switching),
        ("mods-playing", playing),
        ("mods-faults", faults),
    ]
}

/// Each question with the screen it stands over and the controls that ask it, in the order they
/// are pressed; Escape answers it.
pub(crate) fn questions() -> Vec<(&'static str, Screen, &'static [&'static str])> {
    let mut asked = build_page();
    for card in &mut asked.builds.cards {
        card.ask_first = true;
    }
    let mut broken = dropped_builds();
    broken.page = Page::Main;
    broken.builds.chosen = 2;
    broken.builds.broken_asked = 1;
    let mut changed = screens::found();
    *changed.changes = ChangesQuestion {
        showing: true,
        rows: [
            ("Frame-rate cap", "60", "75"),
            ("Window mode", "borderless", "exclusive fullscreen"),
            ("Shadow quality", "medium", "very high"),
        ]
        .map(|(label, sixstar, game)| ChangedOption {
            label: label.into(),
            sixstar: sixstar.into(),
            game: game.into(),
        })
        .into(),
        ..ChangesQuestion::default()
    };
    let mut refused = changed.clone();
    refused.changes.problem = Some("Couldn't save your answer.".into());
    let mut deleting = saves_page();
    deleting.saves.question = Some(Box::new(SaveQuestion {
        text: "Delete Before the harbour? It holds 3.0 MB and was copied from Shared saves, 2 \
               days ago. This can't be undone."
            .into(),
        risky_text: "DELETE".into(),
        risky_name: "Delete".into(),
        card: "named:1".into(),
    }));
    let mut using = saves_page();
    using.saves.question = Some(Box::new(SaveQuestion {
        text: "Use Before the harbour for Shared saves? Shared saves are backed up first, then \
               replaced."
            .into(),
        risky_text: "USE".into(),
        risky_name: "Use".into(),
        card: "named:1".into(),
    }));
    let safety = || screens::settings(Section::Safety);
    let mut empty = screens::found();
    empty.page = Page::Mods;
    vec![
        ("install-build", asked.clone(), &["Install Wide"]),
        ("remove-build", asked, &["Remove Fast"]),
        ("play-broken", broken, &[]),
        ("add-build-sandbox", add_question(true), &[]),
        ("add-build-no-sandbox", add_question(false), &[]),
        ("sandbox-off", safety(), &["Sandbox"]),
        ("lists-off", safety(), &["Unlisted settings"]),
        (
            "windows-folder",
            screens::settings(Section::Proton),
            &["Reset Windows folder"],
        ),
        ("remove-mod", mod_page(), &["Remove shade.dll, Local"]),
        ("mod-kinds", mod_page(), &["Add mod"]),
        ("mod-kinds-empty", empty, &["Add a .dll, .asi or folder"]),
        (
            "restore",
            saves_page(),
            &["Restore Shared saves from 2024-02-29 12:34:56 UTC"],
        ),
        ("delete-set", deleting, &[]),
        ("use-set", using, &[]),
        ("changed-in-game", changed, &[]),
        ("changed-refused", refused, &[]),
    ]
}

/// The question about a mod just chosen, which only the window's own request can open.
pub(crate) fn ask_about_a_mod(opened: &Opened) {
    opened.display(&mod_page());
    opened.events();
    opened.invoke("Add mod");
    opened.settle();
    opened.invoke("Choose a mod folder");
    opened.settle();
    let events = opened.events();
    let [Event::Mod(ModAction::ChooseFolder(request))] = events.as_slice() else {
        panic!("one folder request: {events:?}");
    };
    let mut warned = mod_page();
    warned.mods.warning = Some(ModWarning {
        request: *request,
        name: "Softer rain".into(),
        count: 3,
    });
    opened.display(&warned);
}

#[test]
fn every_question_is_tidy() {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("tour");
    fs::create_dir_all(&folder).expect("create the picture directory");
    let opened = Opened::new(&screens::found(), WINDOWS[0]);
    let mut untidy = Vec::new();
    for (width, height) in WINDOWS {
        opened.headless.resize(width, height);
        let mut look = |name: &str| {
            opened.settle();
            let what = format!("question-{name}-{width}x{height}");
            opened
                .headless
                .picture(width, height)
                .write(&folder.join(format!("{what}.ppm")));
            untidy.extend(opened.untidy(&what));
            opened.headless.press(Key::Escape);
            opened.settle();
        };
        for (name, screen, presses) in questions() {
            opened.display(&screen);
            for press in presses {
                opened.invoke(press);
                opened.settle();
            }
            look(name);
        }
        opened.display(&screens::found());
        ask_about_a_mod(&opened);
        look("add-mod");
    }
    assert!(untidy.is_empty(), "{}", untidy.join("\n"));
}

/// The Graphics tab at its end, where two settings of larp's stand that the person added.
pub(crate) fn own_settings() -> Screen {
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
    let opened = Opened::new(&screens::found(), WINDOWS[0]);
    let mut untidy = Vec::new();
    let mut asks = 0;
    for (width, height) in WINDOWS {
        for (name, mut screen, opens) in [
            ("naming", naming.clone(), None),
            ("own", own_settings(), None),
            ("adding", own_settings(), Some("Add setting")),
        ] {
            // Another page in between closes what the last state left open.
            opened.display(&screens::found());
            opened.headless.resize(width, height);
            asks += 1;
            screen.more.graphics.reveal_serial = asks;
            opened.display(&screen);
            if let Some(button) = opens {
                opened.invoke(button);
                opened.settle();
            }
            let what = format!("graphics-{name}-{width}x{height}");
            opened
                .headless
                .picture(width, height)
                .write(&folder.join(format!("{what}.ppm")));
            untidy.extend(untidy_beside_groups(&opened, &screen, &what));
        }
    }
    assert!(untidy.is_empty(), "{}", untidy.join("\n"));
}

/// What is untidy, without the names of the settings' groups that lie beyond the end of their row:
/// its box cuts them off, and an arrow leads there.
fn untidy_beside_groups(opened: &Opened, screen: &Screen, what: &str) -> Vec<String> {
    let rows = &screen.more.graphics.rows;
    let mut faults = opened.untidy(what);
    faults.retain(|fault| {
        !rows.iter().any(|row| {
            !row.group.is_empty()
                && fault.starts_with(&format!("{what}: outside the window: {} at ", row.group))
        })
    });
    faults
}

/// The sample calls its safety changed whatever its switches say, which the program never does.
pub(crate) fn honest(screen: &Screen) -> Screen {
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

fn after<const N: usize>(opened: &Opened, screen: &Screen, presses: [&str; N]) -> Vec<Event> {
    opened.display(&screens::found());
    opened.display(&honest(screen));
    opened.events();
    for control in presses {
        opened.invoke(control);
        opened.settle();
    }
    opened.events()
}

/// Each control of the four tabs asks the launcher for its own act and for the thing it stands
/// beside, and what cannot be undone asks the person first.
#[test]
fn every_control_of_the_settings_tabs_does_its_own_act() {
    let opened = Opened::new(&screens::found(), WINDOWS[0]);

    let mut offers = updates()
        .into_iter()
        .find_map(|(name, screen)| (name == "offers").then_some(screen))
        .expect("the offers");
    offers.builds.consents = vec!["official".into(), "of-alpine".into(), "of-fast".into()];
    for (presses, events) in [
        (
            ["Update larp to v1.4.0"],
            vec![Event::TakeOffer(Offered::Larp, "v1.4.0".into())],
        ),
        (
            ["Update Proton to GE-Proton11-20"],
            vec![Event::TakeOffer(Offered::Proton, "GE-Proton11-20".into())],
        ),
        (
            ["Update SixStar to 0.2.0"],
            vec![Event::GetLauncher(screens::launcher_offer())],
        ),
        // SixStar does not check it, so that is asked first.
        (["Update Alpine"], Vec::new()),
        (
            ["Check for updates"],
            vec![Event::CheckUpdates, Event::CheckBuilds],
        ),
    ] {
        assert_eq!(after(&opened, &offers, presses), events, "{presses:?}");
        opened.headless.press(Key::Escape);
    }
    assert_eq!(
        after(&opened, &offers, ["Repair Fast", "Install"]),
        [Event::InstallBuild(
            BuildRef::Id("fast".into()),
            "of-fast".into(),
            true
        )]
    );

    let proton = proton().swap_remove(0).1;
    for (presses, events) in [
        (["Open winecfg"], vec![Event::OpenWinecfg]),
        (["Remove WINEPREFIX"], vec![Event::RemoveVariable(2)]),
        (
            ["Borderless"],
            vec![Event::ProtonSwitch(ProtonSwitch::NoFrame, true)],
        ),
        (["Reset Windows folder"], Vec::new()),
    ] {
        assert_eq!(after(&opened, &proton, presses), events, "{presses:?}");
        opened.headless.press(Key::Escape);
    }
    // Without the variables over them, which would push them out of view.
    let safety = screens::settings(Section::Safety);
    for control in ["Sandbox", "Unlisted settings"] {
        assert_eq!(after(&opened, &safety, [control]), [], "{control}");
        opened.headless.press(Key::Escape);
    }

    let storage = storage().swap_remove(0).1;
    for (presses, events) in [
        (
            ["Writable: /mnt/music"],
            vec![Event::ExtraWritable(1, true)],
        ),
        (["Remove /mnt/music"], vec![Event::RemoveExtraFolder(1)]),
        (["Add folder"], vec![Event::AddExtraFolder]),
        (["Change data folder"], vec![Event::ChooseDataFolder]),
        (
            ["Open Shader cache"],
            vec![Event::OpenStorage(StorageKind::ShaderCache)],
        ),
        (["Clear Logs"], Vec::new()),
    ] {
        assert_eq!(after(&opened, &storage, presses), events, "{presses:?}");
        opened.headless.press(Key::Escape);
    }
    assert_eq!(
        after(&opened, &storage, ["Clear Logs", "Clear logs"]),
        [Event::ClearStorage(StorageClear::Logs)]
    );

    let added = sources().swap_remove(0).1;
    let presses = ["Remove https://mirror.example/proton.tar.gz from Proton"];
    assert_eq!(
        after(&opened, &added, presses),
        [Event::RemoveSourceAddress(
            SourcePart::Proton,
            "https://mirror.example/proton.tar.gz".into(),
        )],
        "{presses:?}"
    );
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
            untidy.extend(
                untidy_beside_groups(&opened, screen, &what)
                    .into_iter()
                    .filter(|fault| {
                        !(fault.contains(": cut: ")
                            && (fault.contains(LONG_NAME)
                                || fault.contains(LONG_OWN_NAME)
                                || fault.contains(LONG_OWN_OWNER)
                                || fault.contains(LONG_STORAGE_ROW)
                                || fault.contains("larp-rtx (github.com/cixxwastaken)")))
                    }),
            );
            for control in opened.controls() {
                // The smallest thing to press is a dot of the presets, 20 px wide and cut to 14
                // where there are many.
                if control.edges.right - control.edges.left < 14.0 {
                    untidy.push(format!("{what}: collapsed: {control:?}"));
                }
            }
        }
    }
    // An address too long for its row loses its middle, and its tip has it whole.
    untidy.retain(|fault| {
        part != "sources" || !fault.contains(": cut: ") || !fault.contains("\"https://")
    });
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
            let bar = named(&[
                "Getting ready",
                "Compiling shaders",
                "Starting",
                "Stop",
                "Stopping",
            ])
            .or_else(|| {
                nodes
                    .iter()
                    .find(|node| node.is_control() && node.name == "Play")
                    .map(|node| (node.edges.left, node.edges.right - node.edges.left))
            });
            // The bar as a button ends with its white, short of the column.
            let spans = |part: Option<(f32, f32)>, share: f32| {
                part.is_some_and(|(left, wide)| {
                    folder.is_some_and(|(first, _)| (left - first).abs() < 1.0)
                        && wide > share.mul_add(column, -1.0)
                        && wide < column + 1.0
                })
            };
            if !(spans(folder, 1.0) && spans(exe, 1.0) && spans(bar, 0.96)) {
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
    let opened = Opened::new(&changed, WINDOWS[0]);
    for (button, before) in [
        ("Reset to recommended", &changed),
        ("Save to this preset", &own),
    ] {
        opened.display(before);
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
    // The rail's rows are tabs too, and come before it.
    let on_chip = || {
        opened
            .focused_node()
            .is_some_and(|node| node.name == first && node.edges.left > 300.0)
    };
    for _ in 0..40 {
        if on_chip() {
            break;
        }
        opened.headless.press(Key::Tab);
    }
    assert!(on_chip(), "Tab never reaches {first}");
    let mut seen = vec![first.clone()];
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
