//! The Sources page and the own builds a settings file's old link becomes, driven through the
//! launcher's thread: the rows of addresses and hosts, the card and its line, Play choosing its
//! build by the same rule as the commands, and the locked page.

use std::fs;
use std::path::Path;

use sixstar::engine::builds::{self, FileRule};
use sixstar::engine::list::Build;
use sixstar::engine::state::{Settings, SourcePart};
use sixstar::ui::{BuildRef, BuildSource, Event, Page, SaveAction, SaveState, Section, Stage};

use crate::{FakeCheck, Home, Run};

const LINK: &str = "https://forge.invalid/maker/larp";
const UNREACHABLE: &str = "forge.invalid is unreachable. Check your network.";
const NOT_INSTALLED: &str = "larp (forge.invalid/maker) isn't installed. Install it on the \
                             Builds page, or pick another build.";
const RUNNING_ELSEWHERE: &str = "The game was started outside this window. Close the game first.";
const LINK_LABEL: &str = "larp (forge.invalid/maker)";

/// Puts the own build's larp on disk as a finished download leaves it.
fn place_linked_larp(data: &Path, build: &Build) {
    let source = builds::Source::of(build);
    let version = "v1.0.0";
    let folder = data.join("tools").join(format!("maker-{}", source.key()));
    let slot = folder.join(version);
    fs::create_dir_all(slot.join("files/bin")).expect("make the larp's folder");
    fs::write(slot.join("files/bin/larp.exe"), b"MZ").expect("write the larp's program");
    fs::write(
        slot.join("record.json"),
        serde_json::json!({
            "sha256": "0".repeat(64),
            "kind": "Zip",
            "entries": [],
        })
        .to_string(),
    )
    .expect("write the version's record");
    fs::write(
        folder.join(".installed.json"),
        serde_json::json!({
            "source": source,
            "version": version,
            "published": 1,
            "fraction": "",
            "alternate": false,
            "sha256": "0".repeat(64),
        })
        .to_string(),
    )
    .expect("write the installed record");
}

fn keep(home: &Home, settings: &Settings) {
    settings
        .save(&home.folders().config)
        .expect("save the settings");
}

/// Writes a 0.1.0 settings file holding `LINK`, its larp confirmed or not, and a listed build
/// chosen or not.
fn write_old_link(home: &Home, confirmed: bool, chosen: Option<&str>) {
    let build = builds::larp_build(LINK).expect("the link's build");
    let mut settings = Settings::default();
    settings.game_folder = Some(home.game_folder("my-game"));
    settings.game_exe = Some(home.exe("my-game/game.exe"));
    settings.daily_update_check = false;
    settings.build = chosen.map(str::to_owned);
    let mut value = serde_json::to_value(&settings).expect("the settings as JSON");
    value["sources"]["larp_repository"] = serde_json::json!(LINK);
    if confirmed {
        value["confirmed_larp"] = serde_json::to_value(builds::Source::of(&build)).expect("source");
    }
    fs::create_dir_all(home.folders().config).expect("the config folder");
    fs::write(
        home.folders().config.join("settings.json"),
        value.to_string(),
    )
    .expect("write the old link settings");
}

/// The own entry as the settings hold it after the window's first start from an old link.
fn own_entry(home: &Home) -> (Settings, builds::OwnBuild) {
    let saved = home.settings();
    let entry = saved
        .own_builds
        .find_repository(LINK)
        .cloned()
        .expect("the old link became an own build");
    (saved, entry)
}

