//! What Play and Settings say and offer after a crash, about the preset, about updates and about
//! the last game, and that no part of the program that is still to come shows anywhere.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::SystemTime;

use sixstar::ui::{
    CopiedReport, CrashNews, Event, LauncherAction, NewLauncher, Offered, Origin, Page, Phase,
    Picture, Reason, Running, Screen, Section, Stage, TO_COME,
};
use slint::platform::Key;

use crate::common::screens::{self, SIZES};
use crate::look::lowest_contrast;
use crate::opened::Opened;

const INSTALL: &str = "Install larp (official) v1.4.0";
const FIX: &str = "Change LARP_UPSCALER_SCALE and play again";

/// Every place there is a way to, in the states that fill it.
fn places_with_a_way() -> Vec<(String, Screen)> {
    let play = vec![
        ("found", screens::found()),
        ("getting", screens::getting()),
        ("running", screens::running()),
        ("crash", screens::crash()),
        ("known-crash", screens::known_crash()),
        ("crash-with-a-step", screens::crash_with_a_step()),
        ("offered", screens::offered()),
        ("full-picture", screens::full_picture(screens::found())),
        (
            "builds",
            Screen {
                page: Page::Builds,
                ..screens::found()
            },
        ),
        (
            "mods",
            Screen {
                page: Page::Mods,
                ..screens::found()
            },
        ),
        ("logs", screens::logs(SystemTime::now())),
    ];
    let parts = crate::settings::LISTED.map(|part| (format!("{part:?}"), screens::settings(part)));
    play.into_iter()
        .map(|(name, screen)| (name.to_owned(), screen))
        .chain(parts)
        .collect()
}

/// The list of what is still to come names these places and no other, and no picture, no Tab and no
/// screen reader finds a way to one of them, or a mark of an unfinished part.
#[test]
fn nothing_that_is_still_to_come_shows_or_can_be_reached() {
    let to_come: Vec<Page> = TO_COME.iter().map(|(page, _)| *page).collect();
    assert_eq!(
        to_come,
        [
            Page::Settings(Section::KeyBindings),
            Page::Settings(Section::ReleaseNotes),
        ]
    );
    for (page, waits_for) in TO_COME {
        assert!(!page.is_here() && !waits_for.is_empty(), "{page:?}");
    }
    let hidden = [
        "Key bindings",
        "Release notes",
        "NOT BUILT",
        "Apply fix and start",
    ];
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (place, screen) in places_with_a_way() {
        opened.display(&screen);
        for (width, height) in SIZES {
            let what = format!("{place} at {width}x{height}");
            opened.headless.resize(width, height);
            opened.clear_focus();
            opened.settle();
            let words = opened.words();
            assert!(
                !words.iter().any(|word| hidden.contains(&word.as_str())),
                "{what}: {words:?}"
            );
            for node in opened.nodes() {
                assert!(!hidden.contains(&node.name.as_str()), "{what}: {node:?}");
                assert_ne!(node.description, "Not built yet.", "{what}: {node:?}");
            }
            let stops = opened.places().len() + opened.controls().len();
            let mut reached = BTreeSet::new();
            for _ in 0..stops {
                opened.headless.press(Key::Tab);
                reached.extend(opened.focused());
            }
            assert!(reached.contains("Settings"), "{what}: {reached:?}");
            assert!(
                !reached.iter().any(|name| hidden.contains(&name.as_str())),
                "{what}: {reached:?}"
            );
            assert_eq!(opened.events(), [], "{what}: Tab pressed something");
        }
    }
}

