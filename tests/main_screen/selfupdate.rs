//! The newer launcher's notice on the Updates page and beside Play: SW-2's rows drawn at
//! 1000x680 and 760x560, the one button each asks by click, keyboard and screen reader, and the
//! first usable state fired by the page after the opening and the system check.

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use slint::platform::Key;

use sixstar::ui::{Event, LauncherAction, NewLauncher, Page, Screen, Section, Stage};

use crate::common::screens::{self, SIZES};
use crate::opened::Opened;

fn pictures() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    dir
}

fn updated_sentence() -> String {
    "SixStar updated to 0.2.0 successfully! Relaunch to use the new version.".to_owned()
}

fn offer_sentence() -> String {
    "A new version of SixStar is available (0.2.0)! It flies.".to_owned()
}

fn with_notice(notice: NewLauncher) -> Screen {
    let mut screen = screens::settings(Section::Updates);
    screen.more.updates.new_launcher = Some(notice);
    screen
}

/// The notice states SW-2 names, and the page's own line for each.
fn rows() -> Vec<(&'static str, NewLauncher)> {
    vec![
        (
            "offer",
            NewLauncher {
                sentence: offer_sentence(),
                line: None,
                failed: false,
                action: LauncherAction::Get(12 << 20),
                enabled: true,
            },
        ),
        (
            "downloading",
            NewLauncher {
                sentence: offer_sentence(),
                line: Some("Getting SixStar 0.2.0: 40%.".into()),
                failed: false,
                action: LauncherAction::Cancel,
                enabled: true,
            },
        ),
        (
            "updated",
            NewLauncher {
                sentence: updated_sentence(),
                line: None,
                failed: false,
                action: LauncherAction::Relaunch,
                enabled: true,
            },
        ),
        (
            "relaunch-waits",
            NewLauncher {
                sentence: updated_sentence(),
                line: Some("Relaunch waits while the game runs.".into()),
                failed: false,
                action: LauncherAction::Relaunch,
                enabled: false,
            },
        ),
        (
            "package-known",
            NewLauncher {
                sentence: offer_sentence(),
                line: Some("Update it with pacman.".into()),
                failed: false,
                action: LauncherAction::None,
                enabled: true,
            },
        ),
        (
            "package-unknown",
            NewLauncher {
                sentence: offer_sentence(),
                line: Some("Update it with your package manager.".into()),
                failed: false,
                action: LauncherAction::None,
                enabled: true,
            },
        ),
        (
            "failed",
            NewLauncher {
                sentence: offer_sentence(),
                line: Some(
                    "The drive is full; your old SixStar is still here. Free some space and try again."
                        .into(),
                ),
                failed: true,
                action: LauncherAction::Get(12 << 20),
                enabled: true,
            },
        ),
    ]
}

fn button_name(action: LauncherAction) -> Option<&'static str> {
    match action {
        LauncherAction::Get(_) => Some("Download the new SixStar"),
        LauncherAction::Cancel => Some("Cancel the download"),
        LauncherAction::Relaunch => Some("Relaunch SixStar"),
        LauncherAction::None => None,
    }
}

fn event_for(action: LauncherAction) -> Option<Event> {
    match action {
        LauncherAction::Get(_) => Some(Event::GetLauncher),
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

/// SW-2: each row shows its notice at both sizes with its one control, and a Play picture shows
/// the line beside Play. The pictures are kept in `w13` for the main session.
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
            opened.text(&notice.sentence);
            if let Some(line) = &notice.line {
                opened.text(line);
            }
            match button_name(notice.action) {
                Some(button) => {
                    let control = opened.control(button);
                    assert_eq!(control.enabled, notice.enabled, "{what}: {button}");
                }
                None => assert!(
                    opened.controls().iter().all(|control| {
                        button_name(LauncherAction::Get(0)) != Some(control.name.as_str())
                            && button_name(LauncherAction::Cancel) != Some(control.name.as_str())
                            && button_name(LauncherAction::Relaunch) != Some(control.name.as_str())
                    }),
                    "{what}: no button on a row without an action"
                ),
            }
        }
        match (button_name(notice.action), event_for(notice.action)) {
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

    // Beside Play, the line says the same sentence as the page's notice.
    for (name, notice) in [
        ("updated", states[2].1.clone()),
        ("package", states[4].1.clone()),
    ] {
        let mut screen = screens::found();
        screen.page = Page::Main;
        screen.stage = Stage::Advised(notice.sentence.clone());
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
            opened.text(&notice.sentence);
            assert!(
                opened
                    .controls()
                    .iter()
                    .all(|control| control.name != "Relaunch SixStar"),
                "{what}: no button beside Play"
            );
        }
    }
}

/// SW-5: the first usable state fires once the page is shown after the system check answered, and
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

/// SW-5: a check answered during the opening fires the usable state only once the opening is over.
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

/// SW-5: a window closed during the opening never reaches the usable state.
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