#[test]
fn the_old_link_becomes_an_own_build_its_card_stands_and_the_link_row_is_gone() {
    let home = Home::new("source-link");
    write_old_link(&home, true, None);
    let mut run = Run::start(&home, &FakeCheck::default());
    let shown = run.until("the check answered", |screen| {
        screen.stage != Stage::Checking
    });
    assert_eq!(shown.page, Page::Main);
    // The official card is the official larp's again, and the own build has its own card.
    assert_eq!(shown.builds.cards[0].source, BuildSource::Official);
    assert_eq!(shown.builds.cards[0].name, "");
    let index = shown
        .builds
        .cards
        .iter()
        .position(|card| card.source == BuildSource::Own)
        .expect("the own card");
    let card = &shown.builds.cards[index];
    assert_eq!(card.name, "larp");
    assert_eq!(card.line, "forge.invalid/maker");
    assert!(!card.ask_first, "the old yes carries over on Linux");
    assert!(!card.installed);
    assert_eq!(
        shown.builds.chosen, index,
        "the old link was the played build"
    );
    // Its maker cannot be reached: the reason stands under its card.
    let failed = run.until("the unreachable reason", |screen| {
        screen.builds.cards.iter().any(|card| {
            card.source == BuildSource::Own && card.problem.as_deref() == Some(UNREACHABLE)
        })
    });
    assert!(failed.builds.cards.iter().any(
        |card| card.source == BuildSource::Own && card.problem.as_deref() == Some(UNREACHABLE)
    ));
    let (saved, entry) = own_entry(&home);
    assert!(entry.confirmed);
    assert_eq!(entry.file_rule, Some(FileRule::Larp));
    assert_eq!(entry.program.as_deref(), Some("bin/larp.exe"));
    assert_eq!(saved.build.as_deref(), Some(entry.id().as_str()));
    // The window's next save writes the entry and leaves the old fields out.
    run.handle(Event::StartMaximized(true));
    run.until("the setting saved", |screen| {
        screen.more.window.start_maximized
    });
    let written: serde_json::Value = serde_json::from_slice(
        &fs::read(home.folders().config.join("settings.json")).expect("the settings file"),
    )
    .expect("the settings JSON");
    assert!(written.get("confirmed_larp").is_none(), "{written}");
    assert!(
        written["sources"].get("larp_repository").is_none(),
        "{written}"
    );
    assert_eq!(written["own_builds"][0]["repository"], LINK);

    // An address and a host added to the page are saved and come back.
    run.handle(Event::AddSourceAddress(
        SourcePart::Proton,
        "https://mirror.example/extra.tar.gz".to_owned(),
    ));
    let added = run.until("the address added", |screen| {
        screen.more.sources.rows.iter().any(|row| {
            row.added
                .iter()
                .any(|address| address == "https://mirror.example/extra.tar.gz")
        })
    });
    assert!(added.more.sources.changed);
    assert_eq!(
        home.settings().sources.addresses(SourcePart::Proton),
        ["https://mirror.example/extra.tar.gz"]
    );
    run.handle(Event::AddSourceHost(
        "https://hosts.example/list/".to_owned(),
    ));
    run.until("the host added", |screen| {
        screen.more.sources.rows.iter().any(|row| {
            row.added
                .iter()
                .any(|host| host == "https://hosts.example/list/")
        })
    });
    assert_eq!(
        home.settings().sources.hosts(),
        ["https://hosts.example/list/"]
    );
    run.handle(Event::RemoveSourceAddress(
        SourcePart::Proton,
        "https://mirror.example/extra.tar.gz".to_owned(),
    ));
    run.until("the address removed", |screen| {
        screen
            .more
            .sources
            .rows
            .iter()
            .all(|row| row.kind != sixstar::ui::SourceKind::Proton || row.added.is_empty())
    });
    run.handle(Event::RemoveSourceHost(
        "https://hosts.example/list/".to_owned(),
    ));
    run.until("the host removed", |screen| {
        screen
            .more
            .sources
            .rows
            .iter()
            .all(|row| row.added.is_empty())
    });
    assert_eq!(
        home.settings().sources.addresses(SourcePart::Proton).len(),
        0
    );
    assert_eq!(home.settings().sources.hosts().len(), 0);

    // Back to recommended clears the addresses and hosts and leaves the own build alone.
    run.handle(Event::Recommended(Section::Sources));
    let cleared = run.until("the recommended sources", |screen| {
        !screen.more.sources.changed
    });
    assert!(
        cleared
            .builds
            .cards
            .iter()
            .any(|card| card.source == BuildSource::Own),
        "the own build stays"
    );
    let saved = home.settings();
    assert!(saved.sources.is_recommended());
    assert!(saved.own_builds.find_repository(LINK).is_some());
}