/// Every page of these rows at both sizes: its picture is kept, nothing overlaps or leaves the
/// window, and every text keeps its contrast.
#[test]
fn pictures_of_the_crash_the_preset_the_offers_and_the_last_game() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    let mut copied = screens::known_crash();
    copied.crash.report = Some(CopiedReport {
        number: 1,
        text: Arc::from("a report"),
    });
    let mut updates = screens::offered();
    updates.page = Page::Settings(Section::Updates);
    updates.more.updates.new_launcher = Some(downloading());
    let mut running = screens::offered();
    running.stage = Stage::Running(Running {
        phase: Phase::Playing,
        lines: Vec::new(),
    });
    let not_backed_up = Screen {
        no_backup: Some("Not enough room for the backup. Free up space and try again.".into()),
        ..screens::known_crash()
    };
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (name, screen) in [
        ("rest-crash-fix", screens::known_crash()),
        ("rest-crash-no-backup", not_backed_up),
        ("rest-crash-step", screens::crash_with_a_step()),
        ("rest-crash-copied", copied),
        ("rest-preset", screens::full_picture(screens::found())),
        ("rest-offer", screens::offered()),
        ("rest-offer-running", running),
        ("rest-updates", updates),
    ] {
        opened.display(&screen);
        for (width, height) in SIZES {
            let what = format!("{name} at {width}x{height}");
            opened.headless.resize(width, height);
            opened.headless.point_at((1.0, 1.0));
            opened.clear_focus();
            opened.settle();
            let picture = opened.headless.picture(width, height);
            picture.write(&dir.join(format!("{name}-{width}x{height}.ppm")));
            opened.assert_tidy_in_view(&what);
            let texts = opened.texts();
            for (index, text) in texts.iter().enumerate() {
                if text.is_clipped {
                    continue;
                }
                let contrast = lowest_contrast(&opened, &picture, &texts, index);
                assert!(contrast >= 4.5, "{what}: {contrast:.2} for {text:?}");
            }
        }
    }
}

/// A picture of each of the built-in list's presets with its line, of advice alone, of frames
/// measured on this card and on another, and of a computer without a known card, at both sizes.
#[test]
fn pictures_of_each_preset() {
    const LIST: &str = include_str!("../../src/engine/list/built-in.json");
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    let list: serde_json::Value = serde_json::from_str(LIST).expect("the built-in list");
    let presets = list["presets"].as_array().expect("the presets");
    assert_eq!(presets.len(), 5);
    let mut plain = screens::full_picture(screens::found());
    plain.picture.short = None;
    plain.picture.frames = None;
    let advice = std::mem::take(&mut plain.picture.advice);
    let mut shown: Vec<(String, Screen)> = presets
        .iter()
        .enumerate()
        .map(|(index, preset)| {
            let mut screen = plain.clone();
            screen.picture.chosen = index;
            screen.picture.line = preset["line"].as_str().map(str::to_owned);
            (format!("rest-preset-{index}"), screen)
        })
        .collect();
    let mut advised = plain.clone();
    advised.picture.advice = advice;
    let mut measured = plain.clone();
    measured.picture.frames =
        Some("87 FPS average, measured on this card (AMD Radeon RX 7900 XTX).".into());
    let mut estimate = plain.clone();
    estimate.picture.frames =
        Some("Estimate: 87 FPS average, measured on AMD Radeon RX 7900 XTX.".into());
    let mut unknown = plain;
    unknown.picture.reason = Reason::Unknown { card: None };
    unknown.picture.computer = Some("Your PC: 16\u{a0}GB RAM, 24 threads, 1920x1080.".into());
    shown.extend([
        ("rest-preset-advice".to_owned(), advised),
        ("rest-preset-measured".to_owned(), measured),
        ("rest-preset-estimate".to_owned(), estimate),
        ("rest-preset-no-card".to_owned(), unknown),
    ]);
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (name, screen) in shown {
        opened.display(&screen);
        for (width, height) in SIZES {
            opened.headless.resize(width, height);
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
            opened
                .headless
                .picture(width, height)
                .write(&dir.join(format!("{name}-{width}x{height}.ppm")));
            opened.assert_tidy_in_view(&format!("{name} at {width}x{height}"));
        }
    }
}

