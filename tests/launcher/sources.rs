//! The Sources page and the larp's repository link, driven through the launcher's thread: what is
//! saved after the warning, the rows of addresses and hosts, the permanent mark, and Play choosing
//! its larp by the same rule as the commands.

use std::fs;

use sixstar::engine::builds;
use sixstar::engine::state::{Settings, SourcePart};
use sixstar::ui::{BuildRef, BuildSource, Event, Offered, Page, Section, Stage};

use crate::{FakeCheck, Home, Run};

const LINK: &str = "https://forge.invalid/maker/larp";
const UNREACHABLE: &str = "forge.invalid is unreachable. Check your network, then try again.";
const NOT_INSTALLED: &str =
    "The larp from forge.invalid/maker/larp isn't installed yet. Install it on the Builds page.";
const RUNNING_ELSEWHERE: &str = "The game is running from another program, such as Lutris or \
                                 Steam. Close it there to use this window.";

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
    run.handle(Event::RemoveSourceAddress(SourcePart::Proton, 0));
    run.until("the address removed", |screen| {
        screen
            .more
            .sources
            .rows
            .iter()
            .all(|row| row.kind != sixstar::ui::SourceKind::Proton || row.added.is_empty())
    });
    run.handle(Event::RemoveSourceHost(0));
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
    crate::play::ready(&mut run);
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
    run.until("winecfg closed", |screen| screen.stage == Stage::Ready);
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