/// F8: the rows show the usable addresses alone, and REMOVE removes the address it names from
/// the stored list, never one that lies before it there.
#[test]
fn removing_an_address_removes_that_address_not_the_one_hidden_before_it() {
    let home = Home::new("source-remove-address");
    let settings = crate::play::picked(&home);
    keep(&home, &settings);
    let path = home.folders().config.join("settings.json");
    let mut stored: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).expect("read the settings")).expect("the JSON");
    stored["sources"] = serde_json::json!({
        "proton": [
            "http://bad.example/first.tar.gz",
            "https://good.example/one.tar.gz",
            "https://good.example/two.tar.gz"
        ],
        "hosts": [
            "https://bad.example/list",
            "https://good.example/list/",
            "https://other.example/list/"
        ]
    });
    fs::write(&path, stored.to_string()).expect("write the stored sources");
    let mut run = Run::start(&home, &FakeCheck::default());
    let shown = run.until("the check answered", |screen| {
        screen.stage != Stage::Checking
    });
    let row = |screen: &sixstar::ui::Screen, kind| {
        screen
            .more
            .sources
            .rows
            .iter()
            .find(|row| row.kind == kind)
            .map(|row| row.added.clone())
            .expect("the row")
    };
    assert_eq!(
        row(&shown, sixstar::ui::SourceKind::Proton),
        [
            "https://good.example/one.tar.gz",
            "https://good.example/two.tar.gz"
        ]
    );
    assert_eq!(
        row(&shown, sixstar::ui::SourceKind::Hosts),
        ["https://good.example/list/", "https://other.example/list/"]
    );
    run.handle(Event::RemoveSourceAddress(
        SourcePart::Proton,
        "https://good.example/two.tar.gz".to_owned(),
    ));
    run.until("the address removed", |screen| {
        row(screen, sixstar::ui::SourceKind::Proton) == ["https://good.example/one.tar.gz"]
    });
    run.handle(Event::RemoveSourceHost(
        "https://other.example/list/".to_owned(),
    ));
    run.until("the host removed", |screen| {
        row(screen, sixstar::ui::SourceKind::Hosts) == ["https://good.example/list/"]
    });
    let saved = home.settings().sources;
    assert_eq!(
        saved.addresses(SourcePart::Proton),
        [
            "http://bad.example/first.tar.gz",
            "https://good.example/one.tar.gz"
        ]
    );
    assert_eq!(
        saved.hosts(),
        ["https://bad.example/list", "https://good.example/list/"]
    );
}

#[test]
fn window_play_with_the_migrated_link_refuses_until_its_larp_is_installed() {
    let home = Home::new("source-play");
    write_old_link(&home, true, None);
    let mut run = Run::start(&home, &FakeCheck::default());
    // The window's Play asks the same rule as the commands: the own build is not installed, so
    // it refuses instead of starting the official one.
    run.handle(Event::Play);
    let refused = run.until("Play refused for the own build", |screen| {
        screen.stage == Stage::Failed(NOT_INSTALLED.to_owned())
    });
    assert_eq!(
        refused.builds.cards[refused.builds.chosen].source,
        BuildSource::Own
    );

    // Choosing the official larp makes Play start it again, and the own card stays.
    run.handle(Event::ChooseBuild(BuildRef::Official));
    let official = run.until("the official larp chosen", |screen| {
        screen.builds.chosen == 0 && screen.stage == Stage::Ready
    });
    assert_eq!(official.builds.cards[0].source, BuildSource::Official);
    assert!(
        official
            .builds
            .cards
            .iter()
            .any(|card| card.source == BuildSource::Own)
    );
    assert!(home.settings().own_builds.find_repository(LINK).is_some());
}

