//! The newer launcher's notice on the Updates page and the rail's Update pill: its rows drawn at
//! 1000x680 and 760x560, the one button each asks by click, keyboard and screen reader, and the
//! page shown after the opening and the system check.

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use slint::platform::Key;

use sixstar::ui::{Event, LauncherAction, NewLauncher, Page, Screen, Section};

use crate::common::screens::{self, SIZES};
use crate::opened::Opened;

fn pictures() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    dir
}

const UPDATED: &str = "Installed.";
const NEWS: &str = "It flies.";

fn with_notice(notice: NewLauncher) -> Screen {
    let mut screen = screens::settings(Section::Updates);
    screen.more.updates.new_launcher = Some(notice);
    screen
}

/// The states of the notice, and the page's own line for each.
fn rows() -> Vec<(&'static str, NewLauncher)> {
    vec![
        (
            "offer",
            NewLauncher {
                version: Some("0.2.0".into()),
                news: NEWS.into(),
                line: None,
                failed: false,
                action: LauncherAction::Get(screens::launcher_offer()),
                enabled: true,
            },
        ),
        (
            "downloading",
            NewLauncher {
                version: Some("0.2.0".into()),
                news: NEWS.into(),
                line: Some("Getting SixStar 0.2.0: 40%.".into()),
                failed: false,
                action: LauncherAction::Cancel,
                enabled: true,
            },
        ),
        (
            "updated",
            NewLauncher {
                version: Some("0.2.0".into()),
                news: UPDATED.into(),
                line: None,
                failed: false,
                action: LauncherAction::Relaunch,
                enabled: true,
            },
        ),
        (
            "relaunch-waits",
            NewLauncher {
                version: Some("0.2.0".into()),
                news: UPDATED.into(),
                line: Some("Relaunch waits while the game runs.".into()),
                failed: false,
                action: LauncherAction::Relaunch,
                enabled: false,
            },
        ),
        (
            "package-known",
            NewLauncher {
                version: Some("0.2.0".into()),
                news: NEWS.into(),
                line: Some("Update it with pacman.".into()),
                failed: false,
                action: LauncherAction::None,
                enabled: true,
            },
        ),
        (
            "package-unknown",
            NewLauncher {
                version: Some("0.2.0".into()),
                news: NEWS.into(),
                line: Some("Update it with your package manager.".into()),
                failed: false,
                action: LauncherAction::None,
                enabled: true,
            },
        ),
        (
            "failed",
            NewLauncher {
                version: Some("0.2.0".into()),
                news: NEWS.into(),
                line: Some(
                    "There's no space left for ~/Applications/sixstar-0.1.0.AppImage.new; your old SixStar is still here. Free some space and try again."
                        .into(),
                ),
                failed: true,
                action: LauncherAction::Get(screens::launcher_offer()),
                enabled: true,
            },
        ),
        (
            "relaunch-failed",
            NewLauncher {
                version: Some("0.2.0".into()),
                news: UPDATED.into(),
                line: Some(
                    "The new SixStar isn't at ~/Applications/sixstar-0.1.0.AppImage any more; it wasn't started. This window still works; bring the file or its drive back and try Relaunch again."
                        .into(),
                ),
                failed: true,
                action: LauncherAction::Relaunch,
                enabled: true,
            },
        ),
        (
            "swapping",
            NewLauncher {
                version: Some("0.2.0".into()),
                news: NEWS.into(),
                line: Some("Getting SixStar 0.2.0: 100%.".into()),
                failed: false,
                action: LauncherAction::None,
                enabled: true,
            },
        ),
        (
            "relaunch-changed",
            NewLauncher {
                version: Some("0.2.0".into()),
                news: UPDATED.into(),
                line: Some(
                    "The file at ~/Applications/sixstar-0.1.0.AppImage isn't the update SixStar put there; it wasn't started. This window still works. If another SixStar window updated it, start SixStar again; otherwise put the update file back."
                        .into(),
                ),
                failed: true,
                action: LauncherAction::Relaunch,
                enabled: true,
            },
        ),
    ]
}

