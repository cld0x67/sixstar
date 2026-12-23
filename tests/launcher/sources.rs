//! The Sources page and the larp's repository link, driven through the launcher's thread: what is
//! saved after the warning, the rows of addresses and hosts, the permanent mark, and Play choosing
//! its larp by the same rule as the commands.

use std::fs;
use std::path::Path;

use sixstar::engine::builds;
use sixstar::engine::list::Build;
use sixstar::engine::state::{Settings, SourcePart};
use sixstar::ui::{
    BuildRef, BuildSource, Event, Offered, Page, SaveAction, SaveState, Section, Stage,
};

use crate::{FakeCheck, Home, Run};

const LINK: &str = "https://forge.invalid/maker/larp";
const UNREACHABLE: &str = "forge.invalid is unreachable. Check your network, then try again.";
const NOT_INSTALLED: &str =
    "The larp from forge.invalid/maker/larp isn't installed yet. Install it on the Builds page.";
const RUNNING_ELSEWHERE: &str = "The game is running from another program, such as Lutris or \
                                 Steam. Close it there to use this window.";
const LINK_LABEL: &str = "larp (forge.invalid/maker)";

/// Puts the link's larp on disk as a finished download leaves it.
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

/// A launcher with the game's two paths kept and the system check answered.
fn ready(home: &Home) -> Run {
    let game = home.game_folder("my-game");
    let exe = home.exe("my-game/game.exe");
    let mut settings = Settings::default();
    settings.game_folder = Some(game);
    settings.game_exe = Some(exe);
    keep(home, &settings);
    let mut run = Run::start(home, &FakeCheck::default());
    run.until("the check answered", |screen| {
        screen.stage != Stage::Checking
    });
    run
}