/// F1: the line beside Play asks the engine's own answer for the next start, so it never says
/// "Ready to play!" while the played own build is not installed, and the sentence names the
/// build and says where to get it. Once the larp is installed, the line is ready.
#[test]
fn the_play_line_refuses_an_own_build_not_installed_and_is_ready_once_it_is_installed() {
    // A window that opens with the old link already saved.
    let home = Home::new("source-line-saved");
    write_old_link(&home, true, None);
    let mut run = Run::start(&home, &FakeCheck::default());
    let opened = run.until("the check answered", |screen| {
        screen.stage != Stage::Checking
    });
    assert_eq!(opened.stage, Stage::Failed(NOT_INSTALLED.to_owned()));
    assert_eq!(opened.page, Page::Main);
    // After the look that failed, the line still says what the start does.
    let failed = run.until("the look failed", |screen| {
        screen.builds.cards.iter().any(|card| {
            card.source == BuildSource::Own && card.problem.as_deref() == Some(UNREACHABLE)
        })
    });
    assert_eq!(failed.stage, Stage::Failed(NOT_INSTALLED.to_owned()));
    // A second window that opens with the same file says the same.
    drop(run);
    let mut run = Run::start(&home, &FakeCheck::default());
    let again = run.until("the window opened again", |screen| {
        screen.stage != Stage::Checking
    });
    assert_eq!(again.stage, Stage::Failed(NOT_INSTALLED.to_owned()));
    // The larp arrives: the line is ready for the next start.
    let build = builds::larp_build(LINK).expect("the link's build");
    place_linked_larp(&home.folders().data, &build);
    assert!(builds::installed(&home.folders().data, &build).is_some());
    run.launcher.came_to_front();
    let ready_again = run.until("ready to play", |screen| screen.stage == Stage::Ready);
    assert_eq!(ready_again.page, Page::Main);

    // Before any game is picked the line leaves the first word to the game that is missing.
    let home = Home::new("source-line-no-game");
    let build = builds::larp_build(LINK).expect("the link's build");
    let mut settings = Settings::default();
    settings.daily_update_check = false;
    settings.own_builds.add(LINK, true);
    settings.own_builds.set_program(&build.id, "bin/larp.exe");
    settings.build = Some(build.id.clone());
    keep(&home, &settings);
    let mut run = Run::start(&home, &FakeCheck::default());
    let empty = run.until("the look failed without a game", |screen| {
        screen.stage != Stage::Checking
            && screen.builds.cards.iter().any(|card| {
                card.source == BuildSource::Own && card.problem.as_deref() == Some(UNREACHABLE)
            })
    });
    assert_eq!(empty.stage, Stage::Ready);
}

