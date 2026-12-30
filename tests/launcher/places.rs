//! The places of the window and what each keeps while another one is open, the window's own two
//! settings, and what the six stars count.

use std::fs;
use std::thread;
use std::time::{Duration, Instant};

use sixstar::engine::fetch::{Cancel, Progress as Fetched, Step as FetchStep};
use sixstar::engine::hardware::Problem;
use sixstar::engine::setup::{
    Event as Setup, Files, Host, Part, Planned, Proton as PreparedProton, Ready, SetupError,
};
use sixstar::engine::state::{DataFolder, Proton, Settings};
use sixstar::ui::{Event, Page, Progress, Readiness, Screen, Section, Stage, WindowSettings};

use crate::harness::leave_download;
use crate::{FakeCheck, Home, Run, Setup as Parts};

const ALREADY_OPEN: &str = "Another SixStar window is already open.";
/// The bytes of every part the built-in list names for a first Play: larp, Proton, umu and its
/// runtime, `SDL3.dll` and the shader compiler's cabinet.
const FIRST_PLAY: u64 = 919_963_378;
/// What the first Play brings when the Proton in use is already installed: [`FIRST_PLAY`] less
/// the tested Proton's download.
const INSTALLED_PROTON_TOTAL: u64 = 320_960_385;
/// What the stand-in setup says larp holds while it waits.
const LARP_SO_FAR: u64 = 820_000;

/// The screen once the check answered and the builds were looked at: the builds' look answers on
/// a thread of its own, and its answer fills larp's version on the first card.
fn checked(run: &mut Run) -> Screen {
    run.until("the check answered and the builds looked at", |screen| {
        screen.stage != Stage::Checking
            && screen
                .builds
                .cards
                .first()
                .is_some_and(|card| card.version.is_some())
    })
}

/// A person who picked a game folder and its exe, with the sandbox off so that nothing of the
/// computer's is asked for.
fn picked(home: &Home) {
    let mut settings = Settings::default();
    settings.game_folder = Some(home.game_folder("my-game"));
    settings.game_exe = Some(home.exe("my-game/game.exe"));
    settings.sandbox_off = true;
    settings.sound = false;
    settings.daily_update_check = false;
    settings
        .save(&home.folders().config)
        .expect("save the settings");
}

/// What the stand-in setups plan: larp, of which 2 000 000 bytes are to get, and the Windows
/// folder.
fn larp_and_the_windows_folder() -> Setup {
    Setup::Plan(vec![
        Planned {
            part: Part::Larp,
            version: "v1.3.1".to_owned(),
            is_here: false,
            download: 2_000_000,
            size: 2_000_000,
        },
        Planned {
            part: Part::WindowsFolder,
            version: String::new(),
            is_here: false,
            download: 0,
            size: 0,
        },
    ])
}

/// A setup that plans larp and the Windows folder, holds 820 000 bytes of larp, and waits there
/// until it is cancelled.
fn waits(
    data: &DataFolder,
    files: &Files,
    _: &Host,
    cancel: &Cancel,
    report: &mut dyn FnMut(Setup),
) -> Result<Ready, SetupError> {
    report(larp_and_the_windows_folder());
    leave_download(data, &files.larp, LARP_SO_FAR);
    while !cancel.is_cancelled() {
        report(Setup::Fetching {
            part: Part::Larp,
            progress: Fetched {
                step: FetchStep::Downloading,
                done: LARP_SO_FAR,
                total: 2_000_000,
            },
        });
        thread::sleep(Duration::from_millis(20));
    }
    Err(SetupError::Cancelled)
}

fn waiting() -> Parts {
    Parts {
        prepare: waits,
        ..Parts::default()
    }
}