#[test]
fn a_link_saves_after_the_warning_shows_the_mark_and_clears_again() {
    let home = Home::new("source-link");
    let mut run = ready(&home);
    run.handle(Event::UseLarpSource(LINK.to_owned()));
    let shown = run.until("the link saved", |screen| {
        screen.more.sources.repository.as_deref() == Some(LINK)
    });
    assert_eq!(shown.page, Page::Main);
    assert!(shown.more.sources.changed);
    assert_eq!(
        shown.more.updates.larp_source.as_deref(),
        Some("From forge.invalid/maker/larp")
    );
    let saved = home.settings();
    assert_eq!(saved.sources.valid_larp_repository(), Some(LINK));
    let build = builds::larp_build(LINK).expect("the link's build");
    assert!(builds::larp_confirmed(&saved, &build));
    // The link's larp takes larp's official card, named by its host and owner.
    let card = &shown.builds.cards[0];
    assert_eq!(card.id, BuildRef::Official);
    assert_eq!(card.source, BuildSource::Link);
    assert_eq!(card.name, "larp (forge.invalid/maker)");
    assert_eq!(card.line, "Not checked against SixStar's signed list.");
    assert!(!card.ask_first, "the warning's yes is kept");
    assert!(!card.installed);

    // Its repository cannot be reached: the reason stands on the source and on Updates, and
    // nothing is offered.
    let failed = run.until("the unreachable reason", |screen| {
        screen.more.sources.problem.as_deref() == Some(UNREACHABLE)
    });
    assert_eq!(failed.more.sources.line, "Not downloaded yet");
    assert!(
        failed
            .more
            .updates
            .offers
            .iter()
            .all(|offer| offer.what != Offered::Larp)
    );
    assert!(
        failed
            .more
            .updates
            .news
            .as_deref()
            .is_some_and(|news| news.contains(UNREACHABLE))
    );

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

    // Back to recommended clears the link and the warning's yes.
    run.handle(Event::Recommended(Section::Sources));
    let cleared = run.until("the recommended sources", |screen| {
        screen.more.sources.repository.is_none() && !screen.more.sources.changed
    });
    assert_eq!(cleared.builds.cards[0].source, BuildSource::Official);
    assert!(cleared.more.updates.larp_source.is_none());
    let saved = home.settings();
    assert!(saved.sources.is_recommended());
    assert!(saved.confirmed_larp.is_none());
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
fn window_play_with_a_link_refuses_until_its_larp_is_installed() {
    let home = Home::new("source-play");
    let mut run = ready(&home);
    run.handle(Event::UseLarpSource(LINK.to_owned()));
    run.until("the link saved", |screen| {
        screen.more.sources.repository.as_deref() == Some(LINK)
    });
    // The window's Play asks the same rule as the commands: the link's larp is not installed, so
    // it refuses instead of starting the official one.
    run.handle(Event::Play);
    let refused = run.until("Play refused for the link's larp", |screen| {
        screen.stage == Stage::Failed(NOT_INSTALLED.to_owned())
    });
    assert_eq!(refused.builds.cards[0].source, BuildSource::Link);

    // Switching back to the official larp takes the link's card and line away.
    run.handle(Event::ClearLarpSource);
    let cleared = run.until("the official larp back", |screen| {
        screen.more.sources.repository.is_none()
    });
    assert_eq!(cleared.builds.cards[0].source, BuildSource::Official);
    assert_eq!(cleared.builds.cards[0].name, "");
}

/// F1: the line beside Play asks the engine's own answer for the next start, so it never says
/// "Ready to play!" while the link's larp is not installed, and the sentence names the larp by its
/// host and owner and says where to get it. Once the larp is installed, the line is ready.
#[test]
fn the_play_line_refuses_a_link_larp_not_installed_and_is_ready_once_it_is_installed() {
    // A window that opens with the link already saved.
    let home = Home::new("source-line-saved");
    let mut settings = Settings::default();
    settings.game_folder = Some(home.game_folder("my-game"));
    settings.game_exe = Some(home.exe("my-game/game.exe"));
    settings.daily_update_check = false;
    settings
        .sources
        .set_larp_repository(LINK)
        .expect("a repository link");
    let build = builds::larp_build(LINK).expect("the link's build");
    settings.confirm_larp(&build);
    keep(&home, &settings);
    let mut run = Run::start(&home, &FakeCheck::default());
    let opened = run.until("the check answered", |screen| {
        screen.stage != Stage::Checking
    });
    assert_eq!(opened.stage, Stage::Failed(NOT_INSTALLED.to_owned()));
    assert_eq!(opened.page, Page::Main);
    // After the look that failed, the line still says what the start does.
    let failed = run.until("the look failed", |screen| {
        screen.more.sources.problem.as_deref() == Some(UNREACHABLE)
    });
    assert_eq!(failed.stage, Stage::Failed(NOT_INSTALLED.to_owned()));
    // A second window that opens with the same saved link says the same.
    drop(run);
    let mut run = Run::start(&home, &FakeCheck::default());
    let again = run.until("the window opened again", |screen| {
        screen.stage != Stage::Checking
    });
    assert_eq!(again.stage, Stage::Failed(NOT_INSTALLED.to_owned()));
    // The larp arrives: the line is ready for the next start.
    place_linked_larp(&home.folders().data, &build);
    assert!(builds::installed(&home.folders().data, &build).is_some());
    run.launcher.came_to_front();
    let ready_again = run.until("ready to play", |screen| screen.stage == Stage::Ready);
    assert_eq!(ready_again.page, Page::Main);

    // A link saved from this window, while the repository is asked and after its look failed: the
    // same refusal stands.
    let home = Home::new("source-line-new");
    let mut run = ready(&home);
    run.handle(Event::UseLarpSource(LINK.to_owned()));
    let saved = run.until("the link saved", |screen| {
        screen.more.sources.repository.as_deref() == Some(LINK)
    });
    assert_eq!(saved.stage, Stage::Failed(NOT_INSTALLED.to_owned()));
    let failed = run.until("the look failed here", |screen| {
        screen.more.sources.problem.as_deref() == Some(UNREACHABLE)
    });
    assert_eq!(failed.stage, Stage::Failed(NOT_INSTALLED.to_owned()));

    // Before any game is picked the line leaves the first word to the game that is missing.
    let home = Home::new("source-line-no-game");
    let mut settings = Settings::default();
    settings.daily_update_check = false;
    settings
        .sources
        .set_larp_repository(LINK)
        .expect("a repository link");
    settings.confirm_larp(&build);
    keep(&home, &settings);
    let mut run = Run::start(&home, &FakeCheck::default());
    let empty = run.until("the look failed without a game", |screen| {
        screen.stage != Stage::Checking
            && screen.more.sources.problem.as_deref() == Some(UNREACHABLE)
    });
    assert_eq!(empty.stage, Stage::Ready);
}

/// F2: the separate-saves switch names the larp the next start uses by the link's host and owner
/// before its larp is installed, stores the choice under that larp's id, and an official choice
/// made earlier stays the official larp's. The choice made before the download is in force after
/// it, and a backup made before the download is the link larp's.
#[test]
fn the_saves_switch_names_and_keeps_the_link_larp_before_its_larp_is_installed() {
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

    // The link is set and its larp is not installed: the switch names its host and owner, and the
    // official choice made earlier does not carry over to it.
    run.handle(Event::UseLarpSource(LINK.to_owned()));
    let linked = run.until("the Saves page names the link larp", |screen| {
        screen.page == Page::Saves
            && screen.saves.state == SaveState::Ready
            && screen.saves.build == LINK_LABEL
    });
    assert!(!linked.saves.private);
    assert!(
        !home.settings().uses_private_saves(&data, 0),
        "the official choice does not carry over to the link larp"
    );

    // The new choice is stored under the link larp's own id.
    run.handle(Event::Saves(
        linked.saves.request,
        SaveAction::Private(true),
    ));
    let chosen = run.until("separate saves for the link larp", |screen| {
        screen.page == Page::Saves
            && screen.saves.state == SaveState::Ready
            && screen.saves.private
            && screen.saves.build == LINK_LABEL
    });
    let build = builds::larp_build(LINK).expect("the link's build");
    let link_id = format!(
        "larp-{}",
        &builds::Source::of(&build).key().to_string()[..32]
    );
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
        builds_stored.contains(&link_id.as_str()),
        "the link choice is stored under its larp id: {builds_stored:?}"
    );
    assert!(
        stored["private_saves"]
            .as_array()
            .expect("the stored choices")
            .iter()
            .any(|choice| choice["build"].is_null()),
        "the official choice stays stored as the official larp's"
    );

    // A backup made before the download is the link larp's own.
    run.handle(Event::Saves(chosen.saves.request, SaveAction::Backup));
    let backed = run.until("the manual backup", |screen| {
        screen.page == Page::Saves
            && screen.saves.state == SaveState::Ready
            && screen.saves.rows.len() == 1
    });
    assert_eq!(
        backed.saves.rows[0].detail,
        "Manual larp (forge.invalid/maker/larp)"
    );
    assert_eq!(backed.saves.rows[0].set, "larp saves");

    // The download finishes: the choice made before it is still in force for the installed larp.
    place_linked_larp(&data, &build);
    assert!(builds::installed(&data, &build).is_some());
    run.launcher.came_to_front();
    let installed = run.until("the link larp installed", |screen| {
        screen.page == Page::Saves
            && screen.stage == Stage::Ready
            && screen.saves.state == SaveState::Ready
            && screen.saves.private
            && screen.saves.build == LINK_LABEL
    });
    assert_eq!(installed.saves.build, LINK_LABEL);
    assert!(home.settings().uses_private_saves(&data, 0));

    // Going back to the official larp, the choice made for it earlier is still its own.
    run.handle(Event::ClearLarpSource);
    let official_again = run.until("official saves back", |screen| {
        screen.page == Page::Saves
            && screen.saves.state == SaveState::Ready
            && screen.saves.build == "larp (official)"
    });
    assert!(official_again.saves.private);
    assert!(home.settings().uses_private_saves(&data, 0));
}