/// F2: the separate-saves switch names the own build the next start uses by its one-line form
/// before its larp is installed, stores the choice under that build's id, and an official choice
/// made earlier stays the official larp's. The choice made before the download is in force after
/// it, and a backup made before the download is the own build's.
#[test]
fn the_saves_switch_names_and_keeps_the_own_build_before_its_larp_is_installed() {
    let home = Home::new("source-saves-before");
    let data = home.folders().data;
    let slot = data.join("game/data/00000000/saves/slot");
    fs::create_dir_all(slot.parent().expect("the saves folder")).expect("make the saves folder");
    fs::write(&slot, b"progress").expect("write progress");
    let settings = crate::play::picked(&home);
    crate::play::keep(&home, &settings);
    let mut run = Run::start(&home, &FakeCheck::default());
    run.until("ready to play", |screen| screen.stage == Stage::Ready);
    // The person chooses separate saves for the official larp.
    run.handle(Event::OpenSaves);
    let page = run.until("the Saves page", |screen| {
        screen.page == Page::Saves && screen.saves.state == SaveState::Ready
    });
    assert_eq!(page.saves.build, "larp (official)");
    run.handle(Event::Saves(page.saves.request, SaveAction::Private(true)));
    let official = run.until("official separate saves", |screen| {
        screen.page == Page::Saves && screen.saves.state == SaveState::Ready && screen.saves.private
    });
    assert_eq!(official.saves.build, "larp (official)");
    assert!(home.settings().uses_private_saves(&data, 0));

    // A settings file of the old link, with the official choice made earlier still in it, gives
    // an own build that is played before its larp is installed: the switch names its one-line
    // form, and the official choice does not carry over to it.
    drop(run);
    let build = builds::larp_build(LINK).expect("the link's build");
    let id = build.id.clone();
    let mut stored = serde_json::to_value(home.settings()).expect("the settings as JSON");
    stored["sources"]["larp_repository"] = serde_json::json!(LINK);
    stored["confirmed_larp"] =
        serde_json::to_value(builds::Source::of(&build)).expect("the link's source");
    stored["build"] = serde_json::Value::Null;
    fs::write(
        home.folders().config.join("settings.json"),
        stored.to_string(),
    )
    .expect("write the old link settings");
    let mut run = Run::start(&home, &FakeCheck::default());
    run.handle(Event::OpenSaves);
    let linked = run.until("the Saves page names the own build", |screen| {
        screen.page == Page::Saves
            && screen.saves.state == SaveState::Ready
            && screen.saves.build == LINK_LABEL
    });
    assert!(!linked.saves.private);

    // The new choice is stored under the own build's id.
    run.handle(Event::Saves(
        linked.saves.request,
        SaveAction::Private(true),
    ));
    let chosen = run.until("separate saves for the own build", |screen| {
        screen.page == Page::Saves
            && screen.saves.state == SaveState::Ready
            && screen.saves.private
            && screen.saves.build == LINK_LABEL
    });
    let stored: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(home.folders().config.join("settings.json"))
            .expect("the settings file"),
    )
    .expect("the settings JSON");
    let builds_stored: Vec<&str> = stored["private_saves"]
        .as_array()
        .expect("the stored choices")
        .iter()
        .filter_map(|choice| choice["build"].as_str())
        .collect();
    assert!(
        builds_stored.contains(&id.as_str()),
        "the own choice is stored under its id: {builds_stored:?}"
    );
    assert!(
        stored["private_saves"]
            .as_array()
            .expect("the stored choices")
            .iter()
            .any(|choice| choice["build"].is_null()),
        "the official choice stays stored as the official larp's"
    );

    // A backup made before the download is the own build's own.
    run.handle(Event::Saves(chosen.saves.request, SaveAction::Backup));
    let backed = run.until("the manual backup", |screen| {
        screen.page == Page::Saves
            && screen.saves.state == SaveState::Ready
            && screen.saves.rows.len() == 1
    });
    assert_eq!(
        backed.saves.rows[0].detail,
        "Manual larp (forge.invalid/maker)"
    );
    assert_eq!(backed.saves.rows[0].set, "larp (forge.invalid/maker) saves");

    // The download finishes: the choice made before it is still in force for the installed build.
    place_linked_larp(&data, &build);
    assert!(builds::installed(&data, &build).is_some());
    run.launcher.came_to_front();
    let installed = run.until("the own build installed", |screen| {
        screen.page == Page::Saves
            && screen.stage == Stage::Ready
            && screen.saves.state == SaveState::Ready
            && screen.saves.private
            && screen.saves.build == LINK_LABEL
    });
    assert_eq!(installed.saves.build, LINK_LABEL);
    assert!(home.settings().uses_private_saves(&data, 0));

    // Choosing the official larp, the choice made for it earlier is still its own.
    run.handle(Event::ChooseBuild(BuildRef::Official));
    let official_again = run.until("official saves back", |screen| {
        screen.page == Page::Saves
            && screen.saves.state == SaveState::Ready
            && screen.saves.build == "larp (official)"
    });
    assert!(official_again.saves.private);
    assert!(home.settings().uses_private_saves(&data, 0));
}

/// winecfg and the reset of the prefix start no larp: an own build that is not confirmed or
/// installed, and a chosen build that is gone, leave them the official files and never hold them
/// up.
#[test]
fn winecfg_and_reset_are_not_held_by_a_missing_own_build_or_chosen_build() {
    let home = Home::new("source-tools");
    let mut settings = crate::play::picked(&home);
    settings.own_builds.add(LINK, true);
    settings.build = Some("fast".to_owned());
    crate::play::keep(&home, &settings);
    let mut run = Run::start_with(&home, &FakeCheck::default(), crate::play::parts());
    let gone = Stage::Failed("fast is no longer offered. Pick another build.".to_owned());
    run.until("the check answered", |screen| screen.stage == gone);
    run.handle(Event::ResetWindowsFolder);
    let reset = run.until("the reset done", |screen| {
        screen.more.proton.reset_done.is_some()
    });
    assert_eq!(reset.more.proton.reset_failure, None);
    run.handle(Event::OpenWinecfg);
    run.until("winecfg open", |screen| {
        screen.stage == Stage::Blocked("winecfg is open. Close it to play.".to_owned())
    });
    fs::write(home.root.join("go"), "").expect("close winecfg");
    run.until("winecfg closed", |screen| screen.stage == gone);
}