/// Clicks, presses with Space and lets a screen reader press the control of this name: each asks
/// for `event` once.
fn each_way_asks_once(opened: &Opened, screen: &Screen, name: &str, event: &Event) {
    let once = std::slice::from_ref(event);
    opened.display(screen);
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

/// After a crash: larp's words, the cause, the button that names the one setting it changes, and no
/// button where the person has to act or where Play is off.
#[test]
fn the_crash_panel_says_what_is_known_and_offers_the_one_change() {
    let known = screens::known_crash();
    let opened = Opened::new(&known, SIZES[0]);
    opened.text("larp says: Engine breakpoint / assertion (int3)");
    opened.text("The Series S profile has no room for native 1080p upscaling.");
    opened.text("CHANGE LARP_UPSCALER_SCALE AND PLAY AGAIN");
    each_way_asks_once(&opened, &known, FIX, &Event::ApplyFix);

    let blocked = Screen {
        folder: sixstar::ui::Slot::NotFound,
        ..known
    };
    opened.display(&blocked);
    assert!(!opened.control(FIX).enabled);
    opened.invoke(FIX);
    assert_eq!(opened.events(), []);

    let step = screens::crash_with_a_step();
    opened.display(&step);
    opened.text(step.crash.cause.as_deref().expect("a cause"));
    assert!(
        opened
            .controls()
            .iter()
            .all(|control| !control.name.starts_with("Change LARP")),
        "{:?}",
        opened.controls()
    );
}

/// A report goes on the clipboard once for each press, whole, and the panel says so.
#[test]
fn a_copied_report_reaches_the_clipboard_once() {
    const COPIED: &str = "Copied, with your user name, computer name and home folder removed where \
                          found. Check it before sharing.";
    let crash = screens::known_crash();
    let opened = Opened::new(&crash, SIZES[0]);
    each_way_asks_once(&opened, &crash, "Copy report", &Event::CopyReport);
    assert_eq!(opened.headless.copied(), None);
    let copy = |number, text: &str| {
        let mut screen = crash.clone();
        screen.crash.report = Some(CopiedReport {
            number,
            text: Arc::from(text),
        });
        screen
    };
    let report = "larp: v1.3.1\nverdict: crashed\n\u{e9} last line\n";
    opened.display(&copy(1, report));
    assert_eq!(opened.headless.copied().as_deref(), Some(report));
    opened.text(COPIED);
    opened.display(&copy(1, report));
    assert_eq!(opened.headless.copied(), None, "copied again by itself");
    opened.display(&copy(2, report));
    assert_eq!(opened.headless.copied().as_deref(), Some(report));
    opened.display(&crash);
    assert!(!opened.words().iter().any(|word| word == COPIED));
}

/// What Play says of the preset stands under its name in this order, and the keyboard on a dot
/// brings what stands under it into view where the column is short.
#[test]
fn play_says_what_there_is_to_know_of_the_preset() {
    let screen = screens::full_picture(screens::found());
    let picture = screen.picture.clone();
    let opened = Opened::new(&screen, SIZES[0]);
    let mut sentences = vec![
        "Very High".to_owned(),
        picture.line.expect("a line"),
        "Recommended for your AMD Radeon RX 7900 XTX, 24\u{a0}GB.".to_owned(),
        picture.short.expect("a warning"),
        picture.frames.clone().expect("the frames"),
    ];
    sentences.extend(picture.advice);
    sentences.push(picture.computer.expect("the computer"));
    // The largest layout has room for all of it at once.
    opened.headless.resize(2560, 1440);
    opened.settle();
    let mut above = 0.0_f32;
    for sentence in &sentences {
        let shown = opened.text(sentence).edges;
        assert!(shown.top >= above, "{sentence} at {shown:?}");
        above = shown.bottom - 0.5;
    }
    assert!(opened.control("Play").enabled, "advice stops Play");

    let frames = picture.frames.expect("the frames");
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        opened.clear_focus();
        opened.tab_to("Low");
        opened.settle();
        let (dot, below) = (opened.control("Low").edges, opened.text(&frames));
        assert!(
            dot.bottom <= f32::from(height) && below.edges.top >= dot.bottom - 0.5,
            "{width}x{height}: the dots at {dot:?}, {below:?}"
        );
        assert!(!below.is_clipped, "{width}x{height}: {below:?}");
    }
}