/// A setup as [`waits`], whose larp download loses its connection and finds it again in turn, so
/// that the list changes with each thing it tells. As the real setup does, it calls an installed
/// Proton done.
fn reconnects(
    data: &DataFolder,
    files: &Files,
    _: &Host,
    cancel: &Cancel,
    report: &mut dyn FnMut(Setup),
) -> Result<Ready, SetupError> {
    report(larp_and_the_windows_folder());
    leave_download(data, &files.larp, LARP_SO_FAR);
    let mut connected = true;
    while !cancel.is_cancelled() {
        report(Setup::Fetching {
            part: Part::Larp,
            progress: Fetched {
                step: if connected {
                    FetchStep::Downloading
                } else {
                    FetchStep::Waiting
                },
                done: LARP_SO_FAR,
                total: 2_000_000,
            },
        });
        if matches!(files.proton, PreparedProton::Installed(_)) {
            report(Setup::Done { part: Part::Proton });
        }
        connected = !connected;
        thread::sleep(Duration::from_millis(20));
    }
    Err(SetupError::Cancelled)
}

fn reconnecting() -> Parts {
    Parts {
        prepare: reconnects,
        ..Parts::default()
    }
}

/// Whether the list says that larp's download waits for its connection.
fn larp_waits_for_its_connection(screen: &Screen) -> bool {
    let Stage::Getting(getting) = &screen.stage else {
        return false;
    };
    getting
        .steps
        .first()
        .is_some_and(|step| matches!(step.progress, Progress::Reconnecting { .. }))
}

/// The screen after the job under way told two more things since `shown`: the list of a setup
/// that [`reconnects`] changes with each.
fn told_twice_more(run: &mut Run, shown: &Screen) -> Screen {
    let waited = larp_waits_for_its_connection(shown);
    run.until("the job told more", |screen| {
        larp_waits_for_its_connection(screen) != waited
    });
    run.until("the job told more again", |screen| {
        larp_waits_for_its_connection(screen) == waited
    })
}

/// W13-a: each row of the rail opens its place, and nothing but the place in front changes.
#[test]
fn each_place_opens_and_leaves_the_rest_as_it_was() {
    let home = Home::new("places");
    let mut run = Run::start(&home, &FakeCheck::default());
    let main = checked(&mut run);
    assert_eq!(main.page, Page::Main);
    let on_page = |page| Screen {
        page,
        ..main.clone()
    };
    for (event, page) in [
        (Event::OpenBuilds, Page::Builds),
        (Event::OpenMods, Page::Mods),
        (Event::OpenSaves, Page::Saves),
        (Event::OpenSettings, Page::Settings(Section::Graphics)),
        (Event::Back, Page::Main),
        (Event::OpenSaves, Page::Saves),
        (Event::OpenBuilds, Page::Builds),
        (Event::Back, Page::Main),
    ] {
        run.handle(event.clone());
        let shown = run.until(&format!("{event:?}"), |screen| screen.page == page);
        assert_eq!(shown, on_page(page), "{event:?}");
    }
}

/// W13-a: Settings opens on the part it showed last, whether the engine holds that part, it is
/// still to come, or it is Logs, and from whichever place the person comes back.
/// Mods asks to delete a folder where its list is damaged, and sees that it is gone as soon as the
/// window comes back to the front.
#[test]
fn mods_looks_at_its_list_again_when_the_window_comes_back() {
    const DAMAGED: &str = "Your list of mods is damaged. Delete the folder tools/.mods in your \
                           data folder to play without mods, then add them again.";
    let home = Home::new("mods-mended");
    picked(&home);
    let store = home.folders().data.join("tools/.mods");
    fs::create_dir_all(store.join("current")).expect("create the store");
    fs::write(store.join("current/installed.json"), b"no list").expect("damage the list");
    let mut run = Run::start(&home, &FakeCheck::default());
    checked(&mut run);
    run.handle(Event::OpenMods);
    run.until("the damaged list", |screen| {
        screen.mods.status.as_deref() == Some(DAMAGED)
    });
    fs::remove_dir_all(&store).expect("delete the folder");
    run.launcher.came_to_front();
    run.until("an empty list", |screen| {
        !screen.mods.unread && screen.mods.status.is_none()
    });
}