/// While the settings are not this window's, none of the Sources page holds: a change it reports
/// changes neither the window nor the file, and the page says why it is locked.
#[test]
fn a_window_whose_settings_are_not_its_own_locks_the_sources_page() {
    let home = Home::new("source-held");
    let mut settings = crate::play::picked(&home);
    settings.own_builds.add(LINK, true);
    crate::play::keep(&home, &settings);
    fs::create_dir_all(home.folders().data).expect("make the data folder");
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(home.folders().data.join("game.lock"))
        .expect("open the game's lock");
    lock.lock().expect("hold the game's lock");
    let mut run = Run::start_with(&home, &FakeCheck::default(), crate::play::parts());
    let shown = run.until("running elsewhere", |screen| {
        screen.stage == Stage::Blocked(RUNNING_ELSEWHERE.to_owned())
    });
    assert_eq!(
        shown.more.sources.locked.as_deref(),
        Some(RUNNING_ELSEWHERE)
    );
    run.handle(Event::AddSourceAddress(
        SourcePart::Proton,
        "https://mirror.example/extra.tar.gz".to_owned(),
    ));
    run.handle(Event::Recommended(Section::Sources));
    // The ignored events change nothing, so they show no screen of their own; a page change
    // the locked window accepts brings a screen once the worker has taken them all.
    run.handle(Event::ShowSection(Section::Sources));
    let next = run.until("the locked Sources page", |screen| {
        screen.page == Page::Settings(Section::Sources)
    });
    assert!(
        next.more
            .sources
            .rows
            .iter()
            .all(|row| row.added.is_empty()),
        "a locked page added an address"
    );
    assert_eq!(next.more.sources.locked.as_deref(), Some(RUNNING_ELSEWHERE));
    let saved = home.settings();
    assert!(saved.own_builds.find_repository(LINK).is_some());
    let none: &[String] = &[];
    assert_eq!(saved.sources.addresses(SourcePart::Proton), none);
}

/// A settings file whose chosen own build entry cannot be read shows no card for it and no card
/// says "In use"; the line beside Play stays the refusal naming the build.
#[test]
fn an_unreadable_own_entry_chosen_for_play_leaves_no_card_in_use() {
    let home = Home::new("own-unreadable-chosen");
    let build = builds::larp_build(LINK).expect("the link's build");
    let mut settings = Settings::default();
    settings.game_folder = Some(home.game_folder("my-game"));
    settings.game_exe = Some(home.exe("my-game/game.exe"));
    settings.daily_update_check = false;
    settings.build = Some(build.id);
    let mut value = serde_json::to_value(&settings).expect("the settings as JSON");
    value["own_builds"] = serde_json::json!([
        {"repository": LINK, "confirmed": true, "future": {"x": 1}}
    ]);
    fs::create_dir_all(home.folders().config).expect("the config folder");
    fs::write(
        home.folders().config.join("settings.json"),
        value.to_string(),
    )
    .expect("write the settings");
    let mut run = Run::start(&home, &FakeCheck::default());
    let shown = run.until("the check answered", |screen| {
        screen.stage != Stage::Checking
    });
    assert_eq!(shown.stage, Stage::Failed(NOT_INSTALLED.to_owned()));
    assert_eq!(shown.builds.cards[0].source, BuildSource::Official);
    assert!(
        !shown
            .builds
            .cards
            .iter()
            .any(|card| card.source == BuildSource::Own),
        "an entry that cannot be read shows no card"
    );
    assert_eq!(
        shown.builds.chosen,
        shown.builds.cards.len(),
        "no card says In use"
    );
    assert_eq!(
        shown.builds.chosen_missing.as_deref(),
        Some(LINK_LABEL),
        "Play's card names the chosen build as the line beside Play does"
    );
}