/// winecfg and the reset of the prefix start no larp: a link whose larp is not confirmed or
/// installed, and a chosen build that is gone, leave them the official files and never hold them
/// up.
#[test]
fn winecfg_and_reset_are_not_held_by_a_missing_link_larp_or_chosen_build() {
    let home = Home::new("source-tools");
    let mut settings = crate::play::picked(&home);
    settings
        .sources
        .set_larp_repository(LINK)
        .expect("a repository link");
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
    settings
        .sources
        .set_larp_repository(LINK)
        .expect("a repository link");
    let build = builds::larp_build(LINK).expect("the link's build");
    settings.confirm_larp(&build);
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
    assert_eq!(shown.more.sources.repository.as_deref(), Some(LINK));
    assert_eq!(
        shown.more.sources.locked.as_deref(),
        Some(RUNNING_ELSEWHERE)
    );
    run.handle(Event::UseLarpSource(
        "https://forge.invalid/maker/other".to_owned(),
    ));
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
    assert_eq!(
        next.more.sources.repository.as_deref(),
        Some(LINK),
        "a locked link was changed"
    );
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
    assert_eq!(saved.sources.valid_larp_repository(), Some(LINK));
    let none: &[String] = &[];
    assert_eq!(saved.sources.addresses(SourcePart::Proton), none);
}