#[test]
fn settings_opens_on_the_part_it_showed_last() {
    let home = Home::new("places-part");
    let mut run = Run::start(&home, &FakeCheck::default());
    checked(&mut run);
    let in_settings = |screen: &Screen| matches!(screen.page, Page::Settings(_) | Page::Logs);
    for part in [
        Page::Settings(Section::Updates),
        Page::Settings(Section::Storage),
        Page::Settings(Section::Launcher),
        Page::Logs,
        Page::Settings(Section::Graphics),
    ] {
        let show = if let Page::Settings(section) = part {
            Event::ShowSection(section)
        } else {
            Event::OpenLogs
        };
        run.handle(show);
        run.until(&format!("{part:?}"), |screen| screen.page == part);
        for (away, place) in [
            (Event::Back, Page::Main),
            (Event::OpenBuilds, Page::Builds),
            (Event::OpenMods, Page::Mods),
            (Event::OpenSaves, Page::Saves),
        ] {
            run.handle(away);
            run.until(&format!("{place:?}"), |screen| screen.page == place);
            run.handle(Event::OpenSettings);
            let shown = run.until("back in Settings", in_settings);
            assert_eq!(shown.page, part, "back from {place:?}");
        }
    }
}

/// W13-a: a download goes on while another place is open.
#[test]
fn a_download_goes_on_while_another_place_is_open() {
    let home = Home::new("places-download");
    picked(&home);
    let mut run = Run::start_with(&home, &FakeCheck::default(), waiting());
    run.until("ready to play", |screen| screen.stage == Stage::Ready);
    run.handle(Event::Play);
    let getting = run.until("larp under way", |screen| screen.ready.have == LARP_SO_FAR);
    assert!(
        matches!(getting.stage, Stage::Getting(_)),
        "{:?}",
        getting.stage
    );
    for (event, page) in [
        (Event::OpenBuilds, Page::Builds),
        (Event::OpenSettings, Page::Settings(Section::Graphics)),
        (Event::OpenLogs, Page::Logs),
        (Event::Back, Page::Main),
    ] {
        run.handle(event);
        let shown = run.until(&format!("{page:?}"), |screen| screen.page == page);
        assert!(
            matches!(shown.stage, Stage::Getting(_)),
            "{page:?}: {:?}",
            shown.stage
        );
        assert_eq!(shown.ready.have, LARP_SO_FAR, "{page:?}");
    }
    run.handle(Event::CancelGetting);
    run.until("stopped", |screen| matches!(screen.stage, Stage::Failed(_)));
}

/// W5-d: the stars' third part is the system check's verdict, and their last three count the
/// bytes of the first Play's parts: none before the first Play, the ones a download holds while
/// it runs, and the same ones once it was cancelled.
#[test]
fn the_stars_count_the_check_and_the_bytes_of_the_first_plays_parts() {
    let home = Home::new("stars");
    picked(&home);
    let mut run = Run::start_with(&home, &FakeCheck::default(), waiting());
    let ready = run.until("ready to play", |screen| screen.stage == Stage::Ready);
    assert_eq!(
        ready.ready,
        Readiness {
            checked: true,
            have: 0,
            total: FIRST_PLAY
        }
    );
    run.handle(Event::Play);
    let getting = run.until("larp under way", |screen| screen.ready.have > 0);
    assert_eq!(
        getting.ready,
        Readiness {
            checked: true,
            have: LARP_SO_FAR,
            total: FIRST_PLAY
        }
    );
    run.handle(Event::CancelGetting);
    let stopped = run.until("stopped", |screen| matches!(screen.stage, Stage::Failed(_)));
    assert_eq!(
        stopped.ready, getting.ready,
        "a cancelled download keeps its bytes"
    );
}

