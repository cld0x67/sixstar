use std::fs;
use std::path::Path;

use sixstar::ui::{BackupRow, Event, Page, SaveAction, SaveState, SavesPage, Screen, Stage};
use slint::platform::Key;

use crate::common::screens::{self, SIZES};
use crate::harness::{FakeCheck, Home, Run};
use crate::opened::Opened;

pub(crate) fn page() -> Screen {
    Screen {
        page: Page::Saves,
        saves: SavesPage {
            request: 37,
            state: SaveState::Ready,
            build: "Alpine".into(),
            stored: vec!["Alpine".into()],
            rows: vec![
                BackupRow {
                    id: "later".into(),
                    date: "2024-02-29 12:34:56 UTC".into(),
                    bytes: 1_500_000,
                    detail: "After playing Alpine v5".into(),
                    set: "Shared saves".into(),
                },
                BackupRow {
                    id: "earlier".into(),
                    date: "2024-02-28 11:23:45 UTC".into(),
                    bytes: 42,
                    detail: "Before Alpine v4".into(),
                    set: "Alpine saves".into(),
                },
            ],
            ..SavesPage::default()
        },
        ..screens::found()
    }
}

#[test]
fn the_question_keeps_its_receipt_and_cancel_returns_to_the_same_row() {
    let opened = Opened::new(&page(), SIZES[0]);
    let target = "Restore Alpine saves from 2024-02-28 11:23:45 UTC";
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13/saves");
    fs::create_dir_all(&dir).unwrap();
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        let capture = |name: &str| {
            opened.settle();
            opened.assert_tidy_in_view(name);
            opened
                .headless
                .picture(width, height)
                .write(&dir.join(format!("{name}-{width}x{height}.ppm")));
        };
        opened.display(&page());
        capture("backups");
        for key in [Key::Escape, Key::Return] {
            opened.tab_to(target);
            opened.headless.press(Key::Return);
            capture("restore");
            assert_eq!(opened.focused().as_deref(), Some("Cancel"));
            let mut next = page();
            next.saves.request += 1;
            opened.display(&next);
            opened.headless.press(key);
            opened.settle();
            assert_eq!(opened.focused().as_deref(), Some(target));
            assert_eq!(opened.events(), []);
            opened.display(&page());
        }
        opened.invoke(target);
        opened.settle();
        let mut next = page();
        next.saves.rows.reverse();
        next.saves.request += 1;
        opened.display(&next);
        opened.invoke("Restore");
        assert_eq!(
            opened.events(),
            [Event::Saves(37, SaveAction::Restore("earlier".into()))]
        );
        next.saves.rows.clear();
        opened.display(&next);
        capture("empty");
        next.saves.state = SaveState::Failed;
        next.saves.notice =
            Some("Not enough room for the backup. Free up space and try again.".into());
        opened.display(&next);
        capture("failed");
    }
}

#[test]
fn an_empty_list_of_backups_asks_for_a_save_only_where_none_is() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13/saves");
    fs::create_dir_all(&dir).unwrap();
    let opened = Opened::new(&page(), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        for (progress, automatic, name) in [
            (false, true, "no-save"),
            (true, true, "no-backup-automatic"),
            (true, false, "no-backup-by-hand"),
        ] {
            let mut empty = page();
            empty.saves.rows = Vec::new();
            empty.saves.progress = progress;
            empty.saves.automatic = automatic;
            opened.display(&empty);
            opened.settle();
            opened.assert_tidy_in_view(name);
            opened
                .headless
                .picture(width, height)
                .write(&dir.join(format!("{name}-{width}x{height}.ppm")));
            let lines: Vec<String> = opened
                .words()
                .into_iter()
                .filter(|line| line.contains("No backups yet"))
                .collect();
            assert_eq!(lines.len(), 1, "{lines:?}");
            assert_eq!(lines[0].contains("Save in the game"), !progress);
            assert_eq!(lines[0].contains("next game"), progress && automatic);
        }
    }
}