fn downloading() -> NewLauncher {
    NewLauncher {
        sentence: "A new version of SixStar is available (0.2.0)! It flies.".into(),
        line: Some("Getting SixStar 0.2.0: 41%.".into()),
        failed: false,
        action: LauncherAction::Cancel,
        enabled: true,
    }
}

/// The first offer stands over the slots on Play, whole and with one button that names the size;
/// it gives way to a panel, and every offer stands on the Updates page.
#[test]
fn a_newer_larp_is_offered_on_play_and_among_the_updates() {
    let offered = screens::offered();
    let sentence = offered.more.updates.offers[0].sentence.clone();
    let take = Event::TakeOffer(Offered::Larp, "v1.4.0".to_owned());
    let opened = Opened::new(&offered, SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        let notice = opened.text(&sentence).edges;
        assert!(
            opened.text("PLAY").edges.bottom <= notice.top
                && notice.bottom <= opened.text("Game folder").edges.top,
            "{width}x{height}: {notice:?}"
        );
        opened.text("INSTALL 2.8\u{a0}GB");
    }
    each_way_asks_once(&opened, &offered, INSTALL, &take);

    let mut updates = offered.clone();
    updates.page = Page::Settings(Section::Updates);
    each_way_asks_once(&opened, &updates, INSTALL, &take);

    let mut crashed = offered;
    crashed.stage = screens::crash().stage;
    opened.display(&crashed);
    assert!(!opened.words().contains(&sentence), "over a panel");

    // Taken while a game runs, it says what it waits for and has no button.
    let mut waits = updates;
    waits.more.updates.offers[0].waits = true;
    opened.display(&waits);
    opened.text("Installs after the game ends.");
    assert!(opened.controls().iter().all(|node| node.name != INSTALL));
}

/// The newer launcher has one button, which starts the download of the very offer it was drawn for
/// or stops it.
#[test]
fn a_newer_launcher_has_one_button_among_the_updates() {
    let mut screen = screens::settings(Section::Updates);
    let mut launcher = downloading();
    screen.more.updates.new_launcher = Some(launcher.clone());
    let opened = Opened::new(&screen, SIZES[0]);
    opened.text("Getting SixStar 0.2.0: 41%.");
    each_way_asks_once(
        &opened,
        &screen,
        "Cancel the download",
        &Event::CancelLauncher,
    );
    launcher.line = None;
    launcher.action = LauncherAction::Get(screens::launcher_offer());
    screen.more.updates.new_launcher = Some(launcher);
    opened.display(&screen);
    opened.text("DOWNLOAD 12\u{a0}MB");
    each_way_asks_once(
        &opened,
        &screen,
        "Download the new SixStar",
        &Event::GetLauncher(screens::launcher_offer()),
    );
}

/// How the last game ran stands between the status and the stars, and leaves for a panel.
#[test]
fn the_last_game_stands_over_the_stars() {
    let screen = screens::offered();
    let line = screen.last_game.clone().expect("the last game");
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        let shown = opened.text(&line).edges;
        assert!(
            opened.text("Ready to play!").edges.bottom <= shown.top
                && shown.bottom <= opened.stars().edges.top,
            "{width}x{height}: {shown:?}"
        );
    }
    for panel in [screens::getting(), screens::crash()] {
        opened.display(&Screen {
            last_game: Some(line.clone()),
            ..panel
        });
        assert!(!opened.words().contains(&line), "beside a panel");
    }
}