/// W5-d: the stars count the first Play's parts for the Proton choice in use, changed in Settings.
#[test]
fn another_proton_counts_its_parts_in_the_stars() {
    let home = Home::new("proton-stars");
    let installed = home.root.join("GE-Proton11-20");
    crate::more::proton(&installed, Some(crate::more::STEAM_RUNTIME_4));
    let mut settings = Settings::default();
    settings.proton = Proton::installed(installed);
    settings
        .save(&home.folders().config)
        .expect("save the settings");
    let mut run = Run::start(&home, &FakeCheck::default());
    let shown = checked(&mut run);
    assert_eq!(shown.ready.total, INSTALLED_PROTON_TOTAL);
    run.handle(Event::PickProton(0));
    let shown = run.until("the tested Proton counted", |screen| {
        screen.more.proton.chosen == 0 && screen.ready.total == FIRST_PLAY
    });
    assert_eq!(shown.ready.have, 0);
    run.handle(Event::PickProton(1));
    let shown = run.until("the installed Proton counted", |screen| {
        screen.more.proton.chosen == 1 && screen.ready.total == INSTALLED_PROTON_TOTAL
    });
    assert_eq!(shown.ready.have, 0);
}

/// Nothing is downloaded for a Proton that needs another runtime than the one the list brings, so
/// the first start's size leaves the list's runtime out.
#[test]
fn a_proton_with_another_runtime_counts_no_runtime() {
    let home = Home::new("other-runtime-stars");
    let installed = home.root.join("GE-Proton10-34");
    crate::more::proton(&installed, Some("1628350"));
    let mut settings = Settings::default();
    settings.lists_off = true;
    settings.proton = Proton::installed(installed);
    settings
        .save(&home.folders().config)
        .expect("save the settings");
    let mut run = Run::start(&home, &FakeCheck::default());
    // Less the 175 324 116 bytes of umu's runtime.
    assert_eq!(checked(&mut run).ready.total, 145_636_269);
}

/// W5-d: a cancelled download's bytes belong to the data folder they were brought into.
#[test]
fn switching_the_data_folder_drops_the_bytes_a_cancelled_download_held() {
    let home = Home::new("data-folder-stars");
    picked(&home);
    let chosen = home.root.join("first-data");
    fs::create_dir_all(&chosen).expect("create the data folder");
    let mut settings = home.settings();
    settings.data_folder = Some(chosen);
    settings
        .save(&home.folders().config)
        .expect("save the settings");
    let mut run = Run::start_with(&home, &FakeCheck::default(), waiting());
    let ready = run.until("ready to play", |screen| screen.stage == Stage::Ready);
    assert_eq!(ready.ready.have, 0);
    run.handle(Event::Play);
    run.until("larp under way", |screen| screen.ready.have == LARP_SO_FAR);
    run.handle(Event::CancelGetting);
    let stopped = run.until("stopped", |screen| matches!(screen.stage, Stage::Failed(_)));
    assert_eq!(stopped.ready.have, LARP_SO_FAR);
    run.handle(Event::Recommended(Section::Folders));
    let shown = run.until("the recommended folder counted", |screen| {
        screen.ready.total == FIRST_PLAY && screen.ready.have == 0
    });
    assert!(shown.ready.checked);
}

/// W5-d: a download that goes on in the data folder the person left fills no star of the one in
/// use, neither while it runs nor once it has stopped.
#[test]
fn a_download_going_on_in_the_data_folder_left_behind_fills_no_star() {
    let home = Home::new("data-folder-left");
    picked(&home);
    let chosen = home.root.join("first-data");
    fs::create_dir_all(&chosen).expect("create the data folder");
    let mut settings = home.settings();
    settings.data_folder = Some(chosen);
    settings
        .save(&home.folders().config)
        .expect("save the settings");
    let mut run = Run::start_with(&home, &FakeCheck::default(), reconnecting());
    run.until("ready to play", |screen| screen.stage == Stage::Ready);
    run.handle(Event::Play);
    run.until("larp under way", |screen| screen.ready.have == LARP_SO_FAR);
    // Nobody cancels: the download goes on in the folder it began in.
    run.handle(Event::Recommended(Section::Folders));
    let counted = run.until("the recommended folder counted", |screen| {
        screen.ready.total == FIRST_PLAY && screen.ready.have == 0
    });
    let empty = Readiness {
        checked: true,
        have: 0,
        total: FIRST_PLAY,
    };
    assert_eq!(told_twice_more(&mut run, &counted).ready, empty);
    run.handle(Event::CancelGetting);
    let stopped = run.until("stopped", |screen| matches!(screen.stage, Stage::Failed(_)));
    assert_eq!(stopped.ready, empty);
}