#[test]
fn a_reset_saves_page_closes_a_stale_question_and_play_waits_only_for_a_live_read() {
    let opened = Opened::new(&page(), SIZES[0]);
    for state in [SaveState::ChooseGame, SaveState::Reading, SaveState::Failed] {
        opened.display(&page());
        opened.invoke("Restore Alpine saves from 2024-02-28 11:23:45 UTC");
        let mut reset = page();
        reset.saves = SavesPage {
            state: state.clone(),
            rows: Vec::new(),
            ..SavesPage::default()
        };
        opened.display(&reset);
        assert!(
            !opened.controls().iter().any(|node| node.name == "Restore"),
            "{state:?}"
        );
    }

    let mut loading = page();
    loading.page = Page::Main;
    loading.stage = Stage::Ready;
    loading.saves.state = SaveState::Reading;
    loading.saves.reading = false;
    opened.display(&loading);
    assert!(opened.control("Play").enabled);
    loading.saves.reading = true;
    opened.display(&loading);
    assert!(!opened.control("Play").enabled);

    let mut checking = page();
    checking.page = Page::Main;
    checking.stage = Stage::CheckingSaves;
    opened.display(&checking);
    assert!(
        opened
            .words()
            .iter()
            .any(|word| word == "Checking your saves.")
    );
    assert!(!opened.control("Play").enabled);

    let mut busy = page();
    busy.saves = SavesPage {
        state: SaveState::Busy,
        ..SavesPage::default()
    };
    opened.display(&busy);
    assert!(
        opened
            .words()
            .iter()
            .any(|word| word == "Save changes are unavailable while SixStar is busy.")
    );
}

#[test]
fn a_restore_question_disables_restore_when_the_page_is_not_ready() {
    let opened = Opened::new(&page(), SIZES[0]);
    opened.display(&page());
    opened.invoke("Restore Alpine saves from 2024-02-28 11:23:45 UTC");
    assert!(opened.control("Restore").enabled);
    let mut failed = page();
    failed.saves.state = SaveState::Failed;
    failed.saves.request += 1;
    opened.display(&failed);
    assert_eq!(opened.focused().as_deref(), Some("Cancel"));
    assert!(!opened.control("Restore").enabled);
}

#[test]
fn a_refresh_of_the_same_list_keeps_the_restore_question_current() {
    let opened = Opened::new(&page(), SIZES[0]);
    opened.display(&page());
    opened.invoke("Restore Alpine saves from 2024-02-28 11:23:45 UTC");
    let mut refreshed = page();
    refreshed.saves.request += 1;
    opened.display(&refreshed);
    assert_eq!(opened.focused().as_deref(), Some("Cancel"));
    opened.invoke("Restore");
    assert_eq!(
        opened.events(),
        [Event::Saves(38, SaveAction::Restore("earlier".into()))]
    );
}

#[test]
fn cancelling_a_rotated_receipt_returns_to_the_manual_action() {
    let opened = Opened::new(&page(), SIZES[0]);
    for key in [Key::Escape, Key::Return] {
        opened.display(&page());
        opened.invoke("Restore Alpine saves from 2024-02-28 11:23:45 UTC");
        let mut rotated = page();
        rotated.saves.rows.pop();
        rotated.saves.request += 1;
        opened.display(&rotated);
        assert_eq!(opened.focused().as_deref(), Some("Cancel"));
        opened.headless.press(key);
        opened.settle();
        assert_eq!(opened.focused().as_deref(), Some("Back up now"));
        assert_eq!(opened.events(), []);
    }
}

#[test]
fn cancelling_during_refresh_returns_to_an_enabled_control() {
    let opened = Opened::new(&page(), SIZES[0]);
    for (state, target) in [
        (SaveState::Missing, "Back up after each game"),
        (SaveState::Failed, "Try again"),
        (SaveState::Reading, "Saves"),
        (SaveState::Working, "Saves"),
        (SaveState::Playing, "Saves"),
    ] {
        for key in [Key::Escape, Key::Return] {
            opened.display(&page());
            opened.invoke("Restore Alpine saves from 2024-02-28 11:23:45 UTC");
            opened.settle();
            let mut next = page();
            next.saves.request += 1;
            next.saves.state = state.clone();
            if state == SaveState::Missing {
                next.saves.rows.clear();
            }
            opened.display(&next);
            assert_eq!(opened.focused().as_deref(), Some("Cancel"));
            opened.headless.press(key);
            opened.settle();
            assert_eq!(opened.focused().as_deref(), Some(target), "{state:?}");
            assert_eq!(opened.events(), []);
        }
    }
}