const BUTTONS: [&str; 3] = [
    "Update SixStar to 0.2.0",
    "Cancel the download of SixStar",
    "Relaunch SixStar",
];

fn button_name(action: &LauncherAction) -> Option<&'static str> {
    match action {
        LauncherAction::Get(_) => Some(BUTTONS[0]),
        LauncherAction::Cancel => Some(BUTTONS[1]),
        LauncherAction::Relaunch => Some(BUTTONS[2]),
        LauncherAction::None => None,
    }
}

fn event_for(action: &LauncherAction) -> Option<Event> {
    match action {
        LauncherAction::Get(offer) => Some(Event::GetLauncher(offer.clone())),
        LauncherAction::Cancel => Some(Event::CancelLauncher),
        LauncherAction::Relaunch => Some(Event::Relaunch),
        LauncherAction::None => None,
    }
}

fn assert_clean(opened: &Opened, picture: &crate::common::Picture, what: &str) {
    opened.assert_tidy_in_view(what);
    let texts = opened.texts();
    for (index, text) in texts.iter().enumerate() {
        if text.is_clipped {
            continue;
        }
        let contrast = crate::look::lowest_contrast(opened, picture, &texts, index);
        assert!(contrast >= 4.5, "{what}: {contrast:.2} for {text:?}");
    }
}

/// One control asks for `event` by click, Space, and screen reader.
fn each_way_asks_once(opened: &Opened, screen: &Screen, name: &str, event: &Event) {
    let once = std::slice::from_ref(event);
    opened.display(screen);
    opened.headless.point_at((1.0, 1.0));
    opened.headless.click(opened.control(name).edges.centre());
    assert_eq!(opened.events(), once, "click {name}");
    opened.display(screen);
    opened.invoke(name);
    assert_eq!(opened.events(), once, "a screen reader on {name}");
    opened.clear_focus();
    opened.tab_to(name);
    opened.headless.press(Key::Space);
    assert_eq!(opened.events(), once, "Space on {name}");
}

/// Each row shows its notice at both sizes with its one control; on Play the notice is not shown,
/// and the rail's Update pill opens the Updates tab instead.
#[test]
fn pictures_of_the_self_update_notices_and_the_play_line() {
    let states = rows();
    let opened = Opened::new(&with_notice(states[0].1.clone()), SIZES[0]);
    for (name, notice) in &states {
        let screen = with_notice(notice.clone());
        opened.display(&screen);
        for (width, height) in SIZES {
            let what = format!("self-update-{name} at {width}x{height}");
            opened.headless.resize(width, height);
            opened.headless.point_at((1.0, 1.0));
            opened.clear_focus();
            opened.settle();
            let picture = opened.headless.picture(width, height);
            picture.write(&pictures().join(format!("self-update-{name}-{width}x{height}.ppm")));
            assert_clean(&opened, &picture, &what);
            opened.saying(&notice.news);
            if let Some(line) = &notice.line {
                opened.saying(line);
            }
            match button_name(&notice.action) {
                Some(button) => {
                    let control = opened.control(button);
                    assert_eq!(control.enabled, notice.enabled, "{what}: {button}");
                }
                None => assert!(
                    opened
                        .controls()
                        .iter()
                        .all(|control| !BUTTONS.contains(&control.name.as_str())),
                    "{what}: no button on a row without an action"
                ),
            }
        }
        match (button_name(&notice.action), event_for(&notice.action)) {
            (Some(button), Some(event)) if notice.enabled => {
                each_way_asks_once(&opened, &screen, button, &event);
            }
            (Some(button), _) => {
                // Dimmed while it waits: a click, a key and a screen reader do nothing.
                opened.display(&screen);
                opened.headless.point_at((1.0, 1.0));
                opened.headless.click(opened.control(button).edges.centre());
                opened.invoke(button);
                assert_eq!(opened.events(), [], "{name}: a dimmed button does nothing");
            }
            _ => {}
        }
    }

    // On Play the notice is not drawn; the rail's Update pill opens Updates instead.
    for (name, notice) in [
        ("updated", states[2].1.clone()),
        ("package", states[4].1.clone()),
    ] {
        let mut screen = screens::found();
        screen.page = Page::Main;
        screen.more.updates.new_launcher = Some(notice.clone());
        opened.display(&screen);
        for (width, height) in SIZES {
            let what = format!("self-update-play-{name} at {width}x{height}");
            opened.headless.resize(width, height);
            opened.headless.point_at((1.0, 1.0));
            opened.clear_focus();
            opened.settle();
            let picture = opened.headless.picture(width, height);
            picture
                .write(&pictures().join(format!("self-update-play-{name}-{width}x{height}.ppm")));
            assert_clean(&opened, &picture, &what);
            assert!(
                !opened
                    .words()
                    .iter()
                    .any(|word| word.contains(&notice.news)),
                "{what}: the notice on Play"
            );
            assert!(
                opened
                    .controls()
                    .iter()
                    .all(|control| control.name != "Relaunch SixStar"),
                "{what}: a button beside Play"
            );
            let pill = opened.control("Update");
            assert!(pill.edges.left < 200.0, "{what}: the pill outside the rail");
            opened.headless.click(pill.edges.centre());
            assert_eq!(
                opened.events(),
                [Event::ShowSection(Section::Updates)],
                "{what}: the pill"
            );
        }
    }
}