/// W5-d: a job runs the Proton it began with. An installed one that it calls done leaves the
/// tested one, picked since, still to get; its larp counts on, in the data folder both share.
#[test]
fn the_proton_a_job_began_with_fills_no_star_of_the_one_picked_since() {
    let home = Home::new("proton-left");
    picked(&home);
    let installed = home.root.join("GE-Proton11-20");
    crate::more::proton(&installed, Some(crate::more::STEAM_RUNTIME_4));
    let mut settings = home.settings();
    settings.proton = Proton::installed(installed);
    settings
        .save(&home.folders().config)
        .expect("save the settings");
    let mut run = Run::start_with(&home, &FakeCheck::default(), reconnecting());
    let ready = run.until("ready to play", |screen| screen.stage == Stage::Ready);
    assert_eq!(ready.ready.total, INSTALLED_PROTON_TOTAL);
    run.handle(Event::Play);
    run.until("larp under way", |screen| screen.ready.have == LARP_SO_FAR);
    run.handle(Event::PickProton(0));
    let counted = run.until("the tested Proton counted", |screen| {
        screen.ready.total == FIRST_PLAY
    });
    assert_eq!(
        told_twice_more(&mut run, &counted).ready,
        Readiness {
            checked: true,
            have: LARP_SO_FAR,
            total: FIRST_PLAY,
        }
    );
    run.handle(Event::CancelGetting);
    run.until("stopped", |screen| matches!(screen.stage, Stage::Failed(_)));
}

/// W5-d: anything that stops the game keeps the check's star empty, a missing Wayland session
/// too; advice alone does not.
#[test]
fn a_missing_thing_empties_the_checks_star_and_advice_does_not() {
    // The problem the check finds, and whether the star of the check is full with it: a missing
    // Wayland session stops the game, a missing desktop portal is advice.
    for (name, problem, checked_star) in [
        ("stars-wayland", Problem::NoWaylandSession, false),
        (
            "stars-advice",
            Problem::NoDesktopPortal {
                package: Some("xdg-desktop-portal-gtk"),
            },
            true,
        ),
    ] {
        let home = Home::new(name);
        let mut run = Run::start(&home, &FakeCheck::finding(vec![problem]));
        let shown = checked(&mut run);
        assert_eq!(
            shown.ready.checked, checked_star,
            "{name}: {:?}",
            shown.stage
        );
        assert_eq!(
            matches!(shown.stage, Stage::Blocked(_)),
            !checked_star,
            "{name}: {:?}",
            shown.stage
        );
    }
}

/// A launcher on folders that an earlier one in this test held, with its first screen and the
/// first one after the check. The earlier one lets go of the folders on its own thread.
fn start_once_free(home: &Home) -> (Run, Screen, Screen) {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let mut run = Run::start(home, &FakeCheck::default());
        let first = run.next();
        let screen = checked(&mut run);
        if screen.stage != Stage::Blocked(ALREADY_OPEN.to_owned()) {
            return (run, first, screen);
        }
        drop(run);
        assert!(Instant::now() < end, "the folders stayed claimed");
        thread::sleep(Duration::from_millis(50));
    }
}