/// Why the backup after a game failed stands with how that game ended: under its line, and after a
/// crash in the panel, which keeps the crash's own words and its way out.
#[test]
fn a_failed_backup_stands_with_how_the_game_ended() {
    const WHY: &str = "Not enough room for the backup. Free up space and try again.";
    let opened = Opened::new(&screens::found(), SIZES[0]);
    let not_backed_up = |screen: Screen| Screen {
        no_backup: Some(WHY.into()),
        ..screen
    };
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.display(&not_backed_up(Screen {
            stage: Stage::Closed,
            ..screens::found()
        }));
        let said = opened.text(&format!("The game closed normally.\n{WHY}"));
        assert!(!said.is_cut && !said.is_clipped, "{what}: {said:?}");

        let crash = screens::known_crash();
        opened.display(&not_backed_up(crash.clone()));
        let why = opened.text(WHY);
        assert!(!why.is_cut, "{what}: {why:?}");
        for kept in [crash.crash.meaning, crash.crash.cause] {
            let kept = opened.text(&kept.expect("a sentence of the crash"));
            assert!(kept.edges.bottom <= why.edges.top, "{what}: {kept:?}");
        }
        opened.text("The game crashed.");
        assert!(opened.control(FIX).edges.top >= why.edges.bottom, "{what}");

        // The way out, as a person goes it: where the panel is short, the keyboard or the wheel
        // brings a button into view.
        for (name, event) in [
            ("Open full log", Event::OpenFullLog),
            (FIX, Event::ApplyFix),
            ("Copy report", Event::CopyReport),
        ] {
            opened.clear_focus();
            opened.tab_to(name);
            opened.settle();
            let button = opened.control(name).edges;
            assert!(
                crate::common::tree::scroll_boxes(&opened.window)
                    .iter()
                    .all(|part| !part.overlaps(button) || part.contains(button)),
                "{what}: {name} is cut at {button:?}"
            );
            opened.headless.click(button.centre());
            assert_eq!(opened.events(), [event], "{what}: {name}");
        }
        let mut copied = not_backed_up(screens::known_crash());
        copied.crash.report = Some(CopiedReport {
            number: i32::from(width),
            text: Arc::from("a report"),
        });
        opened.display(&copied);
        let confirmation = opened
            .texts()
            .into_iter()
            .find(|text| text.text.starts_with("Copied, "))
            .expect("the confirmation");
        assert!(!confirmation.is_clipped, "{what}: {confirmation:?}");
    }
}

/// A single change the list's launcher cannot use says so beside its row, with no other value to
/// pick.
#[test]
fn a_change_that_cannot_be_used_says_so_beside_its_row() {
    const P4: &str = "Your change to LARP_GONE isn't supported in this version.";
    let mut screen = screens::settings(Section::Graphics);
    let row = screen
        .more
        .graphics
        .rows
        .iter_mut()
        .find(|row| row.name == "LARP_FRAME_RATE")
        .expect("the frame-rate row");
    row.name = "LARP_GONE".into();
    row.label = "LARP_GONE".into();
    row.control = sixstar::ui::GraphicsControl::None;
    row.choices.clear();
    row.problem = Some(P4.into());
    let opened = Opened::new(&screen, SIZES[0]);
    let (name, problem) = (opened.text("LARP_GONE").edges, opened.text(P4).edges);
    assert!(name.bottom <= problem.top && problem.top - name.bottom < 40.0);
    assert!(
        opened
            .controls()
            .iter()
            .all(|control| control.name != "LARP_GONE"),
        "a control to pick another value for the unusable row"
    );
    // The change is still the person's single one: its undo button stands beside it, and a click
    // sends its name and hands the keyboard to the next row's control, the row having none.
    let undo = opened.control("Put back LARP_GONE").edges;
    opened.headless.click(undo.centre());
    assert_eq!(opened.events(), [Event::UndoGraphics("LARP_GONE".into())]);
    assert_eq!(opened.focused().as_deref(), Some("Sync interval"));
}