/// The first usable state fires once the page is shown after the system check answered, and
/// not when the page shows before the check has answered.
#[test]
fn the_usable_state_fires_once_the_check_answers_after_the_opening() {
    let waiting = Screen {
        check_answered: false,
        ..screens::settings(Section::Updates)
    };
    let opened = Opened::opening(&waiting, SIZES[0]);
    let shown = Rc::new(Cell::new(0_usize));
    opened.window.on_page_shown({
        let shown = Rc::clone(&shown);
        move || shown.set(shown.get() + 1)
    });
    opened.nodes();
    opened.headless.click((1.0, 1.0));
    opened.settle();
    assert_eq!(
        shown.get(),
        0,
        "the page without the check answered is no usable state"
    );
    opened.display(&Screen {
        check_answered: true,
        ..waiting
    });
    assert_eq!(shown.get(), 1, "the first screen after the check answered");
    opened.display(&Screen {
        page: Page::Settings(Section::Updates),
        check_answered: true,
        ..screens::found()
    });
    assert_eq!(shown.get(), 1, "once only");
}

/// A check answered during the opening fires the usable state only once the opening is over.
#[test]
fn the_usable_state_waits_for_the_opening_when_the_check_already_answered() {
    let ready = Screen {
        check_answered: true,
        ..screens::settings(Section::Updates)
    };
    let opened = Opened::opening(&ready, SIZES[0]);
    let shown = Rc::new(Cell::new(0_usize));
    opened.window.on_page_shown({
        let shown = Rc::clone(&shown);
        move || shown.set(shown.get() + 1)
    });
    opened.nodes();
    assert_eq!(shown.get(), 0, "the opening is no usable state");
    opened.headless.click((1.0, 1.0));
    opened.settle();
    assert_eq!(shown.get(), 1, "the page after the opening");
    opened.nodes();
    assert_eq!(shown.get(), 1, "once only");
}

/// A window closed during the opening never reaches the usable state.
#[test]
fn a_window_closed_during_the_opening_is_no_usable_state() {
    let ready = Screen {
        check_answered: true,
        ..screens::settings(Section::Updates)
    };
    let opened = Opened::opening(&ready, SIZES[0]);
    let shown = Rc::new(Cell::new(0_usize));
    opened.window.on_page_shown({
        let shown = Rc::clone(&shown);
        move || shown.set(shown.get() + 1)
    });
    opened.headless.close();
    opened.headless.advance(Duration::from_secs(1));
    assert_eq!(shown.get(), 0);
}