/// With more backups than fit, what a press on the page did is said in view wherever the page was
/// scrolled to, also when the same is said twice, and the keyboard stays on what was pressed. A
/// look at the saves nobody asked for leaves the page where it is.
#[test]
fn the_answer_to_a_press_on_saves_comes_into_view() {
    const RESTORED: &str = "Saves restored!";
    const BACKED_UP: &str = "Saves backed up!";
    let row = |day: u8| BackupRow {
        id: format!("backup {day}"),
        date: format!("2024-02-{day:02} 12:34:56 UTC"),
        bytes: 42,
        detail: "Manual Alpine".into(),
        set: "Shared saves".into(),
    };
    let mut full = page();
    full.saves.rows = (10..20).rev().map(row).collect();
    let oldest = "Restore Shared saves from 2024-02-10 12:34:56 UTC";
    let sets = "Separate saves for Alpine";
    let opened = Opened::new(&full, SIZES[0]);
    let is_in_view = |words: &str| {
        let said = opened.texts().into_iter().find(|text| text.text == words);
        said.is_some_and(|said| !said.is_clipped)
    };
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        let what = |how: &str| format!("{how} at {width}x{height}");
        let scroll_down = || {
            let below = (f32::from(width) - 100.0, f32::from(height) * 0.6);
            opened.headless.scroll(below, -4000.0);
        };
        let working = |shown: &Screen| {
            let mut screen = shown.clone();
            screen.saves.state = SaveState::Working;
            screen.saves.notice = None;
            opened.display(&screen);
        };
        let mut shown = full.clone();
        opened.display(&shown);
        opened.clear_focus();

        opened.tab_to(oldest);
        opened.headless.press(Key::Return);
        opened.settle();
        opened.headless.press(Key::Tab);
        assert_eq!(opened.focused().as_deref(), Some("Restore"));
        opened.headless.press(Key::Return);
        opened.settle();
        assert_eq!(
            opened.events(),
            [Event::Saves(37, SaveAction::Restore("backup 10".into()))]
        );
        assert!(!is_in_view("Builds share progress by default."));
        working(&shown);
        // A backup of the replaced saves came, and the oldest one of another set went.
        shown.saves.rows.insert(0, row(20));
        shown.saves.rows.remove(4);
        shown.saves.notice = Some(RESTORED.into());
        shown.saves.answers += 1;
        opened.display(&shown);
        assert!(is_in_view(RESTORED), "{}", what("a restore"));
        assert_eq!(opened.focused().as_deref(), Some(oldest));

        opened.tab_to(sets);
        opened.headless.press(Key::Space);
        assert_eq!(
            opened.events(),
            [Event::Saves(37, SaveAction::Private(true))]
        );
        working(&shown);
        shown.saves.private = true;
        shown.saves.notice = None;
        shown.saves.answers += 1;
        opened.display(&shown);
        assert!(
            is_in_view("This build uses separate saves."),
            "{}",
            what("another save set")
        );
        assert_eq!(opened.focused().as_deref(), Some(sets));

        opened.tab_to("Back up now");
        for time in ["the first backup", "the second one"] {
            scroll_down();
            opened.headless.press(Key::Return);
            assert_eq!(opened.events(), [Event::Saves(37, SaveAction::Backup)]);
            assert!(!is_in_view(BACKED_UP), "{}", what(time));
            working(&shown);
            shown.saves.notice = Some(BACKED_UP.into());
            shown.saves.answers += 1;
            opened.display(&shown);
            assert!(is_in_view(BACKED_UP), "{}", what(time));
            assert_eq!(opened.focused().as_deref(), Some("Back up now"));
        }

        scroll_down();
        opened.display(&shown);
        assert!(!is_in_view(BACKED_UP), "{}", what("a look"));
    }
}