/// Rest-copied: after COPY REPORT its confirmation stands wholly in view at both sizes, for the
/// shortest and the longest crash text.
#[test]
fn the_confirmation_after_copy_stands_wholly_in_view() {
    const COPIED: &str = "Copied, with your user name, computer name and home folder removed where \
                          found. Check it before sharing.";
    let crashes = [
        ("no sentences", screens::crash()),
        ("the short cause", screens::known_crash()),
        ("the longest step", screens::crash_with_a_step()),
    ];
    let opened = Opened::new(&screens::crash(), SIZES[0]);
    for (name, screen) in crashes {
        let mut with_report = screen.clone();
        with_report.crash.report = Some(CopiedReport {
            number: 1,
            text: Arc::from("a report"),
        });
        for (width, height) in SIZES {
            let what = format!("{name} at {width}x{height}");
            opened.headless.resize(width, height);
            opened.display(&screen);
            opened.settle();
            assert!(
                !opened.words().iter().any(|word| word == COPIED),
                "{what}: the confirmation stands before a copy"
            );
            opened.display(&with_report);
            let confirmation = opened.text(COPIED);
            assert!(
                !confirmation.is_clipped,
                "{what}: the confirmation is clipped: {confirmation:?}"
            );
            let boxes = crate::common::tree::scroll_boxes(&opened.window);
            assert!(
                boxes.iter().any(|box_| box_.contains(confirmation.edges)),
                "{what}: {confirmation:?} outside {boxes:?}"
            );
            assert!(
                confirmation.edges.top >= 0.0
                    && confirmation.edges.left >= 0.0
                    && confirmation.edges.right <= f32::from(width)
                    && confirmation.edges.bottom <= f32::from(height),
                "{what}: the confirmation leaves the window: {confirmation:?}"
            );
            // A second COPY REPORT after the wheel turned up brings the confirmation back into
            // view, though its sentence did not change.
            let panel = *boxes
                .iter()
                .find(|box_| box_.contains(confirmation.edges))
                .expect("the panel's scrolling box");
            opened.headless.scroll(panel.centre(), 20.0);
            opened.settle();
            let moved = opened.text(COPIED);
            if name != "no sentences" {
                assert!(
                    moved.is_clipped,
                    "{what}: the wheel must turn the confirmation out of view: {moved:?}"
                );
            }
            let mut again = with_report.clone();
            again.crash.report = Some(CopiedReport {
                number: 2,
                text: Arc::from("a report"),
            });
            opened.display(&again);
            let confirmation = opened.text(COPIED);
            assert!(
                !confirmation.is_clipped,
                "{what}: the confirmation is clipped after a second copy: {confirmation:?}"
            );
            assert!(
                boxes.iter().any(|box_| box_.contains(confirmation.edges)),
                "{what}: {confirmation:?} outside {boxes:?} after a second copy"
            );
            // Shrinking the window after the copy keeps the confirmation wholly in view, even
            // where the narrower panel wraps its text taller.
            if (width, height) == (1000, 680) {
                opened.headless.resize(760, 560);
                opened.settle();
                let shrunk = opened.text(COPIED);
                assert!(
                    !shrunk.is_clipped,
                    "{what}: the confirmation is clipped after shrinking: {shrunk:?}"
                );
                let boxes = crate::common::tree::scroll_boxes(&opened.window);
                assert!(
                    boxes.iter().any(|box_| box_.contains(shrunk.edges)),
                    "{what}: {shrunk:?} outside {boxes:?} after shrinking"
                );
                opened.headless.resize(width, height);
                opened.settle();
            }
        }
    }
}

/// The brightest channel sum of a pixel.
fn brightness(pixel: [u8; 3]) -> u32 {
    pixel.into_iter().map(u32::from).sum()
}