/// W13-k: the interface size and Start maximized are kept in the settings and come back at the
/// next start, whose first screen alone maximizes the window; Back to recommended sets each back.
#[test]
fn interface_size_and_start_maximized_are_kept_and_come_back_at_the_next_start() {
    let home = Home::new("window-settings");
    {
        let mut run = Run::start(&home, &FakeCheck::default());
        let first = run.next();
        assert!(!first.maximize, "a start that was never asked to maximized");
        let shown = checked(&mut run);
        assert_eq!(shown.more.window, WindowSettings::default());
        assert_eq!(
            (
                shown.more.window.interface_size,
                shown.more.window.start_maximized
            ),
            (2, false)
        );
        run.handle(Event::InterfaceSize(4));
        run.handle(Event::StartMaximized(true));
        let shown = run.until("both kept", |screen| screen.more.window.start_maximized);
        assert_eq!(
            shown.more.window,
            WindowSettings {
                interface_size: 4,
                start_maximized: true,
                changed: true,
                kept_size: None,
            }
        );
        assert!(!shown.maximize, "the switch maximized the window at once");
    }
    let settings = home.settings();
    assert_eq!(
        (settings.interface_size, settings.start_maximized),
        (125, true)
    );

    let (mut run, first, shown) = start_once_free(&home);
    assert!(first.maximize, "the next start's first screen");
    assert_eq!(
        (first.more.window.interface_size, shown.more.window),
        (
            4,
            WindowSettings {
                interface_size: 4,
                start_maximized: true,
                changed: true,
                kept_size: None,
            }
        )
    );
    // Only that first screen maximizes: the person may make the window smaller afterwards.
    run.handle(Event::OpenBuilds);
    let later = run.until("Builds", |screen| screen.page == Page::Builds);
    assert!(!later.maximize, "a later screen maximized again");

    // One of the two alone still differs from what is recommended.
    run.handle(Event::InterfaceSize(2));
    let shown = run.until("the size as designed", |screen| {
        screen.more.window.interface_size == 2
    });
    assert_eq!(
        shown.more.window,
        WindowSettings {
            interface_size: 2,
            start_maximized: true,
            changed: true,
            kept_size: None,
        }
    );
    run.handle(Event::InterfaceSize(4));
    run.handle(Event::Recommended(Section::Launcher));
    let shown = run.until("both as recommended", |screen| !screen.more.window.changed);
    assert_eq!(shown.more.window, WindowSettings::default());
    let settings = home.settings();
    assert_eq!(
        (settings.interface_size, settings.start_maximized),
        (100, false)
    );
    // An index the window has no size for changes nothing.
    run.handle(Event::InterfaceSize(6));
    run.handle(Event::OpenMods);
    let shown = run.until("Mods", |screen| screen.page == Page::Mods);
    assert_eq!(shown.more.window, WindowSettings::default());
    assert_eq!(home.settings().interface_size, 100);
}

/// W13-k: a settings file can hold any number: the window draws at the nearest of its sizes, the
/// smaller one of two equally near, and keeps the number until the person changes it.
#[test]
fn a_kept_interface_size_between_the_steps_shows_the_nearest_one() {
    // The number kept, and the place of the size shown among 75, 90, 100, 110, 125 and 150.
    for (kept, index) in [
        (0, 0),
        (75, 0),
        (80, 0),
        (83, 1),
        (100, 2),
        (105, 2),
        (118, 4),
        (150, 5),
        (1000, 5),
    ] {
        let home = Home::new(&format!("interface-{kept}"));
        let mut settings = Settings::default();
        settings.interface_size = kept;
        settings
            .save(&home.folders().config)
            .expect("save the settings");
        let mut run = Run::start(&home, &FakeCheck::default());
        let shown = checked(&mut run);
        assert_eq!(
            (shown.more.window.interface_size, shown.more.window.changed),
            (index, kept != 100),
            "{kept}"
        );
        assert_eq!(home.settings().interface_size, kept, "{kept}");
    }
}

/// Copy report without a crash in front has nothing to copy: no screen changes, and nothing is
/// written.
#[test]
fn copy_report_without_a_crash_changes_nothing() {
    let home = Home::new("copy-report");
    let mut run = Run::start(&home, &FakeCheck::default());
    let main = checked(&mut run);
    let file = home.folders().config.join("settings.json");
    let before = fs::read(&file).ok();
    run.handle(Event::CopyReport);
    run.handle(Event::OpenBuilds);
    let shown = run.until("Builds", |screen| screen.page == Page::Builds);
    assert_eq!(
        shown,
        Screen {
            page: Page::Builds,
            ..main
        }
    );
    assert_eq!(fs::read(&file).ok(), before);
}