/// While a game started elsewhere or another window holds the data folder, Saves and Mods say so as
/// Play does: neither asks for paths that are chosen, counts mods nobody could look at, or offers
/// a control that cannot save.
#[test]
fn saves_and_mods_say_who_holds_the_data_folder() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for a_game in [true, false] {
        let home = Home::new("held-folder");
        let mut settings = home.settings();
        settings.game_folder = Some(home.game_folder("trail"));
        settings.game_exe = Some(home.exe("trail/game.exe"));
        settings.save(&home.folders().config).unwrap();
        let data = home.folders().data;
        fs::create_dir_all(&data).unwrap();
        let mut first = None;
        let mut game = None;
        let expected = if a_game {
            let lock = fs::File::create(data.join("game.lock")).unwrap();
            lock.lock().unwrap();
            game = Some(lock);
            "The game is running from another program, such as Lutris or Steam. Close it there to \
             use this window."
        } else {
            let mut run = Run::start(&home, &FakeCheck::default());
            run.until("the first window", |screen| screen.stage == Stage::Ready);
            first = Some(run);
            "Another SixStar window is already open."
        };
        let mut run = Run::start(&home, &FakeCheck::default());
        let blocked = Stage::Blocked(expected.into());
        run.until("the folder is held", |screen| screen.stage == blocked);

        run.handle(Event::OpenSaves);
        opened.display(&run.until("Saves", |screen| screen.page == Page::Saves));
        let words = opened.words();
        assert!(words.iter().any(|word| word == expected), "{words:?}");
        for name in [
            "Back up after each game",
            "Back up now",
            "Separate saves for larp (official)",
        ] {
            assert!(!opened.control(name).enabled, "{name}");
        }

        run.handle(Event::OpenMods);
        opened.display(&run.until("Mods", |screen| screen.page == Page::Mods));
        let words = opened.words();
        assert!(words.iter().any(|word| word == expected), "{words:?}");
        assert!(
            !words.iter().any(|word| word.ends_with(" installed")),
            "{words:?}"
        );
        assert!(!opened.control("Add mod +").enabled);
        drop((run, first, game));
    }
}

#[test]
fn pointer_accessible_action_and_keyboard_reach_real_worker_and_storage() {
    let home = Home::new("save-controls");
    let mut settings = home.settings();
    settings.game_folder = Some(home.game_folder("trail"));
    settings.game_exe = Some(home.exe("trail/game.exe"));
    settings.save(&home.folders().config).unwrap();
    let folder = home.folders().data.join("game/data/00000000/saves");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("slot"), b"first").unwrap();
    let mut run = Run::start(&home, &FakeCheck::default());
    run.handle(Event::OpenSaves);
    let shown = run.until("initial inventory", |screen| {
        screen.page == Page::Saves && screen.saves.state == SaveState::Ready
    });
    let opened = Opened::new(&shown, SIZES[1]);
    let send = || {
        let [event]: [Event; 1] = opened.events().try_into().expect("exactly one event");
        run.handle(event);
    };
    let auto = opened.control("Back up after each game");
    opened
        .headless
        .click((auto.edges.left + 8.0, auto.edges.centre().1));
    send();
    let next = run.until("automatic off", |screen| !screen.saves.automatic);
    assert!(!home.settings().automatic_backups);
    opened.display(&next);
    opened.invoke("Back up now");
    for event in opened.events() {
        run.handle(event);
    }
    let backed = run.until("new manual receipt", |screen| screen.saves.rows.len() == 1);
    assert_eq!(backed.saves.rows[0].bytes, 5);
    opened.display(&backed);
    opened.tab_to("Separate saves for larp (official)");
    opened.headless.press(Key::Space);
    for event in opened.events() {
        run.handle(event);
    }
    let separate = run.until("private set selected", |screen| screen.saves.private);
    assert_eq!(separate.saves.state, SaveState::Ready);
    assert!(home.settings().uses_private_saves(&home.folders().data, 0));
}