/// The drawn text shows two hyphens apart: the brightest row's span has a column between its
/// first and last ink that stays well below the ink.
fn assert_two_hyphens(opened: &Opened, text: &str, width: u16, height: u16, what: &str) {
    let drawn = opened.text(text);
    assert!(
        drawn.letter_spacing > 0.0,
        "{what}: {text:?} draws without the spacing that turns ligatures off"
    );
    let picture = opened.headless.picture(width, height);
    let columns: Vec<usize> = (drawn.edges.left.floor() as usize
        ..(drawn.edges.right.ceil() as usize).min(usize::from(width)))
        .collect();
    let rows: Vec<usize> = (drawn.edges.top.floor() as usize
        ..(drawn.edges.bottom.ceil() as usize).min(usize::from(height)))
        .collect();
    let (brightest, row) = rows
        .iter()
        .map(|&y| {
            (
                columns
                    .iter()
                    .map(|&x| brightness(picture.pixel(x, y)))
                    .max()
                    .unwrap_or(0),
                y,
            )
        })
        .max()
        .expect("a row of letters");
    let pixels: Vec<u32> = columns
        .iter()
        .map(|&x| brightness(picture.pixel(x, row)))
        .collect();
    let first = pixels
        .iter()
        .position(|&pixel| pixel * 2 >= brightest)
        .expect("ink on the brightest row");
    let last = pixels
        .iter()
        .rposition(|&pixel| pixel * 2 >= brightest)
        .expect("ink on the brightest row");
    assert!(last > first + 2, "{what}: only one mark in {pixels:?}");
    let gap = pixels[first + 1..last]
        .iter()
        .copied()
        .min()
        .expect("two marks");
    assert!(
        gap * 3 < brightest * 2,
        "{what}: the hyphens join into one mark: brightest {brightest}, dimmest inside {gap}: \
         {pixels:?}"
    );
}

/// Rest-dashes: a shown text holding `--` draws its two hyphens as two, in the crash panel and
/// elsewhere, and the text it holds stays `--`.
#[test]
fn a_shown_text_with_two_hyphens_draws_two() {
    let crash = Screen {
        stage: Stage::Crashed(Vec::new()),
        crash: CrashNews {
            meaning: None,
            cause: Some("--".into()),
            fix: None,
            report: None,
        },
        ..Screen::default()
    };
    let preset = Screen {
        picture: Picture {
            profiles: vec!["--".into()],
            chosen: 0,
            reason: Reason::PickedFor {
                card: "A card".into(),
                memory_gb: 8,
            },
            ..Picture::default()
        },
        ..Screen::default()
    };
    let opened = Opened::new(&Screen::default(), SIZES[0]);
    for (what, screen) in [("crash panel", crash), ("preset name", preset)] {
        let mut sized = screen;
        sized.more.window.interface_size = 5;
        opened.display(&sized);
        opened.headless.resize(1500, 1020);
        opened.settle();
        assert_two_hyphens(&opened, "--", 1500, 1020, what);
    }
    // A command whose `--` stands in the middle, and every shown text holding `--` on these
    // screens, carries the spacing that turns the ligature off.
    let middle = Screen {
        stage: Stage::Advised("Run larp.exe nv-profile --mb 2048".into()),
        ..screens::found()
    };
    let mut path = screens::found();
    path.folder = screens::filled("/mnt/games/my--game", Origin::Chosen);
    for (what, screen) in [
        ("the longest crash cause", screens::crash_with_a_step()),
        ("a command beside Play", middle),
        ("a path with two hyphens", path),
    ] {
        opened.display(&screen);
        opened.headless.resize(1000, 680);
        opened.settle();
        let texts = opened.texts();
        let marked: Vec<_> = texts
            .iter()
            .filter(|text| text.text.contains("--"))
            .collect();
        assert!(!marked.is_empty(), "{what}: no shown text holds --");
        for text in marked {
            assert!(
                text.letter_spacing > 0.0,
                "{what}: {:?} draws without spacing",
                text.text
            );
        }
    }
}
